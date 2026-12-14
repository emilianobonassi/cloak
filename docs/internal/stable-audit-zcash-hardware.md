# Stable Confidence Hardening Audit — Zcash Shielded Rail & Hardware USB HID Custody UX

- **Branch:** `feat/stable-audit-zcash-hardware` (rebased onto `origin/main @ 40839bb8`)
- **Scope:** Area #6 (Zcash Shielded Rail), Area #7 (Hardware USB HID Custody UX), and RAILGUN/PPv2 UI honesty checks on macOS (`CloakChat` + `RegentsCloak`).
- **Out of scope / untouched:** Track 2 Phase 2 Rust/Swift files (`wallet/engine/src/{clear_sign,safe_vault,hardware,defi_modules}.rs`, `WalletClearSign*`, `WalletAllowance*`) and `scripts/check_budgets.py`.

## Audited Files

- `app/Sources/CloakChat/ZcashWalletVault.swift`
- `app/Sources/CloakChat/ZcashWalletEngine.swift`
- `app/Sources/RegentsCloak/ZcashWallet.swift`
- `app/Sources/RegentsCloak/ZcashWalletView.swift`
- `app/Sources/CloakChat/ShieldedWalletHardwareCustody.swift`
- `app/Sources/RegentsCloak/ShieldedWalletHardwareHID.swift`
- `app/Sources/RegentsCloak/ShieldedWalletActionSheet.swift`
- `app/Sources/RegentsCloak/ShieldedPrivacyPoolsView.swift`
- `app/Sources/RegentsCloak/ShieldedWalletView.swift` (read-only audit)

## Findings & Applied Fixes

### Area #6 — Zcash Shielded Rail

| Severity | Finding | Location | Resolution |
| --- | --- | --- | --- |
| **P1** | **Receive address silently rotated on every sync/refresh:** `ZcashWallet.refreshBalancesAndHistory()` called `eng.newReceiveAddress()` unconditionally on unlock, sync, send completion, and reconcile — changing the displayed QR code and Unified Address out from under users waiting for incoming funds. | `app/Sources/RegentsCloak/ZcashWallet.swift:286` | Guarded initial receive-address fetch with `if receiveAddress == nil`; users still rotate explicitly via `"New address"` (`generateFreshReceiveAddress()`). |
| **P1** | **Failed restore left orphaned SQLCipher database on disk:** `ZcashWallet.restoreWallet(...)` passed `removeDataDirOnFailure: false`, so a mid-restore failure deleted the Keychain DB key while leaving an unreadable SQLCipher file encrypted under the deleted key, breaking subsequent restore retries. | `app/Sources/RegentsCloak/ZcashWallet.swift:204-224` | Unified `persistAndOpenNewWallet` to always remove `dataDirectory` on failed fresh create/restore (existing wallets are already blocked upfront by `vault.saveNewWallet` `.alreadySaved`). |
| **P1** | **Missing upfront client-side validation for shielded recipient, Orchard 512-byte UTF-8 memo, and birthday bounds:** `ZcashWallet.prepareSend` did not validate `u1`/`utest1` Unified Addresses (including Bech32m mixed-case rejection), reject transparent `t1`/`t3`/`tm`/`t2` or Sapling-only or `0x` EVM addresses, or enforce the 512-byte UTF-8 Orchard memo cap before starting Tor and the sandboxed worker. Birthday parsing in `ZcashWalletView` also accepted absurd values (such as Unix timestamps). | `app/Sources/CloakChat/ZcashWalletVault.swift`, `app/Sources/RegentsCloak/ZcashWallet.swift:289-295`, `app/Sources/RegentsCloak/ZcashWalletView.swift:14-20` | Added testable `ZcashPaymentInputValidator` in `CloakChat` (`validateRecipient` with Bech32m single-case enforcement, `validateMemo`, `parseBirthdayHeight` capped at `50_000_000`), wired into `ZcashWallet.prepareSend` and `ZcashRestoreSheet`. |
| **P1** | **Idle auto-lock timer not refreshed during active Zcash operations:** `idleSleepMonitor.touchActivity()` was only called on `unlock()` and `reconcilePending()`, risking unexpected lockouts during long syncs, sends, address rotation, or encrypted backup export. | `app/Sources/RegentsCloak/ZcashWallet.swift` | Added `idleSleepMonitor.touchActivity()` in `startSync`, `pauseSync`, `prepareSend`, `authorizeAndSend`, `generateFreshReceiveAddress`, and `exportRecovery`. |
| **P2** | **Text selection disabled & technical jargon on primary Zcash UI:** Top-level `ZcashWalletView` form and modal sheets lacked `.textSelection(.enabled)` (violating Human-First Rule 6); primary labels exposed `"SQLCipher"` and `"lightwalletd / Zaino"`. | `app/Sources/RegentsCloak/ZcashWalletView.swift` | Added `.textSelection(.enabled)` across `ZcashWalletView` and all Zcash sheets; replaced primary-surface jargon with plain English (`"encrypted balances"`, `"encrypted local wallet"`, `"Zcash server"` with tooltip preserving `"lightwalletd / Zaino"`). |

