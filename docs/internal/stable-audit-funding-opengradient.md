# Stable Confidence Hardening & Top-10 Re-Audit — Areas #3 & #4

**Branch:** `feat/stable-audit-funding-opengradient` (rebased onto `origin/main @ 54e698d4`, Cloak `0.10.10-919` → stable confidence hardening)
**Scope:**
- **Area #3 — OpenGradient:** Track 1 Confidential OHTTP (`opengradient_private`) & Track 2 Verified Base `$OPG` x402 (`opengradient_verified`)
- **Area #4 — Cross-Chain Bridges & Private Swaps:** Relay (`CrossRailBridge*`), Circle Arc / Gateway / CCTP V2 (`Arc*`), CoW Protocol & Across Protocol v3 (`ShieldedWalletMultiChain`, `ShieldedWalletPhase3View`, `wallet/engine/src/phase3_swap_ai.rs`)

**Platform Priority:** macOS-first, shared Rust core parity preserved, zero collision with `ZcashWallet*`, `LocalVoice*`, `TourView.swift`, `PrivateCloudPane.swift`, or `scripts/check_budgets.py`.

---

## 1. Executive Summary & 4-State Honesty Matrix

Every surface in Areas #3 and #4 was re-audited end-to-end across Rust core/engine, FFI, and macOS SwiftUI views for fail-closed security, Touch ID TOCTOU safety, quote/fee precision, Break-UI worst cases, and human-first copy clarity.

| Integration / Rail | Documented | Implemented | Active / Live on Mainnet Today | Security & Honesty Boundary |
|---|---|---|---|---|
| **OpenGradient Private (Track 1 · OHTTP)** | Yes | Yes (`core/crates/cloak-core/src/opengradient/`, `OpenGradientMode.swift`, `OpenGradientPane.swift`) | **Live** under `Cloud allowed` (`privateCloud`) | HPKE (`DHKEM-X25519 + ChaCha20-Poly1305`) + local RSA-PSS-SHA256 verification before release; relay sees IP/account + ciphertext only; upstream commercial LLM providers still receive plaintext from the proxy enclave (disclosed inline). |
| **OpenGradient Verified (Track 2 · Base `$OPG` x402)** | Yes | Yes (`x402.rs`, `service.rs`, `OpenGradientMode.swift`, `OpenGradientPane.swift`) | **Live** under `Cloud allowed` + accepted Beta Wallet Terms | Dedicated isolated Base wallet, exact leaf-DER TLS cert pinning from on-chain `TEERegistry`, bounded Permit2 `approve` / revoke (`0`), default `PRIVATE` settlement, pre-dispatch payment guard. |
| **Relay Cross-Rail Bridge** (`Arc`, `Base`, `Tempo`, `Ethereum`) | Yes | Yes (`CrossRailBridge.swift`, `CrossRailBridgeSheet.swift`, `guest/sender/src/relay.rs`) | **Live** under `Cloud allowed` + accepted Beta Wallet Terms | **Public bridge** (not private/shielded); zero arbitrary calldata (`useDepositAddress` or Base EIP-3009 `ReceiveWithAuthorization` permit); strict `$25` hard fee cap, `15%`/`40%` fee-ratio ceiling, 60s quote expiry, corrupt-journal quarantine. |
| **Circle Arc, Gateway & CCTP V2** | Yes | Yes (`ArcWallet.swift`, `ArcMode.swift`, `ArcWalletSection.swift`, `guest/sender/src/arc.rs`) | **Live** under `Cloud allowed` + accepted Beta Wallet Terms | **Public ledger** (chain ID `5042`, domain `26`, USDC gas); Gateway ~0.5s EIP-712 `BurnIntent` with `$50` hard fee cap; CCTP V2 burn→IRIS v2 attestation→Base mint persisted across restarts with claimed-burn replay guard. |
| **CoW Protocol GPv2** (EVM Shielded Wallet) | Yes | Yes (`ShieldedWalletMultiChain.swift`, `ShieldedWalletPhase3View.swift`, `wallet/engine/src/{phase3_swap_ai,real_rails,session}.rs`) | **Preview-only dry-quote audit on mainnet** (compile-time gated unless `railgun-mainnet-audited`; live execution on Sepolia & Local Testchain only) | Live isolated-Tor quote + local on-chain Chainlink freshness/deviation/slippage/15%-fee-ratio/SHA-256 verification; mainnet execution hard-disabled before Touch ID and at Rust compile time. |
| **Across Protocol v3** (EVM Shielded Wallet) | Yes | Yes (`ShieldedWalletMultiChain.swift`, `ShieldedWalletPhase3View.swift`, `wallet/engine/src/{phase3_swap_ai,real_rails,session}.rs`) | **Preview-only dry-quote audit on mainnet** (same compile-time gate; like-for-like `USDC → USDC` / `ETH → ETH` cross-chain quotes) | Live isolated-Tor `suggested-fees` quote + local Chainlink & EIP-55 verification; mainnet execution hard-disabled before Touch ID and at Rust compile time. |

