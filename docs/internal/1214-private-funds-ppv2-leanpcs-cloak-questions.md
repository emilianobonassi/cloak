# 1214 — Private Funds Wallet (`0xbow Privacy Pools v2`, `RAILGUN / Kohaku`, `Zcash Orchard`, `leanEthereum leanPCS / leanSPHINCS / ENSIP-10`) — Cloak Integration Deep Dive & Next-Phase Work Assignment

**Date:** 2026-12-14
**Scope:** Cloak's Private Funds Wallet & Post-Quantum / Zero-Knowledge Rails (`0xbow Privacy Pools v2`, `RAILGUN / Kohaku`, `Zcash (Orchard / NU7-ready)`, and `leanEthereum leanPCS / leanSPHINCS / EIP-8141 + EIP-8288 + EIP-8182 / ENSIP-10`)
**Codebase Baseline:** `origin/main @ 27a399d2` + active feature branch `feat/ppv2-ensip10-carry-ledger` (`ppv2-ens-sm-breakui`)
**Intended Audience:** Cloak coding agents planning next-phase architecture, cross-platform parity, MCP agent wiring, upstream partner collaborations, and isolated worktree assignments.

> [!IMPORTANT]
> **Honest Status Taxonomy Used Throughout This Document**
> - **Live Mainnet:** Real on-chain execution enabled in standard Cloak builds today.
> - **Testnet / Devnet Only:** Real cryptographic & network execution enabled on testnets/devnets; mainnet compile-time locked until audit or upstream protocol launch.
> - **Experimental / Research Prototype:** Real cryptographic components (e.g., native `leanSPHINCS`, upstream WHIR openings over `GF(2^192)`, Lean 4.36 theorems) explicitly gated behind dev/feature flags and **never** permitted to authorize real mainnet funds or claim ZK hiding.

---

## 1. Total Platform Functionality Implemented Inside Cloak (Included vs. Not Included Yet)

Cloak's Private Funds stack is organized as a shared Rust wallet engine (`wallet/engine` → `cloak-wallet`), a standalone PQ/PCS interop crate (`wallet/lean-interop` → `cloak-lean-interop`), an isolated Zcash sidecar (`cloak-zcash-wallet`), a sandboxed Node.js worker for 0xbow's JS SDK (`wallet/privacy-pools-worker`), macOS Swift/SwiftUI UI (`app/Sources/`), and Windows/Linux Tauri v2 + React UI (`windows/`).

### 1.1 `0xbow Privacy Pools v2` — ~75% of End-User Wallet Surface (**Live Mainnet**)

**Implemented inside Cloak:**
- **Supported Networks & Assets (`wallet/engine/src/privacy_pools.rs`):** Ethereum Mainnet (`1`), Base (`8453`), and Sepolia (`11155111`) — native `ETH`, `USDC`, and yield-wrapped vault shares (`routes_reply`, frozen chain manifests with contract addresses & verifier codehash pins).
- **Full Core Payment Lifecycle (`wallet/engine/src/privacy_pools_live.rs`, `privacy_pools_tx.rs`, `privacy_pools_lifecycle.rs`):**
  - `privacyPoolsState`, `privacyPoolsPrewarm` (SHA-256-verified circuit artifacts), `privacyPoolsSync` (bulk ASP Merkle tree sync — zero individual label lookups to prevent ASP query deanonymization), `privacyPoolsPrepare`, `privacyPoolsExecute`, `privacyPoolsReconcile`.
  - All 4 transaction actions: **Deposit**, **Relayed Withdraw**, **Private Transfer**, and **Emergency Public Exit (Ragequit)** with explicit privacy-loss acknowledgment.
- **Crash-Safe Custody & Recovery:** Atomic `0o600` `CSW2` vault persistence **before** relay submission, input note reservation while in-flight, lost-response reconciliation against on-chain `spentNullifiers` without duplicate relay attempts, and recipient `noteData` restoration. Verified by both local-emulator recovery tests (`ppv2_recovery_demo_e2e.rs`) and a real OS **`SIGKILL` (signal 9)** mid-flight crash & cold-restart test (`ppv2_milestone1_process_crash.rs`), plus Everystate TLA+ conformance.
- **Anti-Footgun Privacy Analytics & Planning (`phase2_views.rs`, `ShieldedPrivacyPoolsView.swift`, `PrivacyPoolsPanel.tsx`):**
  - Pool & anonymity-set explorer (deposit/exit counts by bucket, exact amounts, tree fills).
  - Privacy guardrails warning against unique-amount fingerprinting, immediate deposit→withdraw timing correlation, self-EOA linkage, and known Work/Cloud persona collisions.
  - Multi-leg split/schedule planner (`privacyPoolsPhase2Plan`) and **1-click Private AI Funding** (`ShieldedPPv2CloudWorkFunderView`) routing shielded Base/Ethereum notes to Venice, Taskmarket, Darkbloom, OpenGradient, or Surplus via fresh ephemeral addresses.
  - **Work & Cloud Deposit Bridge (`PrivateWalletDepositBridge.swift`):** Routes funded Taskmarket/Darkbloom/Cloud wallets into Privacy Pools v2 over Tor.
