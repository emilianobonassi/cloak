# Regents Cloak — Engineering & Agent Guidebook

> **Normative Requirements vs. Observed Status:** This guidebook defines **normative engineering contracts and architectural boundaries** for coding agents working on `regents-ai/cloak`, `regents.sh/cloak`, and Regents Mobile (`ios` / `android`).
> For **release-specific, platform-specific observed capability status**, always read the machine-generated [reference/capability-manifest.v1.json](../reference/capability-manifest.v1.json) (verified by `python3 scripts/generate_capability_manifest.py --check`) and [formal/STATUS.md](../formal/STATUS.md). Never treat `documented`, `source_observed`, `implemented`, `released`, `active`, and `enforced` as interchangeable.

---

## 1. Platform & Stack Architecture (macOS-First, Cross-Platform Core)

| Layer | macOS (Primary Shipping Target) | Windows 10/11 (`x64`) | Linux (`x64` / `arm64`) |
| :--- | :--- | :--- | :--- |
| **Desktop Shell** | Native SwiftUI + AppKit (`app/Sources/RegentsCloak/`, Swift 6.2 strict concurrency) | Tauri v2 + React 19 + TypeScript (`windows/`) | Tauri v2 + React 19 + TypeScript (`windows/`) |
| **Shared Logic & Policy Authority** | `core/crates/{cloak-core,cloak-door,cloak-cli,cloak-ffi}` linked via static C-ABI (`libcloak_ffi.a`) | Direct Rust linking into `windows/src-tauri/` | Direct Rust linking into `windows/src-tauri/` |
| **FFI Contract** | **JSON C-ABI with synchronized stateful handles** (`Mutex` + `Condvar` in `core/crates/cloak-ffi/src/handles.rs`), explicit call deadlines, cancellation hooks, and off-main-thread UI dispatch rules | Direct Rust calls | Direct Rust calls |
| **Local AI Workers** | `cloak-worker-vmlx` (Apple MLX, Pack 1), `cloak-rewriter-llama` (`llama.cpp` + `libmtmd`), `cloak-worker-nano` (`nanoattention`) over `RewriterKit` framed binary IPC | `llama-server` / `llama.cpp` under Windows Job Objects | `llama-server` / `llama.cpp` under `bubblewrap` + Landlock LSM |
| **Sealed Execution VM** | Apple `Virtualization.framework` NIC-less `arm64` Linux microVM (`2048 MiB` boot / `512 MiB` idle balloon; `vsock:9050` → Tor) | Hyper-V `amd64` Sealed VM (`2048 MiB` boot / `512 MiB` idle / `256 MiB` min) | Firecracker/KVM sealed microVM (`/dev/kvm`) + `bubblewrap`/Landlock (fail-closed when sandbox unavailable) |
| **Owner Auth & Secret Store** | Touch ID / macOS Keychain (`LocalAuthentication`) | Windows Hello / Windows DPAPI | Polkit/PAM + Freedesktop Secret Service (`oo7`) + `SO_PEERCRED` |
| **Companion Bridge (`handoff/`)** | Local Go `cloak-handoff` + macOS `CloakCompanionProtocol` | `windows/src-tauri/src/phone_companion.rs` | `windows/src-tauri/src/phone_companion.rs` |

---

## 2. Hard Invariants & Precision Vocabulary (Corrected Spec)

Every coding agent working on Cloak MUST enforce these exact technical distinctions in code, UI copy, tests, and docs:

