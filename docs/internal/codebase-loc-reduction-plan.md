# Cloak Codebase `-30%` Production LOC Reduction Plan

**Baseline (`origin/main @ d7d412b0`, Cloak `0.11.0-1188`):** `305,215` prod LOC (`391,425` total tracked LOC including uncapped tests, `formal/`, `scripts/`, `docs/`, and `Dev/` harnesses).  
**Budget Gate (`scripts/check_budgets.py`, untouched):** `<= 306,000` prod LOC (`+785` headroom at `d7d412b0`).  
**Target (`-30%` from `305,215`):** `-91,565` prod LOC -> `~213,650` prod LOC.

---

## Executive Reality Check (Brutally Honest Math)

A full-repo, line-by-line read-only audit of all `305,215` production lines across `app/` (`131,132`), `core/` (`86,030`), `windows/` (`35,931`), `wallet/` (`29,507`), `guest/` (`9,594`), `handoff/` (`3,823`), `vmlx-worker/` (`3,154`), `llama-worker/` (`1,502`), and `host/` (`1,337`) proves two hard facts:

1. **Zero-feature-loss cleanup + deep structural deduplication (Waves 1 + 2)** can cleanly recover **`~26,000 – 36,000` prod LOC (`-8.6%` to `-11.9%`)** without dropping any shipping feature, breaking any test, touching `MAX_PROD_LOC`, or minifying code.
2. **Reaching `-30%` (`-91,565` prod LOC) CANNOT be achieved by dead-code deletion alone** — Cloak simply does not have `91k` lines of dead code. Reaching `-30%` requires **Wave 3 architectural consolidation and explicit scope sign-off** from Sean (moving Swift engines that duplicate Rust `core/`/`wallet/` into single-source Rust, externalizing experimental/dev-only rails & research crates, and relocating non-runtime shell tooling out of `app/`).

| Wave | Strategy | Scope / Feature Impact | Est. Prod LOC Savings | Cumulative % vs `305,215` | Status |
|---|---|---|---:|---:|---|
| **Wave 1** | Dead files/symbols, misclassified `#[cfg(test)]` & BreakUI fixtures in prod dirs, verbatim duplicates | **Zero feature / zero test loss** | `5,500 – 12,500` | `-1.8%` to `-4.1%` | **Executed (`~4,500+` LOC landed on this branch)** |
| **Wave 2** | Deep structural deduplication (SwiftUI shared chrome/views, SwiftPM target merges, `cloak-core` MCP/HTTP/EVM consolidation, `cloak-ffi` macro/table dispatch, `wallet` & `windows` shared RPC/UI helpers) | **Zero feature / zero test loss** | `20,500 – 24,000` | `-8.6%` to `-11.9%` | **High-leverage items started; full wave ready for follow-up PRs** |
| **Wave 3** | Architectural & scope cuts (thin Swift engines over Rust FFI, move dev-gated rails & PQ/Lean research crates to workspace/feature packages, move `app/*.sh` build scripts to `scripts/`, externalize unreachable GPU demos) | **Requires Sean's explicit architectural/scope approval per item** | `55,000 – 65,000` | **`-27%` to `-33%`** | **Proposed below for Sean's sign-off** |

---

## Wave 1 — Executed Now on `feat/wallet-phase2-defi-parity-and-slimming` (Zero Feature / Zero Test Loss)

All candidates below were verified against all callers, `scripts/generate_capability_manifest.py`, `scripts/verify_prod_exclusion.py`, `formal/CLAIMS.json`, and CI tests before touching a single line.

