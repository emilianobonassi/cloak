# Stable Confidence Hardening Audit — Area #8: Phone Companion Pairing & Mobile Handoff

- **Baseline:** `origin/main @ 54e698d4` (rebased cleanly from `3478174c`)
- **Branch:** `feat/stable-audit-phone-companion`
- **Scope:** `handoff/` (Go companion server & encrypted store) + macOS Phone Companion bridge, protocol, and pairing/approval UI (`app/Sources/CloakChat/CloakCompanionProtocol.swift`, `app/Sources/CloakChat/PhoneScreenshotHost.swift`, `app/Sources/CloakChat/PhoneTranscript.swift`, `app/Sources/CloakChat/LocalMediaSearch.swift`, `app/Sources/RegentsCloak/PhoneHandoff.swift`, plus read-only audit of callers/formal models).
- **Zero-Collision Verification:** Untouched: `AppDelegate+Launch.swift`, `TourView.swift`, `scripts/check_budgets.py`, Windows/Linux files.

---

## Audited Surface (23 Subsystem Files)

| Layer | Audited Files |
|---|---|
| Go Handoff Helper (`handoff/`) | `main.go`, `server.go`, `store.go`, `screenshots.go`, `companion.go`, `companion_test.go`, `companion_v3_test.go` |
| macOS Core & Protocol (`CloakChat`) | `CloakCompanionProtocol.swift`, `PhoneScreenshotHost.swift`, `PhoneTranscript.swift`, `LocalMediaSearch.swift` |
| macOS App & Callers (`RegentsCloak`) | `PhoneHandoff.swift`, `AppDelegate+Launch.swift`, `AppDelegate+Windows.swift`, `RexSettingsPanes.swift`, `GeneralPane.swift`, `Chat+Conversations.swift`, `Chat+Local.swift`, `Motion.swift`, `Primitives.swift`, `FormPrimitives.swift` |
| Qualification, Tests & Formal Specs | `PhoneScreenshotQualification/Qualification.swift`, `CloakTests/CloakCompanionBridgeTests.swift`, `formal/models/PhoneCompanionBrokerAndLock.tla` |

---

## Verified Findings & Fixes

### P0 — Security, Lockdown & PolicyEpoch Integrity

1. **P0-1 · Offline Revoke Bound `0.0.0.0:17654` on LAN Under `LocalOnly` / `Offline Session`, While UI Hid Offline Revoke & Deep-Link**
   - **Where:** `handoff/main.go:65-121`, `app/Sources/CloakChat/PhoneScreenshotHost.swift:72,84-86,373-386,494-504`, `app/Sources/RegentsCloak/PhoneHandoff.swift:55,145-149,198-204,424-430`
   - **Root Cause:** Calling `PhoneHandoff.perform(.init("revoke"))` under `LocalOnly`, `AnonOnly`, or `Offline Session` respawned `cloak-handoff` with default network bind (`0.0.0.0:17654`) and generated TLS certificates. Meanwhile, `PhoneHandoffView` cleared `state` and dropped users onto the unpaired onboarding view with no posture explanation, no `Open Connections…` deep-link, and no way to revoke previously paired devices offline.
   - **Fix:**
     - Added `CLOAK_HANDOFF_BIND=none` offline admin mode in `handoff/main.go` (skips TLS cert generation, `net.Listen`, `httpd.Serve`, and Tailscale watch — zero sockets opened).
     - Wired `PhoneScreenshotHost.allowNetworkBind` and `PhoneHelper.sessionOfflineAdmin` so offline commands spawn with `CLOAK_HANDOFF_BIND=none` and reopen cleanly on posture transitions; `PhoneHandoff.perform("revoke")` immediately stops the helper after offline revocation.
     - Centralized `allowsCloudIntegrations` enforcement inside `PhoneHandoff.requireHost(allowOffline:)` so no caller can bypass posture checks.
     - Added restricted-posture banner in `PhoneHandoffView` with **`Open Connections…`** (`ArrivalCueStore.shared.pulse(.settingsConnections)`) and **`Revoke Paired Devices Offline`** when `phone-handoff.sealed` exists.

