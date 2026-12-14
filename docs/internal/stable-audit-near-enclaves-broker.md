# Stable Confidence Re-Audit — Area #9: NEAR AI, Orbio, Phala Enclaves & Secrets/SSH Broker

- **Baseline:** `origin/main @ 54e698d4` (rebased cleanly from `3478174c`; Stable `0.10.10-919` → `0.11.0-1188` Mac Beta hardening wave)
- **Branch:** `feat/stable-audit-near-enclaves-broker`
- **Owned Production Scope (7 files, zero-collision):**
  - `app/Sources/RegentsCloak/NearMode.swift`
  - `app/Sources/RegentsCloak/PhalaMode.swift`
  - `app/Sources/RegentsCloak/TrustProofsView.swift`
  - `app/Sources/RegentsCloak/Settings/OrbioPane.swift`
  - `app/Sources/RegentsCloak/SecretsBrokerService.swift`
  - `app/Sources/RegentsCloak/Settings/SecretsBrokerPane.swift`
  - `core/crates/cloak-core/src/secrets_broker.rs`
- **Uncapped Regression Tests Added (0 prod LOC):**
  - `app/Tests/CloakTests/NearEnclavesBrokerHardeningTests.swift`
  - `core/crates/cloak-core/tests/secrets_broker_edge_cases.rs`

---

## 1. Findings & Fixes