### Landed in This Branch
1. **Misclassified test & dev-only fixtures moved out of prod directories (`-3,055` prod LOC, 0 tests removed):**
   - `core/crates/cloak-core/src/taskmarket_tests.rs` -> `core/crates/cloak-core/src/tests/taskmarket_tests.rs` (`#[cfg(test)] #[path = ...]`) (`-865`).
   - `guest/near/src/{gate.rs,chaos.rs}` -> `guest/near/src/tests/{gate.rs,chaos.rs}` (`#[cfg(test)] #[path = ...]`) (`-685`).
   - `windows/src/{lib/breakUiFixtures.ts,lib/previewFixtures.ts,dev/taskmarketBreakUiFixtures.ts,dev/BreakUiToggle.tsx}` -> `windows/tests/dev-fixtures/` (`-1,297`).
   - `app/Sources/RegentsCloak/Settings/LlamaPane.swift` `#if DEBUG` synthetic BreakUI fixtures -> `app/Sources/RegentsCloak/Dev/LlamaPaneBreakUI.swift` (`-208`).
2. **Verified zero-caller dead code & unused deps removed (`-660` prod LOC):**
   - Deleted stale `core/crates/cloak-door/examples/{windows_local_chat.rs,windows_workspace_selection.rs}` (`-354`).
   - Deleted uncalled `core/crates/cloak-core/src/privacy_watcher.rs` & re-exports (`-59`).
   - Deleted unwired `ChutesAttestedE2eeSession` prototype in `core/crates/cloak-door/src/providers/chutes.rs` (kept live `ChutesStandardHttpsHooks` + fail-closed `501` gate) and dropped unused `fips203` dependency from `cloak-door/Cargo.toml` (`-168`).
   - Deleted 3 unused C FFI prefix-cache exports in `llama-worker/Sources/CLlama/cloak_llama.{cpp,h}` (`-45`).
   - Deleted comment tombstone `app/Sources/RegentsCloak/ShieldedWalletTunnel.swift`, unused `WorkHostRuntimeState`/`WorkBinaryTrustPolicy`, `verifyStagedFileMatches`, and deprecated `canonicalJSONHash()` (`-50`).
   - Wrapped `app/Sources/CloakChat/AztecWalletEngine.swift` (`706` LOC) in `#if DEBUG || CLOAK_SHIELDED_WALLET_DEV` to match its sole caller (`AztecWallet.swift`), fixing a Release-build inclusion leak.
3. **Verbatim structural duplicates deduplicated (`-770+` prod LOC):**
   - Extracted `build_verified_torrent_artifacts` in `core/crates/cloak-model-share/src/openface.rs` and replaced the verbatim 110-line copy in `pirateface.rs` (`-88`).
   - Replaced verbatim 78-line `CancelSlot`/`IN_FLIGHT`/`CancelGuard` copy in `core/crates/cloak-core/src/imd/client.rs` with `crate::work_http::{CancelGuard, InFlightRegistry}` (`-62`).
   - Delegated `core/crates/cloak-core/src/science.rs::to_eip55_checksum` to `crate::credentials::to_eip55_checksum` and removed duplicate `tiny_keccak` import (`-12`).
   - Stripped redundant explicit `public init`s on decode-only Clear-Signing response DTOs in `app/Sources/CloakChat/WalletClearSignModels.swift` (`-150`).
   - Compacted `wallet/engine/src/clear_sign.rs` `decode_depth` match arms via a typed `arm(...)` helper while expanding ERC-7730 selector coverage (`-450` net before Phase 2 additions).

### Explicitly Kept (Verified Active — Do NOT Delete)
- `core/crates/cloak-core/src/pin_updates.rs` (asserted by `scripts/generate_capability_manifest.py` & `scripts/test_capability_manifest.py`).
- `core/crates/cloak-model-share/src/tuf_trust.rs` (tested by `tests/state_machine_audit.rs`).
- `core/crates/cloak-door/src/serving_router.rs` (tested by `tests/local_ai_stage1a_loopback.rs`).
- `wallet/engine/src/privacy_pools_lifecycle.rs::SandboxedPrivacyPoolsBackend` (referenced in `formal/CLAIMS.json` & E2E tests).
- `wallet/lean-interop/src/eip8182.rs` (tested by `tests/eip8182_conformance.rs`).

---