### Area #7 — Hardware USB HID Custody UX

| Severity | Finding | Location | Resolution |
| --- | --- | --- | --- |
| **P1** | **Shared `0x1209` (`pid.codes`) USB VID misclassified unrelated peripherals as Trezor Safe 3:** `ShieldedMacUSBHardwareScanner.identifyModel` mapped every `0x1209` USB device (e.g., QMK keyboards, debug probes) to `("trezor", "trezor_safe_3")`. | `app/Sources/RegentsCloak/ShieldedWalletHardwareHID.swift:55-63` | Moved device identification to `ShieldedHardwarePolicy.identifyUSBDevice(...)` in `CloakChat` and restricted `0x1209` strictly to SatoshiLabs PIDs (`0x53C0`, `0x53C1`, `0x53C2`) and `0x534C` to `0x0001` / `"trezor"`. Unrelated `0x1209` peripherals now return `nil` and are skipped. |
| **P1** | **No plain-English APDU / HID failure translator & raw hex opcodes in user copy:** `LedgerHIDFramer` collapsed all non-`0x9000` status words to `nil`; UI exposed raw hex opcodes (`Ledger 0x04 / Trezor 452`, `0x0C / 464`), `"Engine device query failed:"`, and `"USB personal_sign signature"` instead of actionable recovery guidance for locked devices, wrong app, user reject, blind signing off, or unplugged cables. | `app/Sources/CloakChat/ShieldedWalletHardwareCustody.swift`, `app/Sources/RegentsCloak/ShieldedWalletHardwareHID.swift` | Added `HardwareHIDUXState` (`classify(statusWord:)`, `classify(apduResponse:)`, `friendlyMessage(for:)`) mapping `0x6B0C`/`0x5515`/`0x6982` (locked), `0x6985` (user rejected), `0x6D00`/`0x6E00`/`0x6511`/`0x6700` (wrong app), `0x6A80` (blind signing off), unplugged/truncated HID packets, and BLE/NFC blocks to plain-English recovery steps with zero raw APDU hex codes. Word-boundary matching (`\b0x[0-9a-f]{4}\b` with APDU/status context and `!= .unknownFailure`, plus `\b(?:bluetooth|ble|nfc)\b` and `\blocked\b`) ensures normal errors (`"Keychain unavailable"`, `"USB cable error"`, Ethereum `0x…` addresses, and USB VIDs like `0x2c97`) pass through untouched. Removed raw opcodes from `txSigningNotice` and added `.textSelection(.enabled)` to `ShieldedWalletHardwareSheet`. |

### RAILGUN & Privacy Pools v2 UI Honesty Checks