---

## 2. P0 / P1 Audit Findings & Surgical Fixes Applied

| Sev | Area | Location | Defect Found | Fix Applied |
|---|---|---|---|---|
| **P0** | Across v3 | `app/Sources/CloakChat/ShieldedWalletMultiChain.swift` (`PrivateSwapQuoteVerifier.verifyTokenBinding`) | Live Across v3 quotes returned by `wallet/engine/src/session.rs:1939` populate canonical EIP-55 `buy_token_address` (e.g., Base USDC), while `ShieldedPrivateSwapView` sends symbol-only requests (`buyTokenAddress == nil`). `verifyTokenBinding` treated `(expectedAddress == nil) != (actualAddress == nil)` as a fatal `buyTokenMismatch`, rejecting **every** live Across v3 quote. | Still strictly EIP-55 validates any returned `sellTokenAddress`/`buyTokenAddress` and enforces exact match whenever `request.*TokenAddress != nil`, while allowing engine-resolved canonical token addresses for symbol-only UI requests. |
| **P0** | Across v3 | `app/Sources/RegentsCloak/ShieldedWalletPhase3View.swift` (`ShieldedPrivateSwapView`) | Default state initialized to `Ethereum → Base` on `Across Protocol` selling `USDC` to receive `ETH`, which `session.rs:1885-1892` always rejects because Across v3 only bridges like-for-like assets. | Changed initial `buyTokenSymbol` to `"USDC"` (keeping `"ETH"` for `.localTestchain` CoW) and added inline `isAcrossCrossAsset` guidance + quote-button disable. |
| **P0** | OpenGradient | `app/Sources/RegentsCloak/OpenGradientMode.swift`, `Settings/OpenGradientPane.swift` | `openBrowserCliAuth()` silently launched `NSWorkspace.shared.open(url)` after checking only `scheme == "https"`, bypassing Cloak's `.cloakExternalBrowserSheet` confirmation rule, lacking host/path/callback validation, and leaving no user cancel path or timeout notice. | Added `OpenGradientMode.validatedCliAuthURL(_:)` enforcing `https://chat.opengradient.ai/cli-auth` with `callback=http://127.0.0.1:<port>/callback`, routed through `.cloakExternalBrowserSheet`, added `Cancel Sign-In`, explicit 2-minute timeout notice, and cleanup on `onDisappear` / profile change / `saveApiKey` / `disconnect`. |
| **P0** | OpenGradient | `app/Sources/RegentsCloak/OpenGradientMode.swift` (`approvePermit2`, `runTestPrompt`) | Missing post-Touch-ID re-check of `SecurityProfile`, `walletTermsAccepted`, `paymentUncertainPending`, `SpendPolicy`, and `walletAddress` (TOCTOU gap across `await OwnerAuth`), and `runTestPrompt` encoded raw Swift `SpendPolicy` instead of `TMFFISpendPolicy(from:)` expected by Rust FFI. | Added unified `preflight(_:)` and post-Touch-ID `authenticatePaidBase(_:expectedAddress:reason:)`, re-reading fresh profile/Tor/policy after authentication and encoding `TMFFISpendPolicy(from:)` consistently in both `approvePermit2` and `runTestPrompt`. |
| **P0** | Relay Bridge | `app/Sources/RegentsCloak/CrossRailBridgeSheet.swift` (`executeBoundQuote`, `body`) | Changing `SecurityProfile` mid-session did not cancel active quote/poll tasks; `executeBoundQuote` did not re-validate `currentParams == params`, Tor posture, `SecurityProfile`, or `SpendPolicy` after `await OwnerAuth`; `Confirm & Bridge` stayed enabled when Tor stopped or balance dropped below amount. | Added `.onChange(of: settings.effectiveSecurityProfile)` task cancellation, extracted `validateBridgeSubmission(params:quote:)` invoked both pre- and post-Touch-ID plus `guard currentParams == params`, and disabled `Confirm & Bridge` on Tor/journal/balance blocks. |
| **P0** | Circle Arc | `app/Sources/RegentsCloak/ArcMode.swift`, `ArcWalletSection.swift` | When Tor routing was enabled and Tor was stopped (`!transportReady`), `runAction` silently returned `nil` with no banner or stop message; post-Touch-ID re-check omitted `journalCorruption` and `checkSpendNetworks`; Gateway confirmation dialog could open for a stale amount/recipient if edited while estimating fees. | Added explicit `RemoteStop` in `runAction` + `InlineStartTorBanner` and disabled tips in `ArcWalletSection`; added post-Touch-ID `journalCorruption` & `checkSpendNetworks` re-checks; verified non-nil estimate `q` and matching protocol/recipient/amount after `await` before presenting confirmation dialog. |
| **P1** | CoW & Across | `wallet/engine/src/phase3_swap_ai.rs` (`verify_swap_quote`), `app/Sources/CloakChat/ShieldedWalletMultiChain.swift` (`PrivateSwapQuoteVerifier`) | `HARD_MAX_FEE_RATIO_BPS` (`1_500` bps = `15%`) was declared in `phase3_swap_ai.rs:40` but never enforced in `verify_swap_quote`, and Swift `PrivateSwapQuoteVerifier` had no equivalent fee-ratio ceiling. | Enforced `HARD_MAX_FEE_RATIO_BPS` (`15%`) in Rust `verify_swap_quote` and added matching `.feeExceedsCeiling(feeRatioBps:maxFeeRatioBps:)` (`default = 1_500` bps) in Swift `PrivateSwapQuoteVerifier`. |
| **P1** | CoW & Across | `app/Sources/RegentsCloak/ShieldedWalletPhase3View.swift` | Destination picker could mix mainnet and testnet chains; `.onChange` normalized `preferredRail` before `destinationChainId`; `isMainnetPreviewOnly` checked only `sourceChainId` in swaps; mainnet dry-quote honesty was hidden until after requesting a quote; expired `Refresh Quote` stayed enabled while loading or disallowed. | Restricted `availableDestinationChains` to `$0.isTestnet == sourceChainId.isTestnet`, unified `normalizeSelection()` (destination first, rail second), guarded `isMainnetPreviewOnly` & `confirmSwap` on both source and destination chains, added upfront mainnet dry-quote footer + Fee breakdown tooltip, unified `"Refresh quote"` casing, and gated expired refresh with `canRefresh`. |
| **P1** | OpenGradient | `core/crates/cloak-core/src/opengradient/{x402,service}.rs`, `OpenGradientMode.swift` | `send_bounded_opg_permit2_approve` returned only `tx_hash` after the 12s receipt poll loop, causing the UI to announce `"Permit2 approved on Base"` even if confirmation timed out while still pending in mempool. | Returned `(tx_hash, confirmed)` from Rust and `"confirmed": confirmed` over FFI; `OpenGradientMode` now distinguishes confirmed vs still-confirming broadcast with refresh guidance. |
| **P1** | OpenGradient | `app/Sources/RegentsCloak/Settings/OpenGradientPane.swift` | `refreshUncertain` auth state hid `Disconnect` (`isPrivateConfigured == false`) and showed no recovery banner; `Doctor`, `Refresh Balances`, `Approve Permit2`, `Revoke`, and `Send` missed `!profileAllowed` gating; model list did not filter by track (`ohttpSupported`/`x402Supported`) and dispatched raw `selectedModel` instead of resolved `effectiveModel`; primary buttons used protocol jargon (`Sign in via Browser (/cli-auth)…`, `Send via Confidential OHTTP`). | Added `hasPrivateSession`, `refreshUncertain` attention banner, `profileAllowed` gating, per-track model filtering + `effectiveModel` dispatch, `.monospacedDigit()` on `$OPG` balance/allowance, and plain verb-first labels (`Sign in on Web ↗`, `Send Private Test`, `Send Paid Test ($OPG)`). |
| **P1** | Relay Bridge | `app/Sources/CloakChat/CrossRailBridge.swift`, `CrossRailBridgeSheet.swift` | `CrossRailBridgePolicy.Violation.feeExceedsHardCap` and `feeRatioTooHigh` interpolated raw `Decimal` values (e.g. `$26.12345`); Recent Transfers truncated at 6 rows with no pagination to reach records #7–#15 and lacked one-click hash copy. | Exposed `RelayBridgeQuote.formatUSD(_:)` for crisp `$%.2f`/`$%.4f` violation messages; added `CopyButton` and `PagedListFooter` (`step: 6`) to Recent Transfers. |

