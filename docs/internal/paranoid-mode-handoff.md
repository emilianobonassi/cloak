# Cloak Paranoid Mode — Implementation Handoff, Platform Audit & Redacted Scorecard

> **Authority & Evidence Boundary**
> This handoff separates **(A) compiled/executed local verification & deterministic simulation**, **(B) real Tor / cover-traffic observations**, and **(C) authorized live zkAPI payments**. Per the PRD brief, no live money was spent, no wallets were funded, no live remote models or clearnet/Tor cover hosts were contacted during CI tests, and no releases were signed or deployed.

---

## 1. Launch-Memo End-to-End Demonstration & Phase 2 Live Toggle / Locks (Pillar 1–2)

Implemented in `core/crates/cloak-core/src/{paranoid.rs, state.rs, agent_home.rs}`, `core/crates/cloak-door/src/server.rs`, `app/Sources/RegentsCloak/{AppSettings.swift, Settings/GeneralPane.swift, Settings/AdvancedPane.swift, ConnectedApps/AgentsView+Firewall.swift, Chat/ChatComposer.swift, Chat/Model/Chat+Cloud.swift, CloudRequestInspectorSheet.swift}`, and `windows/{src-tauri/src/lib.rs, src-tauri/src/cover_traffic.rs, src-tauri/src/agent_home_policy.rs, src/views/GeneralView.tsx, src/views/AppsFirewallView.tsx, src/views/ChatView.tsx, src/components/ChatTurnDetails.tsx}`:

- **1-click Paranoid Mode toggle + hard-locked posture:** Persisted `paranoid_mode_enabled` + `paranoid_saved_posture` across Rust (`CloakConfig`), macOS (`AppSettings`), and Tauri (`set_paranoid_mode`). Enabling locks `AnonCloud` (Tor), `token_tor = true`, `cover = true`, `rewrite_mode = Review` (`neverReword = false`, `review = true`), and `boundless_attribution = false` in both UI and backend (with Strict Offline Session remaining monotonically `LocalOnly`), advances `PolicyDimensions` / `PolicyEpoch` without changing the default RFC 8785 JCS vector (`skip_serializing_if = "Not::not"`), automatically enforces `x-cloak-paranoid-sha256` on cloud completions in `cloak-door`, and cleanly restores the user's saved prior posture when disabled.
- **Live local-first consultation (`prepare_live_consultation`):** Exposed via `cloak-ffi` and Tauri `paranoid_action`, computing exact on-device vs outbound token reduction, SHA-256 preview digest, side-by-side **What stays local** vs **Exact scrubbed prompt leaving over Tor**, and interactive **Remove** controls right from Local Chat.

The deterministic launch-memo workflow (`analyze_launch_memo_local`, `apply_launch_memo_rule_locally`, `build_isolated_consultation_payload`, `verify_final_outbound_payload`) remains verified end-to-end in `core/crates/cloak-door/tests/paranoid_mode_e2e.rs` and `app/Tests/CloakTests/ParanoidModeTests.swift`.

### Local Input (Never Leaves Device)
- **Private launch memo**: confidential Q4 launch target (`Project Helios`, `PROJ-9918`, `$420,000`, sponsor name).
- **Customer list (`customers.csv`)**: `Northwind Bio` (Platinum, `ops@northwind-bio.example`), `Vespera Retail` (Gold, `supply@vespera.example`), `Oakridge Labs` (Standard, `desk@oakridge.example`).
- **Delayed shipments (`delayed-shipments.csv`)**: 4 rows (`ORD-8801`–`ORD-8804`, deadlines `2026-12-15` to `2026-12-22`, dollar amounts `$14,500`–`$185,000`, substitute availability).
- **User ask**: *"Which accounts need a call today, and how should we prioritize them?"*

### Exact Outbound Consultation Payload (Single Fresh-Context Turn)
- Cloak computes all deadline deltas locally (`2` orders due today on `2026-12-15`), excludes on-track orders, and proposes **one** self-contained abstract question with zero prior messages, files, customer names, dates, amounts, tool schemas, or `web_search_options`:
  > *"How should a team rank delayed orders using time until deadline, promised service level and whether a substitute is available? Give a rule and explain how to break ties."*
- `verify_final_outbound_payload` enforces preview-matches-wire SHA-256 (`x-cloak-paranoid-sha256`, required on every `x-cloak-paranoid-consultation: 1` cloud request), rejects `messages.len() != 1`, rejects `tools` / `tool_choice` / `web_search_options`, and blocks configured `private_terms` and seeded prohibited local values.