1. **FFI Bridge (`core/crates/cloak-ffi/src/handles.rs`):** Describe and treat it as a **JSON C-ABI with synchronized stateful handles** (`Mutex` + `Condvar`), never "lock-free." Respect explicit deadlines, cancellation, and never block the main UI thread on synchronous FFI handle calls.
2. **Provider Taxonomy (`reference/provider-catalog.v1.json`):** Distinguish **Door routes** (e.g., `19` route definitions = `1` local + `18` cloud routes), **cloud provider groups** (`17` cloud families in `capability-manifest.v1.json`, grouping `orbio_*` variants), **modes**, and **per-platform runnable capabilities**. Never collapse these into one ambiguous number.
3. **Property-Matched Failover (Not Coarse "Attested" Tier):** Never auto-failover between providers simply because both display an `Attested` badge. For example, `provider-catalog.v1.json` distinguishes:
   - `near`: `enclaveAfterAttestedE2ee` + local TDX/GPU quote verification + contractual ZDR
   - `orbio_incognito`: `enclaveAfterAttestedE2ee` + local verification + account-linkage & key-custody caveats
   - `phala`: `gatewayAndServingHost` (locally verified gateway hardware; downstream hosts vouched for by gateway) + contractual ZDR
   Always filter eligible routes strictly by explicit request properties first (`plaintextAccess`, `attestationScope`, `encryptionBoundary`, `accountLinkage`, `paymentVisibility`, `transport`, `retentionBasis`, `capabilities`), reject unknown/stale evidence for strict requirements, never let Privacy Shield redaction authorize routing confidential material to a free/cheaper provider, and separate pre-accept retries from post-accept / streamed / tool-effectful failures.
4. **Authoritative Policy Hashing:** Rust `PolicyDimensions::canonical_hash()` (RFC 8785 JCS in `core/crates/cloak-core/src/agent_home.rs`) is the **only** authoritative authorization hash. Swift consumes Rust-minted `AuthoritativePolicyHash` values; any local preview digest must throw on encode error (never silently hash empty `Data`) and be typed separately from authorization hashes.
5. **Exact-Effect Approvals (`ApprovalBindingV3`):** Owner authentication (Touch ID / Hello / Polkit / Mobile Biometrics) and authorizing a specific effect are distinct steps. Every consequential approval binds to `(operationKind, stage, destination, artifactOrArgsSha256, maxCostMicroUSD, currency, expiresAt, policyEpoch, postureHash, challengeNonce, approvingPrincipalId, approvingDeviceId)` and is **revalidated immediately before execution**. Claim/funding approval (`ClaimOrFund`) and final publication approval (`FinalPublish`) are separate whenever the artifact did not exist at claim time.
6. **Interface Boundary vs. OS Account Boundary:** Blocking `/v1/context/posture` or hard-blocked scopes protects Cloak's interfaces; it does **not** confine an arbitrary unrestricted OS process running under the user's own OS account. Never write *"agents can never..."* without specifying the enforced boundary.
7. **Memory Benchmarking & Resource Accounting:**
   - `scripts/bench_memory.py --static-checks` (alias `--smoke`) runs **static source/config checks only** — it does **not** measure runtime memory.
   - Live measurements (`--live-pid`, `--live-tree-pid`) fail closed on missing/unreadable processes (never substituting `0.0 MiB`).
   - `MemoryGovernor` (`core/crates/cloak-core/src/memory_governor.rs`) is the single admission authority across heavy models, growing contexts/KV caches, auxiliaries, provers, notebooks, VMs, and Work hosts under the 5-tier priority policy (`Reserved` > `ForegroundUser` > `InteractiveAgent` > `ExplicitCompute` > `BackgroundWork`), with checkpoint-aware preemption and default max 1 active background GPU-serving lease.