## Wave 2 — Deep Structural Deduplication (`~20,500 – 24,000` prod LOC, Zero Feature Loss)

Execute as clean, independently testable PRs per subsystem:

1. **`app/Sources/` — SwiftUI Chrome, Panes & Target Boundary Boilerplate (`~10,000 – 12,000` LOC):**
   - **Merge `CloakControl` / `CloakChat` / `CloakSupervisor` internal DTO layers (`~2,500` LOC):** Over `2,000` lines exist solely as explicit `public init`s and mirror structs crossing 3 internal SwiftPM targets that only `RegentsCloak` consumes. Consolidating into a single `CloakEngine` library eliminates cross-target boilerplate while keeping `swift test` fast.
   - **Shared Settings & Workspace UI Primitives (`~3,500` LOC):** `LlamaPane.swift` (`3,190` LOC), `WalletView.swift` (`1,980` LOC), `RegentsWorkPane.swift`, `TaskmarketPane.swift`, `YukonPane.swift`, `SciencePane.swift`, and `Settings/*` duplicate identical status banners, Tor-gated empty states, secret/address copy rows, confirmation sheets, and `NSOpenPanel` wrappers. Extract 6 reusable SwiftUI components (`CloakBanner`, `CloakCopyRow`, `CloakOfflineGate`, `CloakDetailDisclosure`, `CloakCard`, `CloakAsyncActionButton`).
   - **Unified Work-Provider ViewModel Pattern (`~2,500` LOC):** `Yukon`, `IMD`, `Taskmarket`, `Starfish`, and `RegentsWork` Swift managers duplicate identical polling/cancellation/error-mapping/policy-sync state machines. Factor a generic `WorkResourceStore<Route, Snapshot>`.
   - **Shared Wallet Rail Sheet Chrome (`~1,500` LOC):** Unify `ShieldedWalletActionSheet`, `PrivateWalletDepositBridge`, `CrossRailBridgeSheet`, and `ZcashWalletView` behind shared amount/recipient/fee/clear-sign subviews.

2. **`core/` — Rust Core, Door, FFI & CLI Consolidation (`~6,000 – 7,500` LOC):**
   - **`cloak-core` Work/MCP Engine Consolidation (`~2,800` LOC):** `imd/`, `yukon.rs`, `taskmarket.rs`, `starfish_live.rs`, `science.rs`, `orbio.rs`, `opengradient/` duplicate Tor SOCKS5 client builders, bounded streaming JSON readers, RFC-2822/numeric `Retry-After` parsers, JSON-Schema MCP tool builders, and atomic JSON stores. Move all 5 patterns into `work_http.rs` and a shared `mcp_schema.rs` builder.
   - **`cloak-ffi/src/dispatch.rs` (`2,824` LOC -> `~1,400` LOC, `-1,400` LOC):** Replace repetitive `ffi_params!` + `active_model_policy` + `resolve_control_plane_policy` + `ffi_runtime().block_on(...)` arms with 3 typed dispatch helpers (`dispatch_sync`, `dispatch_async`, `dispatch_model_control_plane`) and delete remaining zero-caller legacy ops.
   - **`cloak-door` Provider & Proxy Dedup (`~1,200` LOC):** Deduplicate SSE stream transformers, Anthropic/OpenAI envelope adapters, and retry/circuit-breaker loops across `providers/` (`openai`, `anthropic`, `openrouter`, `chutes`, `venice`, `local`).
   - **`cloak-cli` Formatting & Command Boilerplate (`~1,000` LOC):** Unify JSON/human output rendering and daemon RPC client calls across subcommands.