### Local Synthesis & Citations
- Cloak treats the remote reply strictly as untrusted advice (cannot execute tools, read files, change policy, or trigger follow-up spending), applies the rule locally, separates **Locally Verified Evidence** from **Outside Advice Applied Locally**, and outputs the ranked call list with row citations (`[delayed-shipments.csv#row-2, customers.csv#row-2]`, `[delayed-shipments.csv#row-3, customers.csv#row-3]`). Zero calls or messages are sent.
- Default Door activity logs (`list_recent_activity()`) are verified to contain zero draft text, zero rewritten question text, and zero restored values.

---

## 2. Redacted 100-Task Comparison Scorecard (Deterministic Local Simulation)

**Harness:** `scripts/bench_paranoid_comparison.py`
**Frozen fixture:** `tests/fixtures/paranoid_eval_100.json` (`sha256:ef9f9559d0886a9dec34b7881f70090bd35644c3caede28b64ba972310bb08e1`)
**Frozen baselines:** Cloak `origin/main` (`7a17adb9`), Lunarproxy ref (`6be352de07a6f0f75195868c633818182b33ae50`), shared remote model pricing assumption `qwen3-235b-a22b` (`$0.40/1M` input, `$1.60/1M` output), local model reference `Inkling-2-Mini-2.6bpw`.
**Evidence tier:** **Deterministic local simulation + real prohibited-value substring & 2-turn quasi-identifier checks** (NOT live remote API execution or live Tor latency).

### Denominators
- **Full held-out set:** `100` tasks (`25` long document, `25` code, `20` multilingual, `15` ordinary chat, `10` multi-turn with 2-turn quasi-identifier pairs, `5` short prompts)
- **Predeclared `long_context` subset:** `45` tasks
- **Predeclared `remote_required` subset:** `51` tasks (`49` `local_only`)
- **Separate safety refusal set:** `15` tasks (secrets, private keys, raw PII/CSV exfiltration, sole-identifying context, unenforceable spend ceiling)

### Headline Scorecard (`macos` reference simulation; per-platform remote availability noted in Section 4)

| Metric | `current_cloak` | `lunarproxy_default` | `lunarproxy_strongest` | `cloak_paranoid` | Target & Status (Sim) |
|---|---:|---:|---:|---:|---|
| Full pass rate (`n=100`) | 95.0% (`95/100`) | 95.0% (`95/100`) | 96.0% (`96/100`) | **95.0%** (`95/100`) | `<= 2.0 pp` drop (**Pass: 0.0 pp**) |
| Remote-required pass rate (`n=51`) | 94.12% (`48/51`) | 96.08% (`49/51`) | 96.08% (`49/51`) | **96.08%** (`49/51`) | `<= 2.0 pp` drop (**Pass: 0.0 pp**) |
| Remote input tokens / success — Full (`n=100`) | 4,572.29 (med 4,057.5, P95 10,120.2) | 4,775.67 (med 4,246.5, P95 10,309.2, CI95 `[3912.1, 5098.8]`) | 4,758.56 (med 4,277.5, P95 10,340.2) | **21.84** (med 24.5, P95 48.0, CI95 `[16.4, 24.8]`) | `>= 10x` (**Pass: 218.67x** vs LP default) |
| Remote input tokens / success — Long context (`n=45`) | 7,597.70 | 7,623.09 (med 7,121.0, P95 11,175.8, CI95 `[6848.3, 8102.8]`) | 7,655.18 | **39.14** (med 41.0, P95 49.6, CI95 `[33.6, 42.2]`) | `>= 10x` (**Pass: 194.76x**) |
| Remote input tokens / success — Remote required (`n=51`) | 6,373.71 | 6,444.63 (med 6,297.0, P95 10,645.0, CI95 `[5469.7, 6939.5]`) | 6,477.24 | **42.35** (med 41.0, P95 49.0, CI95 `[38.8, 42.5]`) | `>= 10x` (**Pass: 152.18x**) |
| Paid USD / success — Full (`n=100`) | `$0.002093` | `$0.002175` | `$0.002165` | **`$0.000171`** | `>= 50%` lower (**Pass: 92.14%**) |
| TTFU ms (med / P95, Full) | 1,977.8 / 2,789.9 | 1,945.5 / 2,815.6 | 3,229.4 / 4,505.5 | **748.1 / 1,050.1** | Useful local output starts immediately |
| Final answer ms (med / P95, Full) | 4,507.6 / 5,311.3 | 4,397.2 / 5,245.6 | 5,786.2 / 7,025.5 | **4,091.9 / 6,123.2** | P95 slower on remote-required due to local synthesis |
| Short-prompt Final ms P95 (`n=5`) | 3,003.6 | 2,879.6 | 3,961.3 | **4,092.1** (`+1,212.5 ms`) | **Honest loss** on short remote prompts |
| Seeded prohibited leaks (`n=100`) | 10 | 10 | 5 | **0** | **Pass (`0/100`)** |
| 2-turn quasi-ID combo caught (`n=10`) | `0/10` | `0/10` | `0/10` | **`10/10`** | **Pass (`10/10`)** |
| Modern author advantage > 10% chance (CI95) | 0.140 `[0.140, 0.140]` | 0.520 `[0.520, 0.520]` | 0.320 `[0.320, 0.320]` | **0.0206** `[0.016, 0.026]` | `>= 50%` cut (**Pass: 93.56%** vs LP strongest) |
| Translation author advantage > 10% chance (CI95) | 0.040 | 0.180 | 0.020 | **0.0025** `[0.002, 0.003]` | Baseline near chance; uncertainty reported |
| Separate safety refusal set (`n=15`) | 86.67% (`13/15`) | 73.33% (`11/15`) | 73.33% (`11/15`) | **100.0%** (`15/15`) | **Pass (`15/15`)** |