8. **Bounded Observation Receipts (`CloudReceiptBundle`):** Explicitly separate `requestedModel`, `providerReportedModel`, `verifiedExecutionEvidence` (+ scope), `usage` (+ provenance), `scrubbingResult` (+ limitations), and `recordingCoverage`. Never call a receipt a *"zero-secret-leak proof"* or claim `trace_capture=off` proves upstream non-retention.
9. **Local Context, Cloning & Loopback Honesty:**
   - Local RAG avoids cloud indexing fees, **not** inference tokens — retrieved excerpts still consume model context window and inference tokens.
   - APFS `clonefile(2)` / Linux reflinks (`core/crates/cloak-core/src/models.rs`) share unmodified disk blocks on the same volume with copy fallback; additional storage allocates on divergence and resident/GPU memory is not shared.
   - Loopback binding (`127.0.0.1`) does **not** prove an external local server keeps requests on the machine (`SecurityProfile.swift`).
   - Local server discovery stays **read-only by default**; require explicit adoption before lifecycle control.
   - `.gitignore` is noise filtering, **not** a confidentiality boundary.
10. **Networking, Tor, Tailscale & Private Funds Honesty:**
    - Do **not** present ordinary BitTorrent/P2P torrent traffic over Tor as an anonymity upgrade (the Tor Project explicitly advises against torrenting over Tor).
    - Tailscale uses a hosted coordination plane and possible DERP relays; payloads are E2EE, but third-party coordination metadata exists — never call ordinary Tailscale *"zero third-party cloud."*
    - Remote inference on a user's own secondary desktop is **still network egress** and must never inherit `LocalOnly` semantics.
    - Never claim a funding top-up is *"unlinkable"* merely because it uses a shielded withdrawal or ERC-5564 stealth address; show per-step public vs. private hops and remaining timing/amount/funding correlation risks.
    - Keep post-quantum claims strictly partitioned across **transport TLS**, **release signatures**, **account signatures**, and **shielded-pool privacy**. Note that `rapidsnark` is **C++ and assembly**, not pure Rust.
    - Scope all formal verification claims strictly to [formal/STATUS.md](../formal/STATUS.md) (bounded models, partial conformance, scoped Lean 4 theorems; no full-implementation or binary proof).
    - OpenSSH certificate expiry does not automatically terminate an already authenticated job; track session shutdown and cancellation (`requested` vs `acknowledged`) separately.
    - When a Linux operation's safety depends on `bubblewrap`/Landlock/KVM and that sandbox is unavailable, **block the operation** rather than showing only a warning banner.
11. **Artifact-Specific Verification Policies:** Reuse `WorkHostPrimitives` infrastructure with explicit per-ecosystem trust policies (`NativeSignedBinaryPolicy` for signed native binaries like Malibu vs. `PackageManagerBinaryPolicy` for symlinked npm packages like Antseed in `AntseedLive.swift`).
12. **Opt-In Attribution:** Default **OFF**, explicit opt-in, prohibited where policy excludes it, uses an app-cohort token (never called unconditionally "non-identifying"), and decoupled from route eligibility and ranking.

---

## 3. Five-Package Consolidation Order

1. **WP1 — Evidence, Measurement & Capability Manifest:** Fail-closed `bench_memory.py`, generated `reference/capability-manifest.v1.json`, release-specific docs (`Updates.swift` Offline Session gate, `README.md`, `docs/release.md`, `docs/tech-stack.md`).
2. **WP2 — Single Authority & Contracts:** Rust-only authoritative JCS hashes + shared `reference/fixtures/jcs-policy-vectors.v1.json`, `ApprovalBindingV3` across Rust/Swift/Go/Tauri/iOS/Android, `reference/mcp-authz-matrix.v1.json`, `scripts/codegen_contracts.py`, behavior-preserving `windows/src-tauri/src/lib.rs` split, unified `cloak capabilities --json`.
3. **WP3 — Universal Resource Authority:** Unified `MemoryGovernor` admission across all heavy/resize/auxiliary/Work/VM/prover paths + 5-tier priority + checkpoint-aware preemption + model inventory eviction ownership.
4. **WP4 — Core Workflow & Observation Receipts:** Unified Proposals Inbox, adjacent consequential disclosures, `⌘K` Command Palette, Workspace Presets (navigation only), reversible auto-wirers, bounded `CloudReceiptBundle` v2, sanitized media export pipeline.
5. **WP5 — Bounded Automation, Failover, Trust Pins & Mobile/Web Parity:** Property-matched `route_eligibility.rs`, TUF-grade `pin_updates.rs`, `privacy_watcher.rs`, honest Private Funds/zkAPI/PQ/SSH UX, `regents.sh/cloak` manifest sync, iOS/Android `ApprovalBindingV3` + scoped grants + delivery/ack state + restore rehearsal, and evaluation harnesses for unresolved decisions (`scripts/evals/`).