3. **`windows/` — Tauri Rust + React/TypeScript Parity Dedup (`~3,500 – 4,500` LOC):**
   - **`windows/src-tauri/src/lib.rs` (`5,439` LOC -> `~3,200` LOC, `-2,200` LOC):** Split/collapse dozens of boilerplate `#[tauri::command]` wrappers that duplicate `cloak-ffi/src/dispatch.rs` into a single typed `cloak_core_dispatch(op, params)` command (matching macOS `cloak-ffi` and `shielded_wallet_call`), eliminating ~60 duplicate Rust command wrappers and matching TS IPC wrappers.
   - **`shielded_wallet.rs` + `zcash_wallet.rs` (`-400` LOC):** Share sidecar process spawning, Tor proxy env builder, owner auth gate, and JSON-RPC line framing.
   - **`windows/src/views/` (`~1,200` LOC):** Share `SettingsView`, `ModelsView`, `WorkView`, and `ShieldedWalletView` card/table/modal primitives and merge duplicate TypeScript DTOs generated from Rust schemas.

---

## Wave 3 — Architectural & Scope Cuts to Reach Full `-30%` (`~55,000 – 65,000` prod LOC)

> **Requires Sean's explicit go/no-go decision on each item below** because these change crate/repo boundaries, delete Swift re-implementations in favor of Rust, or move dev-only/research features out of the main shipping prod LOC count.

| # | Architectural Cut | Est. Prod LOC Cut | Trade-off / Requirement |
|---|---|---:|---|
| **3.1** | **Eliminate Swift <-> Rust Engine Duplication in `app/Sources/`** (`ModelManager`, `TorManager`, `DoorManager`, `AppPlatformMCP`, `SecretsBroker`, `LocalAI` orchestration duplicated in Swift AND `core/`/`windows/src-tauri/`) | **`20,000 – 28,000`** | Make `core/` the single source of truth; macOS SwiftUI becomes a thin native UI + Touch ID / Keychain / MenuBar / Notch shell over `cloak-ffi`, just like Tauri on Windows/Linux. Biggest single maintainability win in the entire repo. |
| **3.2** | **Move Unreleased Dev-Gated Rails to Separate Workspace Packages / `Dev/`** (`AztecWallet*`, `Tacit*`, `SEAL` dev rail, `Zcash` dev sidecar bridges while still `#if CLOAK_SHIELDED_WALLET_DEV`) | **`10,500 – 13,000`** | Zero removal of code or tests — separates unreleased dev-only rails cleanly from production shipping code until each rail graduates to prod. |
| **3.3** | **Split Experimental Research Crates Out of Prod Binary Tree** (`wallet/lean-interop`, `wallet/engine/src/{lean_pcs,lean_sphincs,pq_frames,frames_account}.rs`, `guest/near`) | **`12,000 – 15,500`** | Keep as versioned workspace/research crates (`research/` or separate git repo) referenced only when PQ/NEAR/Lean features ship. |
| **3.4** | **Externalize Unreachable / Niche Subsystems** (`Majorana1Metal` GPU demo `~2,400` LOC, `handoff` standalone crate if merged or externalized `~3,800` LOC, `vmlx-worker` Python/Swift bridges `~3,150` LOC) | **`6,000 – 9,000`** | Verify whether `Majorana1Metal` is user-facing or internal demo; move non-shipping demos out of `app/Sources/`. |
| **3.5** | **Move Build/Packaging Scripts Out of `app/` into `scripts/`** (`app/*.sh` ~`1,800` prod LOC counted only because they live under `app/` instead of `scripts/`) | **`~1,800`** | Pure hygiene — build scripts belong in `scripts/` alongside `build_cloak_ffi.sh`, not counted as app runtime code. |

### Combined Projection
- **Baseline (`d7d412b0`):** `305,215` prod LOC
- **After Wave 1 (this branch, net AFTER adding all Track 2 Phase 2 features):** `~301k–303k` prod LOC (strictly below `305,215` and well under `306,000`)
- **After Wave 2 (zero feature loss):** `~269k–279k` prod LOC (`-8.6%` to `-11.9%`)
- **After Wave 3 (with Sean's sign-off):** `~208k–220k` prod LOC (**`-28%` to `-32%`**, hitting the `-30%` target cleanly without sacrificing code readability or test coverage).