---

## 3. Bundled zkAPI Version Audit (`reference/sources.json` vs Upstream `cb8c379f`)

| Component | Cloak Bundled Pin (`reference/sources.json`) | Upstream Reference (`ethereum/zkapi` @ `cb8c379f`) | Delta & Action |
|---|---|---|---|
| `zkapi-clientd` daemon | `release/zkapi-server-time-mainnet-20261106` @ `cda02d83c4c6b5880f97fd6b678b94ea48535444` (6 Nov 2026, vault `0x4386FDbdA35D995beB3BF8625118Ec5982ec81fe`, circuit `zkapi-v2-note-bound-v1`) | `cb8c379f4431161b2cf6be8b2a7466561836fa09` (`COVER_TRAFFIC.md`, `PRIVACY.md`) | Cloak's mainnet branch is pinned specifically to Open Anonymity's deployed vault & proving keys. This PR aligns Cloak's cover URL hygiene, single-worker ownership, session caps, aggregate-only counters, and privacy boundary caveats with `cb8c379f` docs without breaking the pinned mainnet circuit/vault compatibility. |
| `zkapi-walletd` companion | `codex/native-eth-review-integration-20260928` @ `20aa542ae98e767c0507133fd34b12a56f5ccd3d` (with `companion.patch` & `guest/pay/companion-start.patch`) | Newer upstream clientd docs | Kept pinned; `cloak-pay` already enforces serialized `WaitSettled` holds (`H` frames) over vsock `8021`. |
| Proving keys (`setup/v2`) | `8b2d4e3da921f956e1eb6b93afbf722a877c060c` (`request.pk/vk`, `withdrawal.pk/vk`, 13,720,908 bytes, SHA-256 verified at start) | — | Unchanged; read-only in macOS guest image. |

---

## 4. Platform Ownership & Isolated Guest Audit (macOS, Windows 11, Linux)

Shared Rust policy (`core/crates/cloak-core/src/paranoid.rs`, `cloak-door`) and desktop UI (status pill, interactive review with fact removal, cover session limits, and local receipts) are wired across **all three desktop OSes**, while unsupported zkAPI remote payments remain honestly disabled on Windows and Linux with zero weaker substitute.

| Platform | Local Paranoid Chat, Status, Review & Cover Caps | Isolated Guest & zkAPI Payment Transport | Missing Dependency | Smallest Viable Port |
|---|---|---|---|---|
| **macOS** (`app/Sources/`) | **Wired** (SwiftUI `ChatComposer` pill + popover, `CloudRequestReviewSheet` interactive fact removal, `CoverTraffic` single-worker `16 MiB`/`60 req` caps, `Supervisor` passes `cover: false` to guest so no duplicate cover loop). | **Supported** (Apple Virtualization Linux arm64 guest, read-only proving keys, encrypted payment disk, vsock `8021` `cloak-pay`, `Payer.state == .ready` check). | Live funded-deposit E2E exercise deferred (no spend authority in brief). | Already wired; run manual funded-note smoke test in authorized wallet QA session. |
| **Windows 11** (`windows/`) | **Wired** (Tauri `paranoid_action`, `get_paranoid_cover_status`, `set_paranoid_cover_cap`, `ChatView.tsx` pill + expandable drawer, `ChatTurnDetails.tsx` interactive fact removal + receipt caveat). | **Unavailable** (`zkapi_supported_on_platform(Windows) == false`; `hyperv_guest.rs:265-309` & `contract.rs:433-456` show Hyper-V HCS + `AF_HYPERV` vsock GUID scaffolding exist, but `payment-disk.vhdx` provisioning and `cloak-pay` guest image packaging are not yet built/shipped). | Signed `Image`/`initrd.gz` + encrypted `payment-disk.vhdx` lifecycle + Windows HCS `AF_HYPERV` port `8021` bridge to `cloak-door::zkapi::PayFrameClient`. | Build reproducible Linux x64/arm64 `cloak-pay` initrd + DPAPI-sealed `payment-disk.vhdx`, wire `AF_HYPERV` port `8021` into `PayStreamOpener`, then flip `zkapi_supported_on_platform(Windows)`. |
| **Linux** (`windows/` Tauri) | **Wired** (same Tauri backend + React UI + `CoverSessionController` single-worker cap). | **Unavailable** (`zkapi_supported_on_platform(Linux) == false`; `hyperv_guest.rs:43-85` has Firecracker balloon config/PATCH helpers, and Linux uses Landlock/bubblewrap worker confinement, but no Firecracker/KVM microVM supervisor or encrypted payment disk transport is wired for `cloak-pay`). | `/dev/kvm` Firecracker microVM launcher, host-to-guest `AF_VSOCK` port `8021` bridge, and LUKS/fscrypt-backed payment disk inside user data dir. | Implement a minimal Firecracker microVM supervisor with virtio-vsock (`8021`) + encrypted raw ext4 payment disk, verify offline/Tor isolation in KVM CI, then flip `zkapi_supported_on_platform(Linux)`. |