- **Tor-Isolated ENS + Basenames (`wallet/engine/src/stealth.rs`):** Full `resolveEns` with `CCIP-Read` (ERC-3668) + **ENSIP-10** wildcard resolution (`MAX_ENS_WILDCARD_DEPTH = 8`, RFC-1035 DNS wire encoding, ERC-165 `0x9061b923`, `IExtendedResolver.resolve(bytes,bytes)`) for `.eth` and `.base.eth` Basenames strictly over isolated Tor circuits.
- **Formal & Compatibility Study (`formal/lean/CloakPPv2/`, `docs/0xbow-compatibility-study/`):**
  - 21 machine-checked Lean 4.36 theorems (`0 sorry`, axioms `⊆ {propext, Quot.sound}`): bounded `1×2` BN254 `ValueConservation` integer conservation + label inheritance, `SpentNullifierMonotonicity` across verifier upgrades, and `BinaryCarryGadget` (`GF(2)` binary-field carry-witness equivalence).
  - 15 deterministic SDK reference vectors (`ppv2_compat_vectors.rs`), observer privacy-boundary matrix, and preliminary component benchmarks.

**Major Features NOT Included Yet:**
1. **Pure-Rust Groth16 Prover:** Proving still delegates to the sandboxed Node.js worker (`@0xbow/privacy-pools-v2-sdk@1.1.0`) shipped via `anon_funds_ppv2` runtime pack; not yet replaced with native Rust Poseidon + native Groth16 (`ark-groth16` / Rapidsnark). Also needs SDK baseline alignment with 0xbow's `@privacy-pools-v2/sdk@1.2.0` artifact.
2. **Milestone 1 Real-Contract Unification:** `ppv2_milestone1_process_crash.rs` currently runs OS `SIGKILL` against a local relay/chain emulator rather than a live local Anvil deployment of 0xbow's Solidity contracts with real Groth16 proof generation + on-chain verification.
3. **Hardware-Signed PPv2 Spend Keys:** No Ledger/Trezor BabyJubjub EdDSA-Poseidon firmware signing yet (tracked against ZKNOX `ZKNOX-HW-PRIVACY`).
4. **Arbitrary Multi-Input `N×M` Consolidation & Cross-Device Encrypted Note Sync:** Current flows focus on `1×2` / SDK-default note selection and single-device encrypted `CSW2` state (no encrypted cloud/peer sync of recovery hints).
5. **Custom ASP Selection UI:** Cloak uses frozen verified chain manifests with 0xbow's default ASP; user-selectable alternative ASPs are not yet exposed in UI.

---

### 1.2 `RAILGUN / Kohaku` + Native EVM Wallet-Signer — ~70% of Wallet Surface (**Core Live / Mainnet Swaps Audit-Gated**)

**Implemented inside Cloak (`wallet/engine/src/`):**
- **Kohaku Rust Core (`kohaku-railgun`, `kohaku-railgun-poi`, `kohaku-railgun-sync`):** Native Rust 12-word BIP-39 / `0zk` derivation, read-only viewing-key import & export (`exportViewingKey`), Local Merkle PPOI range sync (zero blinded-commitment lookups), shield/unshield/private transfer quoting & execution, signed `sync-cache-v2` dual-signature fast sync (`syncCacheStatus`, `installSyncCache`), and BN254 security advisory (`bn254Advisory`).
- **Multi-Chain & Phase 2/3 Surface (`chains.rs`, `phase2_views.rs`, `phase3_swap_ai.rs`):** 8-network capability catalog (Ethereum, Arbitrum, Polygon, Base, Optimism, Sepolia, Base Sepolia, local test chain), note/UTXO breakdown, activity history with CSV-injection-safe export, ephemeral vault sweep (`ephemeralVaults`, `sweepEphemeral`), live privacy self-audit (`privacyAudit`), and quote builders for private swaps (CoW/Across/CCTP) & Private AI funding.
- **Native Wallet-Signer Upgrade (`clear_sign.rs`, `safe_vault.rs`, `defi_modules.rs`, `hardware.rs`, `typed_intents.rs`, `stealth.rs`):**
  - **ERC-7730 Clear-Signing:** Offline/live ABI intent decoding, risk flags, simulation, and cryptographic review-binding digests (`clearSignPreview`, `eip1559SignAndBroadcast`).
  - **ERC-20 Allowance Scanner & Revoker:** Live Tor-routed scan + clear-signed revoke (`allowanceScan`, `allowanceRevokeBuild`, `allowanceRevokeBroadcast`).
  - **Safe v1.4.1 Multisig & Zodiac Daily Caps:** EIP-712 `safeTxHash`, owner quorum/daily-cap policy evaluation, social recovery config (`safeState`, `safeTxPreview`, `safeTxExecute`).
  - **Local DeFi Reads & Plans:** Lido / Rocket Pool staking reads & clear-signed transaction plans (`defiReadState`, `defiBuildPlan`).
  - **USB-Only Hardware Custody:** Ledger & Trezor USB HID scanning, deterministic derivation, and hardware tx signing — Bluetooth strictly blocked (`hardwareDevices`, `hardwareDeriveWallet`, `hardwareSignTx`).
  - **ERC-5564 Stealth Addresses & Typed Constrained Intents:** Atomic announce enforcement (`stealthAddress`), raw tail-call blocking (`prepareTypedIntent`).

**Major Features NOT Included Yet:**
1. **Mainnet RAILGUN Atomic Swap & AI-Funding Broadcaster Execution:** Compile-time gated behind default-off Cargo feature `railgun-mainnet-audited` (`wallet/engine/src/real_rails.rs:141`). On Ethereum/Arbitrum/Polygon mainnet, RAILGUN swaps and RAILGUN Fund AI are **quote preview only** until audited gasless RelayAdapt broadcasters ship. (Live execution works on Sepolia & local test chain.)
2. **Base Native RAILGUN Pool:** RAILGUN itself has no native pool on Base (Cloak routes Base users to Privacy Pools v2).
3. **Full Kohaku Broadcaster Network (Waku/P2P Relayer Discovery):** Relayer selection is manifest/config driven rather than live P2P Waku broadcaster mesh discovery.
4. **ERC-5564 Stealth Announcement Indexer / Background Scanner:** Cloak derives & formats stealth meta-addresses + registration calldata, but does not yet run an automated background scanner for incoming stealth announcements.

