# Regents Cloak — Native Desktop Wallet-Signer Upgrade Architecture Plan

**Status:** Phase 0 Architecture Spec (macOS-first; zero Windows/Linux changes in this wave)  
**Branch:** `feat/wallet-signer-upgrade` (base `origin/main @ 9393eabc`, Cloak `0.11.0-1188`)  
**Scope:** Native Rust (`wallet/engine` + `wallet/lean-interop` reuse) + macOS SwiftUI (`app/Sources/CloakChat` + `app/Sources/RegentsCloak`)  
**Prod LOC Budget:** `<= 600` net production LOC (tests, `docs/`, `formal/`, and `Dev/` are uncapped per `scripts/check_budgets.py`)

---

## 1. Motivation & Design Posture (Borrow Instant Wallet's Best, Reject Its Local-Web Compromise)

Upstream [`clawdbotatg/instant-wallet`](https://github.com/clawdbotatg/instant-wallet) (MIT, inspected directly across `README.md`, `docs/SAFE.md`, `docs/SAFE-QUEUE.md`, `docs/MULTI-SIGNER.md`, `docs/CUSTODY.md`, `docs/PasskeyDerivation.md`, `docs/KEY-ROLLING.md`, `docs/ALLOWANCE.md`, `docs/SWAP.md`, `docs/WEDGIE-SAFE.md`, `docs/WALLETBEAT.md`, and `docs/ANON-RPC.md`) demonstrates four high-leverage wallet security patterns:

1. **Deterministic Clear-Signing (ERC-7730 + local decoder) before every signature** — never trust host-provided labels; unknown calldata or arbitrary `DELEGATECALL` renders as an explicit high-severity blind-calldata warning (`docs/MULTI-SIGNER.md`, `docs/WEDGIE-SAFE.md`).
2. **Pre-sign local simulation & risk checks** — surface asset outflow, reverts, and unlimited approvals prior to biometric or hardware confirmation (`docs/SWAP.md`, `docs/WALLETBEAT.md`).
3. **Gnosis Safe v1.4.1 + Secure Enclave P-256 / Touch ID + Zodiac Roles v2 daily caps + Candide-style time-delayed social recovery** — zero custom vault contracts, `MultiSendCallOnly` atomic batching (exact approvals, zero `DELEGATECALL`), and tiered signing (1-tap Touch ID inside daily allowance, hardware / multi-owner quorum above cap) (`docs/SAFE.md`, `docs/CUSTODY.md`, `docs/SWAP.md`).
4. **Local DeFi tooling backed purely by chain RPCs** — starting with an ERC-20 Allowance Inspector & 1-click Revoker (`docs/WALLETBEAT.md`, `docs/ALLOWANCE.md`) and expanding cleanly to Morpho, CoW Ladder/Daily/Stop-Loss, Stake ETH, and ENS.

### Strict Anti-Goals (NEVER Adopted from Instant Wallet)
- **NO `mkcert` root CA installation** into the macOS system trust store.
- **NO `/etc/hosts` modification** (`local.instantwallet.io` hijack).
- **NO privileged port `443` listener** or root elevation.
- **NO Next.js, Node/Bun worker, or embedded webview shell** bundled into `Cloak.app` (enforced fail-closed by `scripts/verify_prod_exclusion.py`).
- **NO bypass of Cloak's Security Profiles (`LocalOnly` / `AnonCloud` / `PrivateCloud`) or Tor routing.**

Everything is built **natively in Rust (`wallet/engine`) and Swift/SwiftUI (`CloakChat` + `RegentsCloak`)**, reusing Cloak's existing Tor tunnel (`ShieldedWalletTunnel` + `wallet/engine/src/http.rs`), `QuorumRpc`, `alloy 2.4.1`, `wallet/lean-interop/src/clear_sign.rs`, `OwnerAuth` Touch ID, `ShieldedSecureEnclaveWrapper`, and `IOHIDManager` USB HID infrastructure.

---

## 2. Source-Verified Reuse Map (Zero Duplication)

| Existing Cloak Module | Verified Capability on `origin/main @ 9393eabc` | How This Upgrade Builds on It |
|---|---|---|
| `wallet/lean-interop/src/clear_sign.rs` | `HumanReadableIntent`, `ClearSigningRecord`, `compute_local_clear_signing_digest`, Ambire post-review mutation guard | Bridged directly into `wallet/engine/src/clear_sign.rs` (`ClearSignReviewBinding`) so standard EIP-1559 txs, Safe txs, and hardware signing share one canonical clear-signing audit digest. |
| `wallet/engine/src/typed_intents.rs` | `FORBIDDEN_SELECTORS` (`setApprovalForAll`, `upgradeTo`, `upgradeToAndCall`, `transferOwnership`, `acceptOwnership`) & exact-approval checks | Unified with the ERC-7730 clear-signing risk engine (`RiskSeverity::Critical`) so dangerous proxy/admin calls are flagged everywhere. |
| `wallet/engine/src/hardware.rs` & `app/Sources/CloakChat/ShieldedWalletHardwareCustody.swift` | USB-HID-only fail-closed Ledger/Trezor allowlist (BLE/NFC blocked, Nano S EOL blocked before semver parse), `ledger_encode_eth_bip32_path`, 64-byte HID framing (`0x0101` / `0x05`), Trezor `?##` wire framing, `LEDGER_INS_SIGN_PERSONAL_MESSAGE` (`0x08`) | Extended in-place with `LEDGER_INS_SIGN_TRANSACTION` (`0x04`, EIP-1559 chunking + signature parser), `LEDGER_INS_SIGN_EIP712` (`0x0C`), Trezor `EthereumSignTxEIP1559` (`452`) & `EthereumSignTypedHash` (`464`), and mandatory `ClearSignReviewBinding` verification. |
| `wallet/engine/src/http.rs` & `chain.rs` | Offline rustls roots, TLS resumption disabled, Tor `HTTPS_PROXY` (`has_active_proxy()`), `QuorumRpc`, `Erc20` ABI (`allowance`, `balanceOf`, `approve`) | Used for pre-sign `eth_call` simulation, `eth_getCode` contract detection, and read-only ERC-20 allowance scans; hard-blocked under `LocalOnly` and non-Tor live networks. |
| `wallet/engine/src/chains.rs` | Pinned USDC/WETH/CoW VaultRelayer addresses across Ethereum, Arbitrum, Polygon, Base, Tempo, Arc, Sepolia, Testchain | Reused as the canonical token & spender catalog for clear-signing labels and allowance scanning. |
| `app/Sources/CloakChat/ShieldedWalletPhase1Core.swift` & `RegentsCloak/ShieldedWalletEngine.swift` | `ShieldedEIP55`, `ShieldedWalletProblem`, JSON-line stdin/stdout engine RPC bridge, `ActionSheetChrome`, `InlineNoticeBanner`, `ShieldedWalletPill`, `ShieldedWalletAddress` | Reused for Swift-side models (`WalletClearSignModels.swift` in `CloakChat`, directly unit-tested by `CloakTests`) and native macOS sheets (`WalletClearSignSheet.swift`, `WalletAllowanceView.swift`). |

### Cross-Rail Compatibility (No Peer Collisions)
- Track 1 (`feat/seal-private-rail`) owns `core/crates/cloak-core/src/seal.rs`, `SealSession.swift`, and `SealWorkspaceView.swift`. Track 2 touches **zero** Track 1 files.
- `ClearSignReviewBinding`, `DecodedCallIntent`, and `SafeVault::build_exact_approve_and_deposit_batch` are rail-agnostic EVM primitives designed to serve **EOA**, **Privacy Pools v2**, **RAILGUN**, **SEAL**, **Morpho**, **CoW**, and **ENS** uniformly.

---

## 3. Phase A — Universal Signer Upgrade (Ships First)

### A1. EF ERC-7730 Clear-Signing Decoder + Ambire Mutation Guard (`wallet/engine/src/clear_sign.rs`)

#### Selector Registry & Deterministic Calldata Decoder
Every transaction target + calldata is decoded locally before review without external API calls:

| Protocol / Standard | Selectors Decoded | Human-Readable Output & Automatic Risk Rules |
|---|---|---|
| Native transfer | `0x` (empty calldata) | `"Send <amount> <NATIVE> to <to>"`; flags zero-address target. |
| ERC-20 | `transfer(address,uint256)` (`0xa9059cbb`), `approve(address,uint256)` (`0x095ea7b3`), `increaseAllowance(address,uint256)` (`0x39509351`), EIP-2612 `permit(address,address,uint256,uint256,uint8,bytes32,bytes32)` (`0xd505accf`) | Decodes exact spender/recipient & amount. `approve(spender, 0)` renders as `"Revoke <token> allowance for <spender>"` (`RiskSeverity::Info`). Any approval `== U256::MAX` or `>= (U256::MAX >> 1)` emits `RiskSeverity::Critical` (`unlimited_approval`). When owner balance is known and `amount > 10 * balance` (and `balance > 0`), emits `RiskSeverity::High` (`approval_exceeds_10x_balance`). Malformed ABI length falls back to blind-calldata warning. |
| WETH | `deposit()` (`0xd0e30db0`), `withdraw(uint256)` (`0x2e1a7d4d`) | `"Wrap <value> ETH to WETH"` / `"Unwrap <amount> WETH to ETH"`. |
| Safe `MultiSendCallOnly` | `multiSend(bytes)` (`0x8d80ff0a`) | Recursively decodes packed `(uint8 op, address to, uint256 value, uint256 len, bytes data)` entries (bounded depth `<= 3`, entries `<= 32`, exact length check). **HARD-REJECTS any entry with `op != 0` (`delegatecall`)** with `Code::Rejected` (`clear_sign delegatecall_forbidden`). |
| Uniswap | `exactInputSingle(...)` (`0x04e45aaf`, `0x414bf389`), Universal Router `execute(bytes,bytes[],uint256)` (`0x3593564c`) | Identifies router swap & command/deadline summary. |
| CoW Protocol | `setPreSignature(bytes,bool)` (`0xec6cb13f`), ComposableCoW `create((address,bytes32,bytes),bool)` (`0x0178fe3f`) | Decodes order pre-signature toggle or standing-order creation. |
| Morpho / ERC-4626 | `deposit(uint256,address)` (`0x6e553f65`), `withdraw(uint256,address,address)` (`0xb460af94`), `redeem(uint256,address,address)` (`0xba087652`), Morpho Blue `supply(...)` (`0xa99aad89`) | Decodes vault/market assets and receiver address. |
| Aave v3 | `supply(address,uint256,address,uint16)` (`0x617ba037`), `withdraw(address,uint256,address)` (`0x69328dec`) | Decodes asset, amount, and `onBehalfOf`/`to`. |
| ENS | `setAddr(bytes32,address)` (`0xd5fa2b00`), `setName(string)` (`0xc47f0027`) | Decodes node/address or primary reverse name. |
| Dangerous Admin / Proxy | `setApprovalForAll` (`0xa22cb465`), `upgradeTo` (`0x3659cfe6`), `upgradeToAndCall` (`0x4f1ef286`), `transferOwnership` (`0xf2fde38b`), `acceptOwnership` (`0x79ba5097`) | Emits `RiskSeverity::Critical` (`dangerous_admin_or_proxy_call`). |
| Unknown / Malformed | Any other non-empty calldata | **Fail-Closed Blind Calldata Mode:** `verified_descriptor = false`, `blind_calldata_warning = true`, `RiskSeverity::Critical` (`unverified_blind_calldata`) showing exact 4-byte selector and byte count. |

#### Ambire Review-to-Sign Cryptographic Binding (`ClearSignReviewBinding`)
```rust
pub struct UnsignedEip1559Tx {
    pub chain_id: u64,
    pub nonce: u64,
    pub max_priority_fee_per_gas_wei: String,
    pub max_fee_per_gas_wei: String,
    pub gas_limit: u64,
    pub to: String,
    pub value_wei: String,
    pub data_hex: String,
    pub from: Option<String>,
    pub ens_name: Option<String>,
}

pub struct ClearSignReviewBinding {
    pub chain_id: u64,
    pub tx_signing_hash_hex: String,       // keccak256(0x02 || rlp(TxEip1559)) or EIP-712 safeTxHash
    pub tx_fields_digest_hex: String,      // keccak256("cloak/tx-fields/v1:" || canonical fields)
    pub local_clear_signing_digest_hex: String, // cloak_lean_interop::clear_sign::compute_local_clear_signing_digest
    pub human_intent: HumanReadableIntent, // reused directly from cloak-lean-interop
}
```
- **Invariant (No Post-Review Drift):** `ClearSignReviewBinding::verify_unmutated(&tx)` recomputes both `TxEip1559::signature_hash` and `tx_fields_digest` plus `compute_local_clear_signing_digest`. Mutating **even one bit** of `to`, `value`, `data`, `chainId`, `nonce`, `maxFeePerGas`, `maxPriorityFeePerGas`, or `gasLimit` hard-rejects signing with `Code::Rejected` (`clear_sign review_mutation_detected`).

### A2. Pre-Sign Local Transaction Simulation & Risk Engine
- Enforces **Cloak Security Profile & Tor Invariants** before any RPC traffic:
  - `security_profile == "localOnly"` (or `CLOAK_SECURITY_PROFILE=localOnly`) → **hard-blocked** (`clear_sign local_only_blocked`) with zero outbound network calls.
  - Non-testchain (`chain_id != 31337`) without an active `HTTPS_PROXY` Tor tunnel → **hard-blocked** (`clear_sign tor_required`).
- Executes read-only `eth_call` (decoding Solidity `Error(string)` `0x08c379a0` and `Panic(uint256)` `0x4e487b71` revert reasons), `eth_getCode` (`recipient_is_contract`), and ERC-20 `balanceOf`/`allowance` reads over the Tor-isolated `QuorumRpc`.
- Emits structured `SimulationReport { status, recipient_is_contract, revert_reason, token_balance_raw, current_allowance_raw, outflow_summary, routed_via_tor }`.

### A3. True On-Device USB Hardware Transaction & EIP-712 Signing (`wallet/engine/src/hardware.rs` + `ShieldedWalletHardwareCustody.swift`)
- **Preserves 100% of existing fail-closed USB policy (`validate_device_policy`):**
  - Strictly `transport == "usb_hid"`; Bluetooth/BLE, NFC, and wireless bridges remain hard-blocked.
  - Ledger Nano S (EOL) hard-blocked before semver parsing.
  - Minimum firmware & Ledger Ethereum App (`>= 1.11.0`) allowlist enforced fail-closed.
- **New APDU & Wire Framing:**
  - `LEDGER_INS_SIGN_TRANSACTION = 0x04`: builds `m/44'/60'/0'/0/<idx> || 0x02 || rlp(TxEip1559)` chunked at `<= 255` bytes per APDU (`P1=0x00` first, `P1=0x80` continuation, `P2=0x00`), framed into 64-byte USB HID packets (`0x0101`, tag `0x05`).
  - `ledger_parse_signature_response(resp)`: requires exact 67-byte `[v, r(32), s(32), 0x90, 0x00]`, rejects user cancel `0x6985` or malformed/zero components.
  - `LEDGER_INS_SIGN_EIP712 = 0x0C`: single APDU `[E0, 0C, 00, 00, Lc] || bip32_path || domainHash(32) || messageHash(32)`.
  - Trezor USB HID wire framing (`?##` 64-byte packets): `TREZOR_MSG_ETHEREUM_SIGN_TX_EIP1559` (`452`) and `TREZOR_MSG_ETHEREUM_SIGN_TYPED_HASH` (`464`) protobuf payloads.
- **Mandatory Binding & Verification:** `hardware_sign_tx` verifies `ClearSignReviewBinding::verify_unmutated` BEFORE framing packets or accepting a signature; if a 65-byte signature is supplied, verifies `ecrecover(expected_signing_hash, sig) == device_address`.
- **Honest Physical Hardware Disclosure (`HARDWARE_TX_SIGNING_DISCLOSURE`):** Explicitly states that on-device USB Ledger (`0x04`/`0x0C`) and Trezor (`452`/`464`) transaction signing is verified by deterministic APDU/wire/ecrecover unit tests only and has **NOT** yet been independently verified on physical Ledger or Trezor hardware devices.

---

## 4. Phase B — Safe Vault Mode + First Native Local DeFi Vertical Slice

### B1. Gnosis Safe v1.4.1 + Secure Enclave P-256 + Zodiac Roles Policy (`wallet/engine/src/safe_vault.rs`)
- **Canonical Safe v1.4.1 Contracts & EIP-712 Hashing (verified against `safe-global/safe-smart-account@v1.4.1` & `safe-deployments`):**
  - `SafeL2` v1.4.1: `0x29fcB43b46531BcA003ddC8FCB67FFE91900C762`
  - `MultiSendCallOnly` v1.4.1: `0x9641d764fc13c8B624c04430C7356C1C7C8102e2` (deployed on Ethereum, Arbitrum, Polygon, Base, Tempo, Arc, Sepolia)
  - `SafeWebAuthnSignerFactory` v0.2.1: `0x1d31F259eE307358a26dFb23EB365939E8641195`
  - `DOMAIN_SEPARATOR_TYPEHASH = 0x47e79534a245952e8b16893a336b85a3d9ea9fa8c573f3d803afb92a79469218`
  - `SAFE_TX_TYPEHASH = 0xbb8310d486368db6bd6f849402fdd73ad53d316b5a4b2644ad6efe0f941286d8`
  - Verified against upstream `safe-eth-py` v1.3.0+/v1.4.1/v1.5.0 golden vector (`chainId=4`, `safe=0x2B0b...d96A`, `nonce=17` → `0x01d42a801ac44d3ebd43592be980dea0756d7f7b27d718d3016a42ea7ce85587`).
- **Atomic 1-Tap `MultiSendCallOnly` Builder:**
  - `encode_multi_send_call_only(&calls)` / `decode_multi_send_call_only(&data)` **strictly forbid `operation != 0` (`DelegateCall`)** on both encode and decode.
  - `build_exact_approve_and_deposit_batch(...)` rejects `amount == 0` and `amount == U256::MAX`, emits `[approve(spender, exact_amount), deposit_call]` (plus optional trailing `approve(spender, 0)` reset) composable with Privacy Pools v2, RAILGUN, SEAL, and Morpho.
- **Zodiac Roles v2 `SafePolicyGuard` + Social Recovery Guardian Model + Secure Enclave P-256 Signer Config:**
  - Enforces daily per-token spend caps (`spent_today + tx_spend <= daily_limit`), target+selector allowlists, zero `delegatecall`, zero unlimited approvals, and `>= 7 day` recovery cancel delay with bounded guardian thresholds (`1 <= threshold <= guardians.len()`, zero-address & duplicate guardian rejection).
  - Evaluates whether a Safe tx qualifies for **1-tap Touch ID (Secure Enclave P-256 via Zodiac Roles)** or must escalate to **full Safe owner quorum / USB hardware co-signer**.

### B2. First Native Local DeFi Vertical Slice (macOS SwiftUI, Zero Webviews)
1. **`app/Sources/CloakChat/WalletClearSignModels.swift`** (pure Swift 6 value types, `Sendable`, tested directly by `CloakTests`):
   - Engine RPC DTOs for `clearSignPreview`, `allowanceScan`, `allowanceRevokeBuild`, `safeTxPreview`, and `hardwareSignTx`.
   - Client-side Ambire mutation detector (`WalletClearSignGuard.verifyUnmutated`) and risk-badge escalation policy (`canSign`, `requiresBlindCalldataAck`, `requiresUnlimitedApprovalAck`).
   - `WalletDeFiModuleDescriptor` seam protocol/registry for cleanly plugging in follow-up native DeFi tools.
2. **`app/Sources/RegentsCloak/WalletClearSignSheet.swift`**:
   - Native macOS sheet (`ActionSheetChrome`) showing plain-language summary, exact token/spender/amount (`monospacedDigit`, never truncated), ENS badge + full address tooltip, risk callouts (critical/high/warning), simulation diff & revert details, immutable review digest with Ambire mutation lock, EOA Touch ID / Secure Enclave P-256 vs USB Hardware signer toggle (with honest disclosure), and fail-closed `LocalOnly` offline gating.
3. **`app/Sources/RegentsCloak/WalletAllowanceView.swift`**:
   - Native macOS Allowance Inspector & 1-Click Revoker (`approve(spender, 0)` built via `allowanceRevokeBuild` and opened directly in `WalletClearSignSheet`) plus a Safe Vault Policy Preview card showing Zodiac Roles daily cap & guardian recovery posture.
   - Accessible from both `WalletView` (Funds) and `ShieldedWalletView` (Private Funds) without colliding with Track 1.

### B3. Follow-Up Native DeFi Modules Roadmap (Clean Trait/Protocol Seams)
Each module implements the shared `ClearSignBatchBuilder` / `WalletDeFiModuleDescriptor` seam, emits `MultiSendCallOnly` batches, and passes through `WalletClearSignSheet`:
1. **Morpho Earn & Borrow** — ERC-4626 vault deposit/withdraw & Morpho Blue supply/borrow using pinned local vault lists over Tor.
2. **Stake ETH (Lido)** — Direct `submit(address)` over Tor with zero third-party aggregator requirement.
3. **CoW Ladder / Daily TWAP / Stop-Loss** — ComposableCoW standing orders (`create(...)` + `setPreSignature(...)`) with exact bounded approvals and Safe `ExtensibleFallbackHandler` guard checks.
4. **Native ENS Manager** — Register/renew/set primary reverse name over Cloak's Tor ENS resolver.

---

## 5. Engine JSON-RPC Protocol Surface (`wallet/engine`)

| Engine `op` (camelCase / snake_case) | Wallet Open Required? | Network / Privacy Gate |
|---|---|---|
| `clearSignPreview` / `clear_sign_preview` | Optional (required only if `simulate: true`) | Pure local decode works offline; `simulate: true` hard-blocks `LocalOnly` and non-Tor live networks. |
| `allowanceScan` / `allowance_scan` | Yes | Hard-blocks `LocalOnly` and non-Tor live networks; read-only Tor `eth_call`. |
| `allowanceRevokeBuild` / `allowance_revoke_build` | Optional (for live nonce/gas/sim) | Pure local `approve(spender, 0)` clear-sign preview works offline; simulation follows `clear_sign_preview` gate. |
| `safeTxPreview` / `safe_tx_preview` | No (pure local) | Computes canonical Safe v1.4.1 `safeTxHash`, decodes `MultiSendCallOnly` (rejecting `delegatecall`), evaluates `SafePolicyGuard`. |
| `hardwareSignTx` / `hardware_sign_tx` | No (pure local) | Enforces USB-HID-only allowlist + `ClearSignReviewBinding` unmutated check + optional `ecrecover` signature verification. |

---

## 6. Security Invariants Verified by Automated Tests

1. **Zero `delegatecall` in batching:** Both `clear_sign::decode_calldata` and `safe_vault::decode_multi_send_call_only` / `encode_multi_send_call_only` unconditionally reject `operation != 0`.
2. **Ambire post-review immutability:** Any 1-byte mutation to `to`, `value`, `data`, `chainId`, `nonce`, `maxFeePerGas`, `maxPriorityFeePerGas`, or `gasLimit` after preview is hard-rejected before signing.
3. **Fail-closed blind calldata & unlimited approval warnings:** Unknown selectors, malformed ABI payloads, `U256::MAX` approvals, `> 10x` balance approvals, and proxy/admin selectors (`upgradeTo`, `setApprovalForAll`, `transferOwnership`) always surface explicit critical/high risk flags.
4. **USB-HID-only hardware fail-closed:** Bluetooth/BLE/NFC, EOL Ledger Nano S, outdated firmware/Eth app, unverified signing hash, and mismatched `ecrecover` signer address are all hard-rejected.
5. **Security Profile & Tor enforcement:** `LocalOnly` unconditionally blocks `clear_sign_preview(simulate=true)` and `allowance_scan`; live networks require an active Tor `HTTPS_PROXY`.
6. **Safe v1.4.1 EIP-712 parity:** `safeTxHash` matches upstream Safe v1.3.0+/v1.4.1/v1.5.0 golden vector bit-for-bit.
7. **Zero live mainnet broadcast:** No test or code path broadcasts live mainnet transactions or spends live funds.

---

## 7. Production LOC Budget Allocation (`<= 600` Net Prod LOC)

| File | Projected Net Prod LOC |
|---|---:|
| `wallet/engine/src/clear_sign.rs` | ~140 |
| `wallet/engine/src/safe_vault.rs` | ~100 |
| `wallet/engine/src/hardware.rs` (additions) | ~75 |
| `wallet/engine/src/protocol.rs` + `session.rs` + `lib.rs` | ~35 |
| `app/Sources/CloakChat/WalletClearSignModels.swift` | ~85 |
| `app/Sources/CloakChat/ShieldedWalletHardwareCustody.swift` (additions) | ~15 |
| `app/Sources/RegentsCloak/WalletClearSignSheet.swift` | ~65 |
| `app/Sources/RegentsCloak/WalletAllowanceView.swift` | ~55 |
| `app/Sources/RegentsCloak/{ShieldedWalletEngine,ShieldedWallet,ShieldedWalletView,WalletView}.swift` | ~25 |
| **Total Projected Net Prod LOC** | **~595 (target `<= 580`)** |
| Tests (`wallet/engine/tests/`, `#[cfg(test)]`, `app/Tests/CloakTests/`) + `docs/` | **0 prod LOC (uncapped)** |