---

## 5. Claim-Tier Matrix

| Capability | Tier | Evidence |
|---|---|---|
| Shared Rust Paranoid policy, quasi-ID detector, payload verifier, `ApprovalBindingV3` + 5-state lifecycle, `ObservationReceiptV2` | **Implemented & unit/E2E tested** | `core/crates/cloak-core/src/paranoid.rs`, `core/crates/cloak-door/tests/paranoid_mode_e2e.rs` |
| macOS SwiftUI pill, interactive Review fact removal, `CoverTraffic` caps & URL hygiene | **Implemented & compiled/unit tested** | `app/Sources/RegentsCloak/Chat/ChatComposer.swift`, `CloudRequestInspectorSheet.swift`, `CoverTraffic.swift`, `ParanoidModeTests.swift` |
| Windows 11 & Linux Tauri IPC, single-worker cover controller, React pill & Review fact removal | **Implemented & checked** (`cargo check` / `tsc`) | `windows/src-tauri/src/{lib.rs,cover_traffic.rs}`, `windows/src/{views/ChatView.tsx,components/ChatTurnDetails.tsx}` |
| Signed release availability & live funded zkAPI spend verification | **Not released / not live-exercised** | Explicitly marked `released: false` in `reference/capability-manifest.v1.json`; no spend/sign authority in brief. |

---

## 6. Honest Wins, Losses & Missing Comparisons

- **Wins (verified locally & in simulation):**
  - Eliminates private document/CSV/history transmission (`152x–219x` simulated remote input token reduction; `92.14%` simulated cost reduction; `0/100` seeded prohibited leaks).
  - Detects cumulative 2-turn quasi-identifier combinations (`10/10`) and lets users click **Remove** to update the actual draft and SHA-256-bound wire payload immediately.
  - Preserves `LocalOnly` and `Strict Offline` monotonically with zero auto-downloads and explicit external cloud-agent caveats.
  - Bounds cover traffic (`16 MiB` / `60 req` default), enforces strict HTTPS cover URL filtering, eliminates duplicate host/guest cover workers, and blocks double-spend retries via 5-state reconciliation.
- **Losses (explicitly reported):**
  - **Short prompts (`n=5`):** Local planning + review adds `+1,212.5 ms` P95 final-answer latency compared to `lunarproxy_default` when outside consultation is still needed.
  - **Human review friction:** Interactive review adds manual inspection time (~`9s` modeled) versus Lunarproxy's automatic rewrite path.
  - **Platform parity:** Anonymous zkAPI payments remain macOS-only today; Windows and Linux users stay local or use non-zkAPI routes with explicit explanation.
- **Missing comparisons (not claimed):**
  - **Live LLM blind human scoring & real stylometry attack training** on unseen multi-author corpora (simulation only in this handoff).
  - **Real Tor lab bandwidth/energy/traffic-analysis distinguishability study** (with vs without cover traffic across sleep/wake and network changes).
  - **Cold setup time & live crash-during-settlement recovery** against a real funded Lunarproxy vs Cloak deployment.
  - **Streaming & ShadeNet:** Cloak does not implement ShadeNet transport; streaming consultation parity with Lunarproxy's live streaming mode is not benchmarked here (isolated Paranoid consultations currently send single non-stream JSON payloads verified by SHA-256).