---

### 1.3 `Zcash (Orchard / NU7-Ready)` — ~60% of Shielded Wallet Surface (**Testnet Beta Only; Mainnet Audit-Gated**)

**Implemented inside Cloak (`ZcashWallet.swift`, `ZcashWalletVault.swift`, `ZcashWalletView.swift`, `windows/src-tauri/src/zcash_wallet.rs`, `zcash_vault.rs`, `ZcashWalletView.tsx`):**
- **Strict Custody Isolation:** Independent 24-word BIP-39 / ZIP-32 (`zip32-nu7-ironwood`, QSK-ready) vault stored completely separately from EVM 12-word seeds & `.cloakvault` v1 files.
- **SHA-256-Pinned Sandboxed Sidecar (`cloak-zcash-wallet`) + Runtime Pack (`anon_funds_zcash`):** Downloaded on demand with live progress & verified GitHub release link on macOS; pinned binary verification before launch on all desktop OSes.
- **Tor-Only Default Transport:** Routes `lightwalletd`/Zaino gRPC (`testnet.zec.rocks:443` or `lightwalletd.testnet.electriccoin.co:9067`) over Cloak's isolated Tor circuit; fails closed in `Local only` or if Tor is unavailable (never silently falls back to clearnet).
- **Shielded-Only UX & Crash Recovery:** Unified Address (Orchard) receive/send with exact Zatoshi fixed-point parsing, `outcomeUnknown` post-broadcast reconciliation blocking double-spends until chain confirmation resolves, and encrypted recovery export.

**Major Features NOT Included Yet:**
1. **Mainnet Unlock:** Compile-time locked behind `CLOAK_ZCASH_MAINNET_AUDITED` (`ZcashWalletVault.swift:9`, `zcash_wallet.rs:250`) pending Phase 4 independent cryptographic security audit.
2. **BIP-39 Passphrases:** Explicitly rejected in v1 (refuses silent empty-passphrase derivation).
3. **ZIP-321 Payment Request URI / QR Scanning & Viewing-Key-Only Accounts:** Not yet wired.
4. **OHTTP Transport Mode (Zodl Parity):** Only Tor SOCKS5 + opt-in direct TLS exist; no OHTTP relay option yet.
5. **Cross-Rail Private Swaps (ZEC ↔ EVM Private Pools):** No atomic swap / shielded bridge between Zcash Orchard and Privacy Pools v2 / RAILGUN yet.

---

### 1.4 `leanEthereum (leanPCS / leanSPHINCS / EIP-8141 + EIP-8288 + EIP-8182 / ERC-8499)` — ~45% of Research/Interop Surface (**Experimental / Devnet Prototype**)

**Implemented inside Cloak (`wallet/lean-interop/`, `wallet/engine/src/{lean_pcs,lean_sphincs,pq_frames,frames_account}.rs`):**
- **Real Upstream Cryptography:**
  - Native `leanSPHINCS` keygen, signing, and verification wired directly to upstream `leanEthereum/leanVM`.
  - Real upstream WHIR `pcs_claim` commit/open/verify (`leanPcsProveWhirClaim`, `n = 15..28`) over `GF(2^192)` with peak-RSS and microsecond telemetry.
  - **Executable `GF(2)` Carry-Witness Gadget (`ppv2_binary_gadget.rs`):** Bit-level `ValueConservation(1,2)` carry-chain + label-inheritance witness generator, deterministic bit-packer into `GF(2^192)` multilinear table, and real WHIR PCS opening/verification under `EvidenceLevel::PcsOpeningVerified` + `HidingMode::NonZkPrototypeGf192`.
- **Protocol Profiles & Wire Encoders:**
  - Byte-exact RLP `eth_sendProofWrapper` encoder for **`daisugi-devnet-0`** (Nethermind `feature/eip8288-lean`), `ethrex` profile, and experimental **`eip8182-draft`** profile (`EIP-8250` keyed nullifier nonces + `EIP-8272` recent-root frames).
  - EIP-8141 proof-frame sighash computation (eliding proof bytes) + `CSW2` PQ nonce-reservation journal (`pq_frames.rs`, `frames_account.rs`).
- **Unforgeable Orthogonal Verification Evidence (`wallet/lean-interop/src/traits.rs`):** Private-field `Serialize`-only `VerificationEvidence` + `HidingAttestation` separating untrusted `*Report` DTOs from verified capabilities and blocking `NonZkPrototypeGf192` from ever accepting `RealWalletNote`.
- **Benchmarks (`cloak-lean-bench`):** Reproducible Apple Silicon JSON output compatible with `leanPCS#10` / `leanBench` / `csp-benchmarks`.

**Major Features NOT Included Yet:**
1. **ZK-WHIR Hiding over `GF(2^128)`:** Blocked upstream on `leanEthereum/leanPCS#9` and `PR #15` (current upstream prototype is non-hiding `GF(2^192)`).
2. **Full `Transact(1,2)` Binary-Field PIOP:** Current carry-witness gadget covers `ValueConservation(1,2)` + label inheritance only — does **not** yet constrain Poseidon/Keccak Merkle membership, keystore ownership, nullifier derivation, or EIP-8288 on-chain PIOP execution.
3. **Production Ethereum Mainnet/L2 Support:** Ethereum Hegotá / PQ fork specs remain draft; native frames are hard-blocked on Mainnet/Base/Sepolia by `capability_registry`.
4. **Live Multi-Client PQ Devnet Interop:** Daisugi currently runs single-client Nethermind; ethrex M3a/M3b leanPCS aggregation is still upstream work-in-progress.
5. **Hardware PQ Signer Integration:** No USB HID `leanSPHINCS` / `ETHFALCON` / `ETHDILITHIUM` firmware signing yet.