| Sev | Area | Location | Root Cause | Fix Implemented | Regression Coverage |
|---|---|---|---|---|---|
| **P1** | NEAR AI | `NearMode.swift` (`send`) | Catch block marked `keyVerification = .rejected` on `case .key` (local macOS Keychain read failure) instead of HTTP `401/403` `.status`, misreporting Keychain locks as upstream key rejection while missing actual API key revocations. | Switched rejection classification to `case .status where [401, 403].contains(error.code)`. | `NearEnclavesBrokerHardeningTests.nearStopClassification` |
| **P1** | NEAR AI | `NearMode.swift` (`refreshModels`, `check`, `isProofStale`) | `refreshModels()` omitted `rotateTorIfNeeded` on Tor errors and showed generic non-Tor failure copy; `check()` lacked post-await `self.route == route` guard against mid-flight profile/Tor toggles; no freshness helper existed for `TrustProofsView`. | Added `rotateTorIfNeeded` + Tor-specific retry copy in `refreshModels()`; added `self.route == route` guard in `check()`; added `isProofStale(for:now:)` aligned with the `300s` `.everyMessage` display threshold in `ChatGuarantees`/`ChatNearControls`. | `NearEnclavesBrokerHardeningTests.nearProofHybridPQAndSummary`, `nearModelCatalogFiltering` |
| **P1** | Phala | `PhalaMode.swift` (`sendBlock`, `check`, `send`, `words`) | `sendBlock` returned `nil` when `route == nil` (Tor enabled but stopped); `check()` lacked post-await `self.route == route` guard; `send()` did not clear cached `proof`/`checkStop` on `.fetch`/`.refused`/`.pin`/`.helper`/`.ended`; `429` and `502–504` showed raw `error N`. | Added `route == nil` Tor stop message in `sendBlock`; guarded `self.route == route` in `check()`; cleared stale `proof` + stored `checkStop` on attestation/transport failure in `send()`; added plain-English `429` / `502–504` copy. | `NearEnclavesBrokerHardeningTests.phalaModelDecodingAndOpenAIJSON`, `cloudReceiptBundleHardening` |
| **P1** | Trust & Proofs | `TrustProofsView.swift` (`body`, `teeSection`, `reloadRegentsAccountStatus`, `exportBundle`) | `teeSection` checked `!settings.securityProfile.allowsNear` without `offlineSessionEnforced`, falsely showing `"Tor Stopped"` with an enabled `Start Tor` button during Offline Session; header pill, Regents account status, and exported `BuildPosture.securityProfile` ignored `effectiveSecurityProfile` / Offline Session; expired `NearProof` continued displaying green `"Verified"`. | Unified checks on `settings.effectiveSecurityProfile` and `settings.offlineSessionEnforced`; added `Stale` attention pill + `(rechecks before next send)` when `near.isProofStale()`; exported `"Offline Session"` accurately in `BuildPosture`. | `NearEnclavesBrokerHardeningTests.cloudReceiptBundleHardening`, `securityProfileEnclaveAndOrbioMatrix` |
| **P2** | Trust & Proofs | `TrustProofsView.swift` (`releaseSection`) | `GitHub Releases` and `Website` buttons called bare `NSWorkspace.shared.open(...)` bypassing the external browser confirmation sheet (Watchdog P2 nit). | Routed both buttons through `@State confirmExternalURL` + `.cloakExternalBrowserSheet($confirmExternalURL)`. | Source audit + `swiftc -frontend -parse` |
| **P1** | Orbio | `Settings/OrbioPane.swift` | Connected-state buttons (`Reconnect…`, `Connect Orbio…`, `Refresh Balance`, `Revoke Upstream…`, `+ Tools/Social/Infra`, `Fetch Models`, `Verify Provider`, `Send Private Text`, `Refresh Catalog`, `Load Tools`, `Run Tool`, `Load Infra Tools`, `Execute Infra Operation`) did not disable under `Offline Session` or non-`All modes` profile; pane ignored `incognitoWorkerDetail` when worker was missing and never warned when `orbioTor && torQualified == false`; missed `.onChange` on `effectiveSecurityProfile` and `orbioTor`. | Added `authBlocked`, `networkBlocked`, and `blockedTip`; disabled all OAuth/network actions appropriately; surfaced `offlineSessionEnforced` banner, `torQualified == false` warning, and `incognitoWorkerDetail`; wired `.onChange` for `effectiveSecurityProfile` and `orbioTor`. | `NearEnclavesBrokerHardeningTests.securityProfileEnclaveAndOrbioMatrix` |
| **P2** | Orbio UX | `Settings/OrbioPane.swift` | Primary Settings copy exposed internal schema/app tokens (`keyCustodyAppraised: false.`, `` `orbio_app_5lT7ZcfV-CrUUIpb8hw2-w` ``, `` (`verificationStatus: none`) ``). | Replaced with plain-English human copy without weakening honest scope disclaimers. | Source audit + `/break-ui` review |
| **P1** | Secrets Broker UI & Service | `SecretsBrokerService.swift`, `Settings/SecretsBrokerPane.swift` | `installOnRemoteHost` and `addKnownHost` lacked `busyMessage == nil` reentrancy guard; `SecretsBrokerPane` cleared user host fields even when `addKnownHost` failed or was blocked, lacked UI disable on non-loopback `Scan & Pin`, and used bare `Link` for `nearai/op-broker`; `nativeBiometricApprove` returned raw `LAError` descriptions instead of clear cancel/lockout/passcode states; loopback guard missed IPv6 `::1` and uppercase `LOCALHOST`. | Added `busyMessage == nil` guards; added `@MainActor @Sendable` `onSuccess` closure so host fields clear only on successful pin; gated non-loopback `Scan & Pin` with `remoteBlockedReason`; routed `nearai/op-broker` through `.cloakExternalBrowserSheet`; added `biometricFailureDetail(_:)` mapping cancel/lockout/no-passcode; normalized loopback check (`127.0.0.1`, `localhost`, `::1`). | `NearEnclavesBrokerHardeningTests.secretsBrokerDenialSanitizationAndWireParsing` |
| **P1** | Secrets Broker Core | `core/crates/cloak-core/src/secrets_broker.rs` | Unix `transport::bind_socket` ignored errors from `make_owner_only_dir(parent)` and `fs::remove_file(path)` and left orphaned `<stem>.sock.tmp.<pid>` files after crashes; `default_op_read` surfaced opaque failures when `op` was missing or 1Password Desktop was locked / CLI integration was off. | Propagated `make_owner_only_dir(parent)?` and `fs::remove_file(path)?`; swept orphaned `<stem>.sock.tmp.*` before bind; classified absent CLI vs locked/unauthorized 1Password errors in `default_op_read` with actionable recovery copy while preserving original stderr tail. | `secrets_broker_edge_cases.rs` (4 tests), `NearEnclavesBrokerHardeningTests.secretsBrokerSocketRecoveryFFI` |

---

## 2. `/break-ui` & Human-First Simplicity Review