2. **P0-2 · Emergency Lockdown Ack Race + `meshLocked` Control/Screenshot/Invite Bypass**
   - **Where:** `handoff/companion.go:1823-1830,1910-1914`, `handoff/server.go:481-484`, `handoff/screenshots.go:215`, `app/Sources/CloakChat/PhoneScreenshotHost.swift:73,159`, `app/Sources/RegentsCloak/PhoneHandoff.swift:56,71-75,384-398`
   - **Root Cause:**
     1. In `handleEmergencySecurityProfile`, flipping `AppSettings.standard.securityProfile = .localOnly` asynchronously triggered `AppDelegate+Launch.swift` to call `phone.stop()`, racing with `PhoneScreenshotHost.drain()` writing the signed `200 OK` `CompanionReply` back to the phone.
     2. In `handoff/companion.go`, `serveControl` checked `requirePairedLocked` instead of blocking re-enable actions while `s.meshLocked` was active (`POST /v1/control/apps {paused: false}`, `POST /v1/control/earn {action: "start"}`, `POST /v1/control/taskmarket {action: "start"|"resume"}`).
     3. In `handoff/screenshots.go:215`, `serveScreenshots` used `requirePairedLocked` rather than `requireUnlockedPairedLocked`, allowing screenshot/folder reads during active emergency lockdown.
     4. Activating `mesh-lock` / emergency lockdown left any open 5-minute pairing invite (`s.inviteHash`) or `s.pending` request live.
   - **Fix:**
     - Added `PhoneHelper.sendOnActiveSession` in `PhoneScreenshotHost.swift` and routed `drain()` (`screens-next`, `Reply`, `companion-next`, `CompanionReply`, and `CompanionStreamChunk`) strictly through the live session so in-flight HTTP replies never kill/respawn the helper after `securityProfile` flips to `.localOnly`.
     - Added `suppressNextStop` + `PhoneScreenshotHost.onEmergencyLockReplied` executed inside a guaranteed `defer` on `control-security-profile` (`.localOnly`) after a brief flush window (`75ms` while `s.meshLocked == true` blocks all non-shutdown requests), preventing `suppressNextStop` leaks on error/non-200 while letting the signed `200 OK` ack reach the phone cleanly.
     - Added `isLockdownBlockedControl` in `handoff/companion.go` failing closed with `403 emergency_local_lock_active` while `s.meshLocked == true`.
     - Switched `handoff/screenshots.go` to `requireUnlockedPairedLocked`.
     - Cleared `s.inviteHash, s.pending = "", nil` on both `mesh-lock` and HTTP emergency lockdown.

3. **P0-3 · `ApprovalBindingV3` Fields Dropped on macOS + Missing Live `PolicyEpoch` Drift Rejection & UX**
   - **Where:** `handoff/server.go:35,306,488-490`, `handoff/companion.go:1029-1037`, `app/Sources/CloakChat/CloakCompanionProtocol.swift:368-409`, `app/Sources/RegentsCloak/PhoneHandoff.swift:23-25,159-160,527-558`
   - **Root Cause:**
     1. `CloakRemoteApprovalCreateInput` and `CloakRemoteApprovalRequest` in `CloakCompanionProtocol.swift` omitted all 7 `ApprovalBindingV3` fields (`schemaVersion`, `stage`, `artifactOrArgsSha256`, `currency`, `policyEpoch`, `postureHash`, `approvingPrincipalId`), silently dropping them during Swift JSON decode/encode.
     2. `handoff/` had no live `PolicyEpoch` state, so tightening Mac posture after creating an approval did not reject a mobile co-sign unless the phone itself self-reported a mismatched `expectedPolicyEpoch`.
     3. `PhoneHandoffView` showed neither an approval expiry countdown nor a calm explanation when an approval was blocked by posture drift.
   - **Fix:**
     - Added all 7 optional `ApprovalBindingV3` fields to `CloakRemoteApprovalCreateInput` and `CloakRemoteApprovalRequest`.
     - Added `livePolicyEpoch`, `"policy-epoch-set"`, and piggybacked `c.PolicyEpoch` sync on `"status"` in `handoff/server.go`; `PhoneHandoff.refresh()` sends `AgentHomeStore.shared.livePolicy?.policyEpoch` on every `"status"` poll so helper respawns self-heal automatically with zero stale epoch drift.
     - Enforced live `s.livePolicyEpoch != target.PolicyEpoch` drift rejection in `handoff/companion.go`, persisting `status = "rejected"` with `note = "policy_epoch_drift: ..."` + `wakeDesktop()`, returning `409 policy_epoch_drift`.
     - Added `CloakRemoteApprovalRequest.uxResolution(now:livePolicyEpoch:)` and `CloakCompanionUX` (`parseRFC3339`, `deviceLabel` with `max(1, maxLength)` trap guard, `remainingText`, `stalePolicyExplanation`) wired into `PhoneHandoffView` for live countdowns (`QR code · Xm Ys left`) and calm posture-drift banners.