---

## 2. Local Coding/Personal Agents & `Cloak Incognito` Compatibility

### 2.1 Current State (Exact Code Reality)

| Agent Surface | Can It Drive Private Funds Today? | Exact Mechanism & Current Limitations |
|---|---|---|
| **CloakDoor Local HTTP API (`127.0.0.1:8742`)** | **Partially Yes (Propose-Only for PPv2)** | `handle_private_pay_capabilities` & `handle_private_pay_propose` (`core/crates/cloak-door/src/server.rs:1117-1152`) let admitted local apps/agents query private-pay capability (`privacy-pools-v2-base-usdc`, `privacy-pools-v2-eth`) and submit spend proposals into the persistent, file-locked **`ShieldedGrantLedger`** (`data_dir/wallet/shielded-grants.json`, formally verified by `ShieldedGrantLedger.tla` / 5 configs). Host-owned `GuardrailInput` is evaluated server-side (caller cannot bypass privacy guardrails), `publicStreamForbidden: true`, and `mode: "propose_only_host_touch_id"`. |
| **`app_platform` MCP Server (`cloak_*` tools)** | **No (0 Wallet/Private-Funds MCP Tools Yet)** | `core/crates/cloak-core/src/` registers 87+ MCP tools across Context Packs, Notebooks, Taskmarket, Orbio, Pearl, Arkhai, POIDH, Yukon, Routines, etc., but **zero** `cloak_wallet_*`, `cloak_ppv2_*`, `cloak_zcash_*`, or `cloak_ens_*` MCP tools exist yet. |
| **Cloak Incognito Mode (14 Wired Coding Agents: Claude Code, Codex, Hermes, OpenCode, Pi, etc.)** | **Indirectly Only (AI Compute & Work Flows)** | Cloak Incognito routes agent LLM traffic through `127.0.0.1:8742` with Privacy Shield + Tor, and users can fund Venice/OpenGradient/Taskmarket/Darkbloom from the Private Funds GUI so Incognito agents run on privately funded credits. However, an agent inside Cloak Incognito **cannot yet call an MCP tool** to inspect shielded capabilities, resolve `.eth`/`.base.eth` via Tor ENSIP-10, rehearse a clear-signed/Safe/PPv2/Zcash tx into the Proposals Inbox, or reconcile pending private ops. |
| **Proposals Inbox End-to-End Execution Bridge** | **Partial (Ledger Reserved, GUI Approval Hook Incomplete)** | `ShieldedGrantLedger` persists `PendingHostApproval` reservations in `shielded-grants.json`, but there is not yet an end-to-end Proposals Inbox UI card that consumes a `ShieldedGrantLedger` reservation, shows the Privacy Exposure + ERC-7730 clear-sign sheet, collects Touch ID, triggers `cloak-wallet` proving/broadcast, and finalizes/releases the ledger reservation on settlement or abort. |

### 2.2 Non-Negotiable Agent Security Boundary (Preserve in All Next Phases)
- **Zero-Secret Boundary:** No agent (local, Cloak Incognito, or remote lease) may EVER read mnemonics, viewing keys, note secrets, ZK witnesses, or raw signing keys.
- **Strictly Propose-Only + `PolicyEpoch` Binding:** Agents may read sanitized capabilities/posture, resolve ENS over Tor, run offline previews/simulations, and create `PolicyEpoch`-pinned proposals bound to an exact `plan_sha256` and `ShieldedAuthorityScope` budget cap.
- **Human Owner Approval Always Required:** Every spend, broadcast, allowance revoke, Safe execution, or recovery export MUST require live local biometric / OS owner authentication (Touch ID / Windows Hello / Polkit) in the native Cloak GUI.
- **Zero Public Receipt Leakage:** Private-rail receipts MUST carry `ReceiptVisibilityPolicy::PrivateLocalEncryptedOnly` and NEVER enter public x402/MPP payment streams (paired with default-deny hardening in `regents-ai/regents#23`).

---

## 3. Human User Setup, Public vs. Allowlist Status, and `regents.sh/cloak/guides`

### 3.1 Setup & Access Matrix

| Platform / Rail | Public Today or Allowlist? | Human User Setup Required | Terminal / Technical Skill Required? |
|---|---|---|---|
| **0xbow Privacy Pools v2 (Ethereum / Base / Sepolia)** | **100% Public** (no company allowlist; standard public on-chain ASP screening applies per deposit) | 1. Open **Private** tab → sign local Beta Terms.<br>2. Create/import 12-word EVM wallet (or plug in USB Ledger/Trezor).<br>3. Click **Download** on the SHA-256-verified `anon_funds_ppv2` runtime pack.<br>4. Click **Prewarm circuits** → Deposit ETH/USDC → wait for ASP approval → Withdraw/Transfer/Fund AI. | **No.** 100% GUI on macOS (Windows/Linux need runtime-pack auto-download parity — see §4). |
| **RAILGUN / Kohaku (Ethereum / Arbitrum / Polygon / Sepolia)** | **Public protocol**, but **Mainnet Swaps & RAILGUN Fund AI are compile-time gated** (`railgun-mainnet-audited` off by default) | Shares the same 12-word EVM wallet. Bundled `cloak-wallet` auto-syncs PPOI & prewarms artifacts over Tor. Optional viewing-key import for read-only mode. | **No.** 100% GUI. (Mainnet private exits should use Privacy Pools v2 until RAILGUN broadcasters pass audit.) |
| **Zcash (Orchard)** | **Public Zcash Testnet Beta**; **Mainnet compile-time locked** (`CLOAK_ZCASH_MAINNET_AUDITED` off until Phase 4 audit) | 1. Open **Private → Zcash (ZEC)**.<br>2. Download SHA-256-verified `anon_funds_zcash` runtime pack (inline modal with progress + GitHub release link).<br>3. Create separate 24-word ZIP-32 wallet.<br>4. Fund from a public Zcash testnet faucet. | **No.** 100% GUI on macOS; testnet faucet step is browser-based. |
| **Native Signer (Clear-Sign, Allowance Revoker, Safe v1.4.1, DeFi, ENSIP-10)** | **100% Public** (on-chain Ethereum/Base/L2 contracts + USB Ledger/Trezor) | Uses existing Cloak EVM wallet or USB HID hardware wallet. Zero extra runtime packs. | **No.** 100% GUI. |
| **leanPCS / Daisugi devnet-0 / 0xbow Compat Study** | **Public open-source devnet & repos** (no allowlist; public Daisugi faucet), **research preview only** | Interactive WHIR card is in `Cloak Dev` builds (`--features lean-pcs-experimental`). Full `cloak-lean-bench`, Lean 4.36 theorem checks, and live Daisugi devnet tx tests require CLI. | **Yes (developers/researchers only).** Rust + Lean 4.36 CLI for full reproduction. |