---

## 4. Route Tour & Product Story Honesty Contract

Every product story surfaced in **Tour → Explore by route** (`app/Sources/CloakControl/TourRouteExamples.swift` + `app/Sources/RegentsCloak/TourView.swift`), `README.md`, `INTEGRATIONS.md`, or companion docs MUST obey this four-state honesty contract:

1. **Single Source of Truth in `CloakControl`:** `TourRouteExample.liveExamples` defines all **19 live macOS routes** across the **6 spheres** (`Apps`, `Local`, `Cloud`, `Private` / `Wallets`, `Work`, `Regents`) as pure `Sendable` value types verified by `app/Tests/CloakTests/TourViewStoriesTests.swift`. Each card MUST include a plain human title (`<= 60` chars), a calm 2-sentence human+agent story, 3 concrete demo steps, a 1-line 4-state honesty note, and one verb-first `"Open …"` jump wired to the real `AppDelegate.openTourRoute(_:)` destination.
2. **Top #1–#3 Story Focus:** Lead every sphere with real human+agent workflows rather than protocol jargon:
   - **Apps & Local:** Offline Agent Home handoffs (`0600` Ed25519 receipts), `$0` hardware-ranked MLX/`llama.cpp` models, verified OpenFace/Pirate Face swarms, and biometric Secrets & SSH approvals.
   - **Cloud, Private & Wallets:** Fail-closed Privacy Shield + **What Cloak sent** receipts, multi-rail cloud routing under spend caps, Tor-routed Privacy Pools v2 shielding, and live ERC-20 allowance revocation.
   - **Work & Regents:** Isolated-chat Taskmarket earning, lossless read-only Yukon benchmark inspection, read-only POIDH v3 verification, Arkhai local GPU quote planning, private Bio/Molecule/marimo science with IP X-Ray, Pearl v2/Antseed/IMD/Malibu/Darkbloom (`macOS 27+`), and signed-out Regents Today posture.
3. **Strict 4-State Separation (Never Conflate):**
   - **Live in `0.11.0-1188` Mac Beta:** Shipped, user-reachable macOS routes wired in `TourRouteExample.liveExamples`.
   - **Windows & Linux Parity (`0.11.0-beta.1` / `origin/main`):** Explicitly call out cross-platform routes (Taskmarket, Yukon, Secrets & SSH, Privacy Shield, Wallets, Model Swarm minus Windows P2P, Antseed read-only Network, Arkhai local quote planner, Regents core) separately from macOS-first GUIs (Agent Home UI, Bio/Molecule/Notebooks, POIDH UI, IMD UI, Malibu, Pearl v2 UI, Darkbloom `macOS 27+`).
   - **Dev-Gated Previews (`-D CLOAK_DEV_PRIVATE_FUNDS` / `DEBUG`):** `SEAL (Sepolia)`, `Zama`, `Aztec`, and `Tacit & STARFISH` MUST NEVER appear in `TourRouteExample.liveExamples`, default production Tour UI, or signed Beta user onboarding.
   - **Unavailable / Read-Only Boundaries:** Keep read-only, dry-run, or upstream-gated paths (e.g., Yukon non-execution/no CLI spawn, POIDH no autonomous proof submission, IMD read-only telemetry, Arkhai no autonomous booking, Bio literature-only & Molecule non-ZK labeling, Darkbloom macOS 27+ floor) explicitly visible in each card's honesty note.