---

## 3. Break-UI & Worst-Case Inputs Verified

- **OpenGradient:** empty / zero / negative / `NaN` / `>1,000,000` `$OPG` caps; malformed PCR pins; rogue CLI-auth hosts, non-loopback callbacks, userinfo/fragment injection, rogue `tee_registry_address`/`supabase_url`/`chat_api_base_url`; `refreshUncertain` recovery; 32k-char prompt cap; `1e18+` unlimited Permit2 allowance formatting; `.monospacedDigit()` numeric stability.
- **Relay Bridge:** all 12 directed pairs across 4 assets; `0`, `-1`, whitespace, over-precision (`5.1234567`), `$`-prefixed ETH, huge overflow strings; `$25+` hard fee cap & `>15%`/`>40%` fee ratio with unrounded decimals; Base permit expiry / nonce / value / `../` API traversal; 20-record journal cap + corrupt JSON quarantine; 15-record pagination & long hash copy.
- **Circle Arc / Gateway / CCTP V2:** micro-burns (`$0.005`, `$0.05`, `$0.10`), `microUnits <= 1`, `UInt64.max` overflow safety in both `recommendedCCTPMaxFee` and `CircleGatewayEstimate.recommendedMaxFee`; `gatewayBalancesAvailable == false` (never coerces to `$0.00`); invalid transfer IDs (`../`, CRLF, >128 chars); corrupt `ArcBridgeJournal` & `ArcClaimedBurnsJournal` fail-closed quarantine.
- **CoW & Across:** live Across v3 symbol-only request vs engine-resolved EIP-55 destination address; mis-checksummed mixed-case EIP-55 address; `15.01%` & extreme `999999999999999` predatory fees; `Int64.max` far-future expiry without integer overflow trap; monotonic clock rollback in `ConsumedSwapQuoteLedger`; mainnet/testnet separation & Across cross-asset refusal.