### 3.2 `regents.sh/cloak/guides` Documentation Audit
- **Currently Linked:** `README.md:307` points to `https://regents.sh/cloak/guides` for the Privacy Pools v2 Guide.
- **In-Repo Technical Docs Already Written:**
  - `docs/privacy-pools-v2-spec.md`
  - `docs/zcash-wallet.md` & `docs/zcash-testnet-qa.md`
  - `docs/shielded-wallet-privacy-model.md`
  - `docs/wallet-security.md`
  - `docs/pq-frames-spec.md`
  - `docs/0xbow-compatibility-study/{README,RFC-ppv2-1x2-compatibility,PROOFS-correspondence,PRIVACY-BOUNDARY}.md`
- **Action Item (Guides Gap):** Create dedicated, user-facing, non-technical web guides at `regents.sh/cloak/guides` and deep-link them inside Cloak's onboarding & empty states:
  1. `regents.sh/cloak/guides/privacy-pools-v2` — step-by-step Deposit → ASP Approval → Relayed Withdraw / Private AI Funding + anonymity-set hygiene (avoiding exact-amount & timing footguns).
  2. `regents.sh/cloak/guides/zcash-shielded` — why Zcash uses a separate 24-word vault, Testnet Beta walkthrough, recovery & `outcomeUnknown` reconciliation.
  3. `regents.sh/cloak/guides/railgun-kohaku` — viewing keys, Local Merkle PPOI, BN254 advisory posture, and when to choose Privacy Pools v2 vs. RAILGUN.
  4. `regents.sh/cloak/guides/clear-signing-safe-hardware` — USB Ledger/Trezor custody, ERC-7730 clear-signing, allowance revocation, and Safe v1.4.1 daily caps.
  5. `regents.sh/cloak/guides/leanpcs-pq-research` — developer guide for running `cloak-lean-bench`, Lean 4.36 proofs, and Daisugi devnet-0 tests.

---

## 4. Windows & Linux Port Status (Detailed Parity Audit)

Because Cloak's cryptographic engines (`wallet/engine` → `cloak-wallet`, `cloak-zcash-wallet`, `wallet/lean-interop`) are pure Rust, the backend logic is cross-platform. The Tauri v2 desktop app (`windows/src-tauri/` + `windows/src/`) serves **both Windows and Linux**.

### 4.1 Already Ported to Windows & Linux (`windows/`)
- **Tauri Backend (`windows/src-tauri/src/shielded_wallet.rs`, `shielded_phase3.rs`, `shielded_hw.rs`, `wallet_vault.rs`, `zcash_wallet.rs`, `zcash_vault.rs`):**
  - Unified `shielded_wallet_call` IPC covering **30+ operations**: RAILGUN lifecycle/sync/quote/send/viewing-key, full Privacy Pools v2 (`privacyPoolsState/Prewarm/Sync/Prepare/Execute/Reconcile/Phase2Plan`), `resolveEns`, `stealthAddress`, `bn254Advisory`, `leanPcsProveWhir`, `poolStats`, `notesAndUtxos`, `activityHistory`, `ephemeralVaults`, `sweepEphemeral`, `privacyAudit`, `privateSwapQuote/Execute`, `fundAiQuote/Execute`, USB HID `hardwareDevices/Derive/SignTx`, `clearSignPreview`, `allowanceScan/Revoke`, `safeTxPreview/State/Execute`, `defiReadState/BuildPlan`.
  - Full `zcash_wallet_call` IPC with strict OS secret store (`DPAPI` on Windows, Freedesktop Secret Service `oo7` on Linux), SHA-256 sidecar pin verification, and fail-closed Tor routing.
  - OS owner re-authentication (`confirm_owner_for` — Windows Hello / Linux Polkit/PAM) and clipboard auto-clear (`clipboard_guard.rs`).
- **React Frontend (`windows/src/`):**
  - `ShieldedWalletView.tsx`, `PrivacyPoolsPanel.tsx`, `ZcashWalletView.tsx`, `ShieldedPrivateSwapPanel.tsx`, `ShieldedNotesDrawer.tsx`, `ShieldedVaultAuditPanel.tsx`, `ShieldedHardwareCustodyCard.tsx`, `WalletSignerToolsPanel.tsx`, `ShieldedWalletActionModal.tsx`, `PrivacyFactMatrix.tsx`.