---

### P1 — Pairing Race Conditions, Multi-Device Bugs & Human-First / Break-UI Polish

4. **P1-1 · Pairing QR Race Condition & Silent Expiry**
   - **Where:** `app/Sources/RegentsCloak/PhoneHandoff.swift:28,36,40,151,158,167,175-188,485-494`
   - **Root Cause:** The 2-second `refresh()` poll could race with `invite()` and wipe a freshly created QR (`if state.inviting != true { invitation = nil }`), `Invitation` ignored server `expiresAt`, failed `invite()` left stale QRs visible, and QR expiry vanished with zero explanation.
   - **Fix:** Added `invitationGen` generation token, `invitationExpiresAt` (parsed from server `expiresAt`), `invitationExpired` recovery banner + `Create New QR` CTA, live expiry countdown, and fail-closed `NSImage(data:)` check.

5. **P1-2 · Multi-Device `RequestID` Overwrite, Destructive Pending Decline & Remote Revoke Sheet Stranding**
   - **Where:** `handoff/server.go:461-466`, `app/Sources/RegentsCloak/PhoneHandoff.swift:17-21,42,442-450,514`
   - **Root Cause:**
     1. When Device 1 was paired and Device 2 was pending, `handoff/server.go:444` overwrote `status.requestID` with Device 2's hash; `PhoneHandoffView` hid the pending banner behind `else if let device = phone.state.name` AND passed the wrong device ID to Device 1's `share`/`send`.
     2. Clicking **Decline** on a pending request sent `revoke` with no ID, invoking `s.disconnect()` and wiping Device 1!
     3. Remote revocation from the phone while `outgoing` or `selectedIncoming` review view was open left the user stranded on a dead review screen.
   - **Fix:**
     - Decoded `devices: [PairedDevice]?` and computed `primaryPairedDeviceID` so Device 1 operations never use a pending Device 2's ID.
     - Rendered the pending-device approval banner above the paired view when both are active.
     - Added `revoke` with `id: "pending"` in `handoff/server.go` so **Decline** clears only `s.pending` / `s.inviteHash` without touching already-paired devices.
     - Added `.onChange(of: phone.state.name)` to dismiss active review sheets cleanly with a calm disconnect note.