| Severity | Finding | Location | Resolution |
| --- | --- | --- | --- |
| **P2** | **RAILGUN mainnet compile-lock notice only appeared on the Review step:** In `ShieldedWalletActionSheet`, users on Ethereum/Arbitrum/Polygon had to fill out fields and wait for a quote before seeing that Mainnet RAILGUN signing is compile-locked preview-only; the sheet also lacked `.textSelection(.enabled)`. | `app/Sources/RegentsCloak/ShieldedWalletActionSheet.swift` | Lifted the honest `"Mainnet RAILGUN Locked (Preview Only)"` banner to the sheet root so it is visible immediately on the initial form and throughout review; added `.textSelection(.enabled)`. |
| **P2** | **Embedded Beta Terms form lacked text selection:** `ShieldedAnonFundsTermsGateView` enabled `.textSelection(.enabled)` in modal mode (`L56`) but omitted it in `embeddedInForm` mode (`L42`). | `app/Sources/RegentsCloak/ShieldedPrivacyPoolsView.swift:42` | Added `.textSelection(.enabled)` to the embedded `Form`. |

## Verified Existing Invariants (No Regression Found)

- **Zcash Mainnet compile-lock:** `ZcashNetwork.isMainnetEnabled` stays `false` unless `CLOAK_ZCASH_MAINNET_AUDITED` is explicitly compiled; `ZcashWalletVault.saveNewWallet` and `ZcashWallet` refuse mainnet fail-closed.
- **Zcash sandbox & single-endpoint isolation:** `SandboxedZcashTransport` enforces SHA-256 binary pin verification and `sandbox-exec (deny network*)` with single-endpoint TLS tunnel (`:443`, `:9067`, or custom TLS port `>= 1024`).
- **Hardware custody honesty & wireless blocks:** `ShieldedHardwareDisclosure.custodyModel == "hardware_derived_software"` accurately discloses non-on-device 0zk signing and unverified physical USB signing; Bluetooth/BLE/NFC and Ledger Nano S (EOL) remain hard-blocked fail-closed.
- **Swap & Fund AI Mainnet RAILGUN notices:** `ShieldedWalletView.swift:568, 584` already display upfront quote-preview-only notices on mainnet chains.

## Remaining Non-Blocking Follow-Ups

- **Physical USB hardware QA:** Ledger/Trezor USB HID framing and status-word handling remain verified via deterministic mock HID transport tests until real physical Ledger Nano X / Stax / Flex and Trezor Safe 3 / Safe 5 bench verification completes.
- **Zcash live lightwalletd rescan UX:** Adding an explicit user-triggered rescan-from-birthday action requires a new `Rescan` worker RPC in `cloak-zcash-wallet` (deferred to a dedicated worker protocol release).

## Uncapped Regression Test Suite

Added **`app/Tests/CloakTests/ZcashAndHardwareUXTests.swift`** (`0` prod LOC cost):

- Shielded Unified Address & ZIP-321 validation + transparent (`t1`/`t3`/`tm`/`t2`), Sapling (`zs1`/`ztestsapling1`), EVM (`0x`), and cross-network (`u1` vs `utest1`) rejections.
- Exact 512 UTF-8 byte Orchard memo boundary tests across ASCII, 3-byte CJK, and 4-byte emoji.
- Birthday height parsing & upper-bound timestamp rejection.
- `LocalOnly` offline hard-block, `AnonOnly` Tor lock, and `PrivateCloud` Tor-first defaults.
- `ZcashSessionStateReducer` generation/lock fencing and `outcomeUnknown` preservation on Tor drop after durable persist.
- Mock `ZcashEngineTransport` tests for `networkDisagreement`, Tor drop (`stopped`), schema/opId mismatch (`unreadable`), `SignAndPersist -> Broadcast (outcomeUnknown) -> Reconcile`, and inert untrusted memo handling.
- Hardware USB VID/PID identification tests including `0x1209` (`pid.codes`) non-Trezor peripheral rejection.
- Mock USB HID framing & APDU status-word tests for mid-transfer unplug, corrupted channel/sequence, locked device, wrong app, user reject, blind signing disabled, wireless/BLE/NFC hard-block, Nano S EOL, outdated firmware/app versions, honest disclosure invariants, and zero raw APDU hex leaks in user-facing text.