### 4.2 Remaining Windows & Linux Parity Gaps (Ready for Assignment)
1. **Runtime Pack Auto-Downloader UI & Manager (`anon_funds_ppv2`, `anon_funds_zcash`):** macOS has `RuntimePackManager` with resumable SHA-256 downloads, live progress, cancel/retry, GitHub release version links, and pre-action gating inside modals. Windows/Linux still depend on pre-staged sidecars (`stage-wallet-dev.ps1`) and lack the interactive in-app downloader UX.
2. **Work & Cloud → Private Funds Deposit Bridge + PPv2 1-Click AI Funder UI:** macOS has `PrivateWalletDepositBridge.swift`, `FundedWorkCloudWalletsSection`, and `ShieldedPPv2CloudWorkFunderView` (with bucket split scheduler for Venice/Taskmarket/Darkbloom/OpenGradient/Surplus). Port these flows to `windows/src/`.
3. **ENSIP-10 `wildcardUsed` / `.base.eth` Indicator in `PrivacyPoolsPanel.tsx`:** Backend `resolveEns` automatically inherits the new Rust ENSIP-10 wildcard + `.base.eth` resolver, but `windows/src/components/PrivacyPoolsPanel.tsx:60` (`ensPreview`) does not yet render the `wildcardUsed` / Basenames badge.
4. **Cloak Dev `leanPCS` / `GF(2)` Carry-Gadget Interactive Card:** `leanPcsProveWhir` is already wired in `windows/src-tauri/src/shielded_wallet.rs:1088`, but there is no React dev card displaying WHIR telemetry, `NonZkPrototypeGf192` guards, or `ppv2_binary_gadget` round-trips.
5. **OS-Level Sandbox & Hardware Verification Matrix:** End-to-end verification of `cloak-wallet` + `anon_funds_ppv2` Node worker + `cloak-zcash-wallet` under **Windows AppContainer (`cloak-win-sandbox`)** and **Linux `bubblewrap` + Landlock + Ubuntu 24.04 AppArmor + `udev` HID rules** (Ledger/Trezor).

---

## 5. Cloak-Unique Ecosystem Synergies (Only Possible in Cloak's Full Stack)

No standalone browser-extension wallet, standalone LLM wrapper, or standalone privacy SDK can build these six flows — they exist **only** because Cloak combines **local + anonymous cloud AI, Privacy Shield, Work apps, Personal Agent Home (`Proposals` + `TaskGrant`), bundled isolated Tor, and multi-rail ZK/PQ wallets** in one native desktop app:

1. **Unlinkable Private AI Compute Funding (`0xbow` / `RAILGUN` / `Zcash` → `Venice`, `OpenGradient`, `Surplus`, `Pearl`, `Orbio`, `Arkhai`):**
   - Users fund cloud AI inference, confidential GPU leases, or remote agent workspaces directly from shielded notes via fresh ephemeral addresses + Tor + privacy-preserving split schedules.
   - **Why partners care:** 0xbow and Zcash get a recurring, high-utility real-world *spend* sink (private AI compute, not just holding/mixing); AI providers (Venice, OpenGradient, Arkhai, Pearl) gain truly anonymous paying users without forcing KYC cards or doxxed EOAs.
2. **Closed-Loop Private Work Economy (`Taskmarket`, `Darkbloom`, `Antseed`, `Yukon`, `POIDH` ↔ Private Funds):**
   - Earnings from agentic work/bounties/compute-sharing flow through Cloak's Deposit Bridge straight into Privacy Pools v2 or RAILGUN — automatically checked by Cloak's **anti-footgun guardrails** (bucket sizing, wait-window hints, persona-separation checks so a user never accidentally shields \$15.921027 and immediately withdraws \$15.921027 to a linked address).
3. **Agent-Proposed, Biometric-Cleared ZK Payments (`Cloak Incognito` + `Personal Agent Home` × `ShieldedGrantLedger`):**
   - Coding agents (Claude Code, Codex, Hermes, Pi) or Cloak Routines can autonomously assemble complex private payments, Safe multisig proposals, or DeFi transactions under per-merchant `ShieldedAuthorityScope` budgets, while Cloak's host enforces **ERC-7730 plain-English clear-signing**, **"Who can see this?" privacy exposure**, `PolicyEpoch` pinning, and Touch ID/Windows Hello before a single key is touched.
4. **Native Local Proving Coordinated with Local AI (`MemoryGovernor` × `0xbow` / `Zcash` / `leanEthereum`):**
   - Heavy ZK/PQ provers (Groth16, Halo2/Orchard, WHIR/STARK) crash browser extensions and fight local LLMs (`MLX`/`llama.cpp`) for unified memory. Cloak's `MemoryGovernor` cleanly coordinates mutual exclusion (evicting/hibernating idle local model weights before heavy proving and reaping idle workers afterward) while guaranteeing isolated Tor circuits and `SIGKILL`-verified crash recovery.
5. **The `0xbow` × `leanEthereum` Post-Quantum Migration Bridge:**
   - Following the Dec 6, 2026 EF BN254 advisory and Hegotá PQ roadmap, privacy pools urgently need a credible path off BN254 Groth16 without destroying existing anonymity sets. Cloak is uniquely positioned as the **independent native reference wallet** pairing 0xbow's live PPv2 note semantics with Lean 4.36 machine-checked specs (`CloakPPv2`), `GF(2)` carry-witness gadgets, and `leanPCS`/`EIP-8141`/`EIP-8182` interop fixtures.
6. **Human-Readable Private Identity Over Tor (`ENSIP-10` + `.base.eth` Basenames + `ERC-5564` Stealth):**
   - Users and agents can pay `alice.base.eth` or `bob.eth` privately over Tor-isolated CCIP-Read + wildcard resolution into shielded notes or fresh stealth addresses, with zero IP-to-name-lookup leakage to Infura/Alchemy/Base gateways.