6. **P1-3 · Human-First Simplicity & Device-Agnostic Copy (Rule #6 / #7 / #8)**
   - **Where:** `app/Sources/RegentsCloak/PhoneHandoff.swift`, `handoff/companion.go:1197`
   - **Root Cause:** `PhoneHandoffView` lacked `.textSelection(.enabled)`, hardcoded `"iPhone"`-only copy across Android-capable flows (`"iPhone companion"`, `"Allow iPhone"`, `"Disconnect iPhone"`, `"Face ID on iPhone"`, `"iPhone Guardian"`), and exposed `"Also link regents.sh Web (optional)"`.
   - **Fix:** Added `.textSelection(.enabled)` across the sheet body and updated copy to device-agnostic, plain-language labels (`Mobile Companion`, `Allow device`, `Disconnect device`, `Waiting for biometric approval on your phone`, `Phone recovery backup`, `Open Connections…`).

7. **P1-4 · Break-UI Worst-Case Geometry Hardening**
   - **Where:** `app/Sources/RegentsCloak/PhoneHandoff.swift:414,426-499,517,534-555`
   - **Fix:** Adopted `AdaptiveSplitRow` for the paired device header, `TMFlowLayout` for action button rows, `.frame(minWidth: 0, alignment: .leading)` with line-limit/truncation + `.help(...)` on device names/inbox/approval rows, and clamped 128-char/RTL/emoji device names in `.confirmationDialog` via `CloakCompanionUX.deviceLabel(..., maxLength: 48)`.

---

## Verified Clean (No Bug Found)

- **Zero UDP / Outbound Network Probes:** Verified `CloakCompanionNetworkDetector.detectPrimaryLANIPv4()` (`CloakCompanionProtocol.swift:141-156`) uses strictly local `getifaddrs` + `getnameinfo` with zero socket creation or UDP probes.
- **Bonjour Stop on Posture Restriction:** Verified `CloakBonjourAdvertiser.stop()` halts mDNS immediately whenever `!allowsCloudIntegrations` and on emergency lockdown.
- **Dead Code Cleanup:** Removed unused `allowedDeviceGrantScopes` in `handoff/companion.go` and unread `yieldDarkbloom` field in `PhoneScreenshotHost.CompanionRequest`; deduplicated `runMeshBridge`, `encodeRedacted`, `runControl`, `validatedRedactedData`, `answerRemoteChat`, `invokeTaskmarketControl`, and `transferReview`.

---

## Regression Test Coverage Added (0 Prod LOC)

- **Go (`handoff/companion_v3_test.go`, +302 test LOC):**
  - `TestApprovalBindingV3LivePolicyEpochDriftAndMonotonicLockdown` — verifies `X-Cloak-Signature` HMAC signing on `GET /v1/approvals/pending`, P-256 `ApprovalBindingV3` signatures with both current (`p256-der-base64:`) and legacy (`ecdsa-p256-sha256=`) prefixes, live `policy-epoch-set` drift rejection (`409 policy_epoch_drift` + persisted `"rejected"` status/note), `mesh-lock` clearing active pairing invites, and fail-closed `403` on screenshots, unpause apps, Darkbloom start, and Taskmarket start/resume.
  - `TestStatusCommandResyncsLivePolicyEpochAfterRespawn` — verifies piggybacked `PolicyEpoch` on `"status"` restores `s.livePolicyEpoch` after helper respawn (`livePolicyEpoch == 0`) and rejects stale approvals (`409 policy_epoch_drift`).
  - `TestDeclinePendingPreservesExistingPairedDevices` — verifies `revoke` with `id: "pending"` clears pending Device 2 while keeping Device 1 paired and authenticated.
  - `TestOfflineAdminBindNoneRevokesWithoutSocketOrTLS` — compiles & spawns `cloak-handoff` with `CLOAK_HANDOFF_BIND=none`, verifies offline status + revoke succeed with zero `.tls.crt`/`.tls.key` artifacts and zero network bind.

### Cross-Repo Wire Parity Verified (`regents-ai/ios @ 8180cd7` & `regents-ai/android @ fde9b03`)
- Both iOS (`8180cd7`) and Android (`fde9b03`) now emit `p256-der-base64:` P-256 `ApprovalBindingV3` signatures, validate v3 fields fail-closed before biometrics, verify `X-Cloak-Signature` on `GET /v1/approvals/pending`, and confirm `localOnly` on emergency lockdown `200 OK`.
- Desktop `handoff/companion.go` now signs `GET /v1/approvals/pending` via `writeSignedJSON` and strips legacy `ecdsa-p256-sha256=` alongside `p256-der-base64:` for seamless beta-client upgrades.
- **Swift (`app/Tests/CloakTests/PhoneCompanionUXTests.swift`, new uncapped Swift Testing suite):**
  - Pairing payload dual LAN/Tailscale URL & JSON lifecycle, malformed origin/fingerprint rejections, Bonjour TXT 64-byte clamping, RFC 3339 variants.
  - `ApprovalBindingV3` wire round-trip (all 7 v3 fields + legacy v1/v2 compatibility), live expiry boundaries (sub-second floor, exact expiry, malformed expiry), stale `PolicyEpoch` drift detection (live + post-rejection) and calm non-jargon copy.
  - `LocalOnly`/`AnonOnly` posture lockout, redaction/leak guard (including `txHash` allowlist vs private-key blocking), revocation fallback to local confirmation.
  - Break-UI parameterized tests (`deviceLabel` for nil/empty/1-char/128-char/RTL Arabic/Hebrew/emoji, `remainingText` negative/zero/minute boundaries, `PhoneTranscript` >512 messages / >512 title / broken `parentID` / duplicate UUID / blank text).