- **Checked & Fixed:**
  - **Offline Session honesty:** Both `TrustProofsView` and `OrbioPane` previously showed misleading `"Tor Stopped"` / active cloud controls when Offline Session was enforced; both now disable cloud actions cleanly and explain the active Offline Session override.
  - **Input loss on failure:** `SecretsBrokerPane` `Scan & Pin` no longer wipes Alias/Host/Port inputs when `ssh-keyscan` or validation fails.
  - **External browser safety:** All external `https://` actions in `TrustProofsView` and `SecretsBrokerPane` now pass through `.cloakExternalBrowserSheet`.
  - **Plain human copy:** Removed internal field names (`keyCustodyAppraised`, `verificationStatus`, OAuth client ID) from primary `OrbioPane` descriptions while preserving full cryptographic detail inside `OrbioReceiptSheet`.
- **Verified Sound (No Change Needed):**
  - `TrustProofsSheet` uses `ViewThatFits`, `.monospacedDigit()`, `.fixedSize(horizontal: false, vertical: true)`, and middle truncation with `.help(...)` on long receipt subtitles.
  - `OrbioReceiptSheet` caps check lists with `PagedListFooter` and truncates long provider/model/evidence values cleanly with tooltips.
  - `CloudReceiptBundle.ObservationBounds` maintains honest scope boundaries (`gateway hardware attestation` vs `NEAR response signature` vs `nil` for unverified gateways, and explicit non-retention caveats).
  - `SecretsBroker` enforces `0700`/`0600` owner-only storage, fail-closed corrupt `policy.json`, client hang-up short-circuit before biometric prompt, BiDi/control-char prompt sanitization, and zero secret values in `audit.log`.

---

## 3. Production LOC Budget & Deduplication Accounting

- **Original baseline (`origin/main @ 3478174c`):** `305,954 / <= 306,000` prod LOC (`+46` headroom); rebased onto `origin/main @ 54e698d4` (`305,979 / <= 306,000`, `+21` temporary headroom pending Wave 2A slimming).
- **Net Area #9 delta:** **`+37` prod LOC** (`<= +40` target; `+1` from aligning `isProofStale` with `ChatGuarantees`/`ChatNearControls` `300s` `.everyMessage` display window; `306,016` on pre-Wave-2A `54e698d4`, cleared to merge once Wave 2A lands `-2,000..-2,400` prod LOC).
- **Genuine Deduplication (zero LOC gaming, idiomatic multi-line formatting preserved):**
  - Extracted `SecretsBrokerService.openStateFile(_:)` deduplicating `openPolicyInEditor()` and `openAuditLog()`.
  - Extracted `SecretsBrokerService.drainStderr(_:into:)` deduplicating stderr `DispatchGroup` loops in `waitForTunnelExit` and `runCommand`.
  - Inlined single-use temporaries directly into `RefreshSnapshot(...)` in `SecretsBrokerService.refresh()`.
  - Collapsed redundant `securityProfile` + `offlineSessionEnforced` `.onChange` modifiers to `settings.effectiveSecurityProfile` in `OrbioPane` and `TrustProofsView`, and deduplicated repeated note/pager blocks in `OrbioReceiptSheet` and `privateHint` in `OrbioPane`.
  - `scripts/check_budgets.py` untouched; inline Rust `#[cfg(test)]` blocks untouched.

---

## 4. Verification Status (Phase 1 — Source-Only)

Per the Phase 1 zero-local-build mandate, **zero local Rust or Swift builds (`cargo`, `swift build`, `swift test`, `xcodebuild`) were executed**. Phase 1 static verification executed cleanly:

- `swiftc -frontend -parse -swift-version 6` on all 6 modified `.swift` production files + `app/Tests/CloakTests/NearEnclavesBrokerHardeningTests.swift` → **PASS**
- `python3 scripts/check_budgets.py` → **`BUDGET_GATE_OK`** (`305,990 / <= 306,000` prod LOC, 47 TLA+ models, 219 configs)
- `git diff --check` → **PASS** (0 whitespace / conflict markers)
- **Pending Phase 2 (after Watchdog `SOURCE-ONLY PASS` and Co-Chief build/CI slot):** full `swift test --filter NearEnclavesBrokerHardeningTests` and `cargo test -p cloak-core --test secrets_broker_edge_cases` + CI verification.