---

## 6. 10× Architectural, UI & Code Improvements (Speed, Cost, Scalability, Utility, Memory/Disk)

### 6.1 Speed (5–10× Faster Proving, Sync, and Quote Latency)
1. **Replace the Node.js `anon_funds_ppv2` Worker with a Native Rust Prover:**
   - Today: spawning Node + loading `@0xbow/privacy-pools-v2-sdk` + snarkjs WASM Groth16 adds ~800ms–1.5s cold start and slow JS/WASM proving.
   - 10× Fix: Build a native Rust PPv2 prover inside `cloak-wallet` reusing 0xbow's open-source native Rust BN254 Poseidon (`modules/native-poseidon`) + `ark-groth16` (or C++/Metal Rapidsnark) with zero JS runtime. Keeps 100% vector compatibility via `ppv2_compat_vectors.rs`.
2. **Pre-Warmed Isolated Tor Circuit Pool by Request Class:**
   - Today: sequential Tor circuit setup across ENS `resolver()` → `ERC-165` → `CCIP-Read` gateway → ASP leaves → relayer quote adds multi-second tail latency.
   - 10× Fix: Maintain a small pool of pre-built, request-class-isolated Tor circuits (`ens_ccip`, `asp_sync`, `rpc_read`, `relayer_submit`) that rotate per transaction while eliminating cold handshake stalls.
3. **Incremental SQLite WAL State + Signed `sync-cache-v2` Across All Rails:**
   - Extend Kohaku's signed `sync-cache-v2` pattern to Privacy Pools v2 ASP trees and Zcash Orchard compact blocks so first-launch sync takes seconds instead of minutes.

### 6.2 Cost (User Fees, Gas & Engineering Maintenance Cost)
1. **Single Schema Source of Truth (`wallet-contract` Codegen):**
   - Today: every new RPC field (like `wildcardUsed`) must be hand-mirrored across `wallet/engine/src/protocol.rs`, `app/Sources/CloakChat/*.swift`, `windows/src-tauri/src/shielded_wallet.rs`, and `windows/src/types/shieldedWallet.ts`.
   - 10× Fix: Generate Swift `Codable` structs and TypeScript interfaces directly from Rust `schemars` JSON Schema definitions in CI — eliminates cross-language drift bugs and cuts ~1,500+ LOC of manual glue.
2. **Fee + Anonymity-Bucket Co-Optimizer:**
   - Score candidate deposit/withdraw splits jointly by `(anonymity_set_gain, relayer_fee_bps, L1/Base gas)` so users don't overpay relayer fixed fees on tiny splits or create unspendable dust notes.
3. **Self-Sponsored Shielded Gas Readiness (`EIP-8141` + `EIP-8182`):**
   - Keep `wallet/lean-interop`'s `eip8182-draft` profile tracking upstream devnets so Cloak can drop relayer fee overhead the moment protocol-native shielded gas lands.

### 6.3 Code Scalability & Modularity
1. **Decompose Monolithic Dispatchers into Uniform `PrivacyRail` Trait Modules:**
   - `wallet/engine/src/session.rs` (~3,200 LOC), `windows/src-tauri/src/shielded_wallet.rs` (~1,491 LOC), and `ShieldedPrivacyPoolsView.swift` (~1,260 LOC) mix rail-specific state with shared custody/IPC plumbing.
   - 10× Fix: Define a clean Rust `PrivacyRail` trait (`capabilities`, `sync`, `prepare`, `execute`, `reconcile`, `export_recovery`) and a shared `RecoveryJournal` + `GuardrailEngine` used uniformly by Privacy Pools v2, RAILGUN, Zcash, Aztec, and SEAL.
2. **Expose `cloak_wallet_*` Propose-Only MCP Tools via `app_platform`:**
   - Wire 6 strictly scoped read/propose MCP tools into `core/crates/cloak-core` + `cloak-door`:
     - `cloak_wallet_capabilities` (read-only rail/chain/Tor posture — zero balances/keys)
     - `cloak_wallet_resolve_ens` (Tor-isolated ENS + ENSIP-10 + `.base.eth` resolution)
     - `cloak_wallet_clear_sign_preview` (offline ERC-7730 + Safe + DeFi risk decode)
     - `cloak_wallet_propose_private_pay` (writes `PolicyEpoch`-bound reservation into `ShieldedGrantLedger` + Proposals Inbox)
     - `cloak_wallet_propose_tx` (proposes allowance revoke / Safe tx / DeFi plan into Proposals Inbox)
     - `cloak_wallet_reconcile_op` (safe idempotent reconciliation of an already-submitted `op_id`)
3. **CI-Enforced Lean 4.36 + Anvil Real-Groth16 `SIGKILL` Job:**
   - Add a pinned Lean 4.36 GitHub Actions workflow (`./formal/check.sh --require-prover --require-lean`) and a Milestone-1 Anvil + Groth16 + OS `SIGKILL` integration job so theorem & recovery regressions can never slip into `main`.

### 6.4 User Utility & Anti-Footgun UX
1. **Intent-First "Private Pay" Composer:**
   - Let users type *"Pay 25 USDC privately to `alice.base.eth`" or "Fund Venice with $20 privately"* — Cloak automatically selects the best live rail (e.g., Base Privacy Pools v2 for low fees + live mainnet settlement, or Zcash Orchard for ZEC), shows a plain-English **"Who can see this?"** card (Recipient / Public Chain / Relayer / ASP / Outside Services), flags anonymity-set warnings, and executes after one Touch ID confirmation.