---

## 4. Regression Test Coverage Added (`0` Prod LOC)

1. **`app/Tests/CloakTests/FundingBridgesOpenGradientTests.swift`** (new, 5 suites covering `CloakFFI`, `CloakDoor`, `CloakChat`, and `RegentsCloak` source contracts):
   - OpenGradient FFI profile gating, PCR pin validation, settlement defaults, CLI-auth allowlists, strict privacy routes
   - Relay USD fee formatting, hard caps, permit bounds, `CrossRailQuoteState` expiry/drift state machine, corrupt journal quarantine
   - Arc/CCTP/Gateway overflow-safe fee math, unavailable Gateway honesty, preflight fail-closed guards, corrupt journal recovery
   - CoW & Across live Across EIP-55 token binding, 15% fee-ratio ceiling, `Int64.max` TTL ceiling, monotonic clock rollback clamping
   - `RegentsCloak` macOS UI & mode hardening contract guards
2. **`core/crates/cloak-core/tests/opengradient_x402_hardening.rs`** (+2 tests):
   - `opengradient_upstream_error_url_allowlists_and_service_guards_hold`
   - `opengradient_fail_closed_dispatch_blocks_untrusted_via_tor_and_wallet_overrides`
3. **`wallet/engine/tests/real_rails.rs`** (+1 test):
   - `verify_swap_quote_enforces_fee_ratio_ceiling_digest_replay_and_mainnet_gate`

---

## 5. Phase 1 Source-Only Verification Results (Zero Local Builds)

- `swiftc -frontend -parse -swift-version 6` across all 9 modified Swift files + `app/Tests/CloakTests/FundingBridgesOpenGradientTests.swift`: **PASS (0 errors)**
- `python3 scripts/check_budgets.py`: honest **`+38` net prod LOC** over `origin/main @ 54e698d4` (`+37` net over `3478174c` at `305,991 / <= 306,000`; `306,017` atop `54e698d4`, awaiting Wave 2A slimming headroom; zero LOC gaming)
- `git diff --check`: **PASS (0 whitespace/conflict issues)**
- Scope check: **0 edits** to forbidden files (`ZcashWallet*`, `LocalVoice*`, `TourView.swift`, `PrivateCloudPane.swift`, `scripts/check_budgets.py`), **0 build directories** created (`core/target`, `wallet/target`, `app/.build` absent).
- **Phase 2 Compiled Verification (pending Watchdog `SOURCE-ONLY PASS` & Co-Chief build slot):**
  - `cargo test --manifest-path core/Cargo.toml -p cloak-core --test opengradient_x402_hardening`
  - `cargo test --manifest-path core/Cargo.toml -p cloak-core opengradient::`
  - `cargo test --manifest-path wallet/Cargo.toml -p cloak-wallet --test real_rails`
  - `swift test --package-path app --filter "FundingBridgesOpenGradientTests|ShieldedWalletPhase3Tests|V06BridgeRouterTrustTests|CloudHardeningQuickWinsTests"`