2. **Universal Pre-Action Readiness (Standing Rule Parity on Windows & Linux):**
   - Port macOS's inline runtime-pack download modal (live progress bar, cancel/retry, verified SHA-256 + full GitHub release URL) to Windows & Linux so no user ever hits a dead-end "install pack first" error.
3. **Unified Encrypted Recovery Kit (`.cloakvault` v2):**
   - Offer a single Touch ID-sealed offline backup bundle (with clear domain separation) capturing EVM 12-word recovery metadata, Zcash 24-word + birthday height, PPv2 note-recovery hints, and Safe policy configs, with a guided "Verify Backup" dry-run test.

### 6.5 Memory & Disk Footprint (10× Leaner)
1. **Drop Bundled Node.js + `node_modules` from `anon_funds_ppv2`:**
   - Replacing the Node worker with native Rust saves **~150–250 MB disk** per install and **~200–400 MB peak RSS** during proving.
2. **Wire All ZK/PQ Provers into `MemoryGovernor` Mutual Exclusion:**
   - Before starting Groth16 / Orchard / WHIR proving, acquire a `MemoryGovernor` heavy-proving lease (hibernating idle MLX/llama.cpp models if free RAM is tight), and immediately call `evict_worker_if_idle` + OS trim (`malloc_trim` on Linux, `EmptyWorkingSet` on Windows) after proof completion.
3. **`mmap` + `MADV_DONTNEED` for Circuit Keys & Params:**
   - Memory-map Groth16 `.zkey` and Sapling/Orchard parameter files read-only instead of copying them into heap buffers, and share verified circuit blobs across chains (e.g., identical PPv2 `Transact(1,2)` `.zkey` used on Sepolia, Base, and Ethereum) via content-addressed storage.

---

## 7. Next-Phase Work Assignment Backlog (Ready for Parallel Coding Agents)

Each worktree below is cleanly scoped to minimize file overlap and stay within Cloak's production LOC ceiling (`<= 306,000`):

| Priority | Proposed Worktree / Branch | Owned Directories | Concrete Deliverable & Acceptance Criteria |
|---|---|---|---|
| **P0** | `feat/mcp-private-pay-proposals` | `core/crates/cloak-core/src/`, `core/crates/cloak-door/src/`, `app/Sources/RegentsCloak/` (Proposals Inbox hook) | Expose 6 propose-only `cloak_wallet_*` MCP tools (usable by local agents & Cloak Incognito) + end-to-end Proposals Inbox UI card consuming `ShieldedGrantLedger` reservations -> Touch ID -> `cloak-wallet` execute -> finalize/release ledger; zero secret exposure; TLA+ conformance passing. |
| **P0** | `feat/windows-linux-ppv2-packs-bridge` | `windows/src-tauri/src/`, `windows/src/` | Port macOS inline runtime-pack downloader (`anon_funds_ppv2`, `anon_funds_zcash` with progress + GitHub release URLs), Work/Cloud Deposit Bridge, PPv2 1-click AI Funder, and ENSIP-10 `wildcardUsed` / `.base.eth` badge to Windows & Linux Tauri v2. |
| **P0** | `feat/ppv2-milestone1-anvil-groth16` | `wallet/engine/tests/`, `scripts/`, `.github/workflows/` | Upgrade `ppv2_milestone1_process_crash.rs` (or add sibling Anvil lane) to execute real Groth16 proving against a real local Anvil deployment of 0xbow's pinned PPv2 contracts + OS `SIGKILL` + cold restart + recipient recovery + pinned Lean 4.36 GitHub Actions CI job. |
| **P1** | `feat/ppv2-native-rust-prover` | `wallet/engine/src/privacy_pools*`, `wallet/Cargo.toml` | Benchmark & prototype native Rust PPv2 Poseidon + `ark-groth16` / Rapidsnark prover passing all 15 `ppv2_compat_vectors.rs` fixtures, eliminating the ~200 MB Node.js worker dependency once verified against 0xbow's confirmed SDK `1.2.0` + circuit hashes. |
| **P1** | `feat/regents-guides-private-funds` | `regents` web repo (`platform/lib/regents_web/`), `app/Sources/RegentsCloak/`, `windows/src/` | Publish the 5 user guides on `regents.sh/cloak/guides/*` (Privacy Pools v2, Zcash, RAILGUN/Kohaku, Clear-Sign/Safe/Hardware, leanPCS Devnet) and wire contextual "Read Guide" links in Cloak empty states & onboarding modals. |
| **P1** | `feat/wallet-contract-codegen-and-rail-trait` | `wallet/engine/src/`, `scripts/`, `app/Sources/CloakChat/`, `windows/src/types/` | Extract uniform `PrivacyRail` trait out of `session.rs` and generate Swift/TypeScript wallet DTOs from Rust JSON Schema (`schemars`) to cut cross-language glue LOC and eliminate serialization drift. |
| **P2** | `feat/leanpcs-zk-whir-gf128-transact` | `wallet/lean-interop/`, `formal/lean/CloakPPv2/` | Track upstream `leanPCS#9` / `PR #15` for ZK-WHIR over `GF(2^128)`, extend `ppv2_binary_gadget.rs` + Lean 4.36 models toward hash/Merkle/nullifier constraints, and add `MemoryGovernor` hooks for heavy PQ/ZK proving. |
| **P2** | `feat/zcash-phase4-audit-ohttp` | `wallet/` Zcash sidecar, `app/Sources/`, `windows/` | Complete Phase 4 audit readiness checklist (`CLOAK_ZCASH_MAINNET_AUDITED`), add ZIP-321 URI parsing, and evaluate OHTTP transport mode alongside Tor (with explicit trust-model comparison per Zodl). |
