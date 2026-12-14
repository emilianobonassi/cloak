# Focus Workflow 3 — 3-OS Supervised Taskmarket Qualification Checklist (Tier B-6)

- **Contract:** [Common Desktop Release Contract & Workflow Superiority Gate](file:///Users/sean/.gemini/config/rules/macos-first-shipping-rule.md) · [Next-Milestone Contract](file:///Users/sean/Documents/regent/artifacts/chief-orchestrator-2026-12-13/CLOAK-NEXT-MILESTONE-CONTRACT.md)
- **Target Workflow:** **Personal Agent Home + Daydreams Taskmarket** — Prepare → Review → OS Biometric Approve → Execute → Reconcile & Recover
- **Testnet Target:** Base Sepolia (`84532`, `https://testnet-api-market.daydreams.systems/api`) or Tempo Moderato (`42431`, gas-sponsored `OUSD` MPP). **Zero mainnet funds spent during qualification.**

---

## 1. Superiority Statement & Honest Trust Boundary

> *"For a human supervising an AI agent performing paid external work, Cloak improves **privacy & control** (Two-Way Disclosure Airlock, Clean-Room Abstraction, Private Local Holdouts, fail-closed OS biometric approval via Touch ID / Windows Hello / Linux Polkit bound to `PolicyEpoch` & canonical `proposalHash`), **cost & reliability** (`X-Cloak-Task-Id` Margin Guard, `$0`-local-first `cloak-auto-economy`, crash-safe 4-track recovery journal & `GET /api/intents` idempotency reconciliation), and **agent usefulness** (19 MCP tools + 18 CLI commands sharing the exact same Rust policy and approval state as the desktop UI) compared with the official Taskmarket web (`taskmarket.dev`) and `@lucid-agents/taskmarket` CLI."*

**Honest Trust Boundary (disclosed in UI & docs):**
- Cloak governs every inference turn routed through `127.0.0.1:8742`, every Taskmarket MCP/CLI call, and every wallet signature (`wallet.seal` never leaves the host process).
- An external coding agent's own host shell commands, filesystem reads outside staged deliverables, and direct non-proxy network calls remain outside Cloak's inference proxy unless explicitly sandboxed.

---

## 2. Observed 3-OS Qualification Matrix (`Workflow × OS × Build × Observed Result`)

*Populate every cell from clean installed release candidates before Focus Workflow 3 enters the supported release promise.*

| Stage | Verification Criteria | macOS 15+ (`arm64` DMG) | Windows 11 (`x86_64` NSIS/MSI) | Linux Ubuntu 24.04 / Fedora 41+ (`.deb`/`.rpm`) |
| --- | --- | --- | --- | --- |
| **0. Clean Install & Vault** | Fresh install; Taskmarket wallet created & sealed in OS keystore (Keychain / DPAPI / Freedesktop Secret Service `oo7`); private key never logged or exposed in UI/IPC. | `PENDING RC` | `PENDING RC` | `PENDING RC` |
| **1. Posture Gate (`Local only` vs `All modes`)** | In `Local only` or Offline Session, `browse_tasks`, `legal_accept`, and `execute_op` fail closed with `security_profile_blocked`. Switching to `All modes` updates `PolicyEpoch` monotonically (`+1`). | `PENDING RC` | `PENDING RC` | `PENDING RC` |
| **2. Legal ToS (OS Biometric)** | Open in-app Combined Legal Terms → verify SHA-256 badges → click **Sign & Accept Terms** → prompts native OS auth (Touch ID / Windows Hello / Polkit); cancelling leaves legal unaccepted (`0` signature sent). | `PENDING RC` | `PENDING RC` | `PENDING RC` |
| **3. Agent Prepare + Disclosure Airlock** | Connected agent (`Claude Code` / `Codex` / `cloak taskmarket`) discovers testnet task, stages deliverable with `cloak_tm_stage_and_check` (strips EXIF/PDF/OOXML metadata, blocks secrets/PII, flags private Library overlap), calls `cloak_tm_propose_action`. Verify zero wallet key access and desktop/inbox notification appears. | `PENDING RC` | `PENDING RC` | `PENDING RC` |
| **4. Human Review (`PolicyEpoch` + `proposalHash`)** | Open **Approve Action** modal (from Work → Taskmarket or Agent Home): verify exact recipient, max USD cap, file SHA-256, `PolicyEpoch`, and `sha256:` `proposalHash` are visible. Confirm **zero** Hold-to-Confirm or typed `"CONFIRM"` bypass exists. | `PENDING RC` | `PENDING RC` | `PENDING RC` |
| **5a. Fail-Closed Denial / Unavailability** | Cancel Touch ID / Windows Hello / Polkit prompt (and separately test on a system/session without Polkit agent or Windows Hello PIN): verify action fails closed, op stays `Prepared`, `SpendLedger` stays untouched (`0` reservation leaked). | `PENDING RC` | `PENDING RC` | `PENDING RC` |
| **5b. Mid-Prompt `PolicyEpoch` Drift (TOCTOU)** | Open OS auth dialog, toggle Security Profile / Pause Apps / Tor in another window (or via CLI) before completing prompt: verify host rejects execution with `policy_epoch_drift` and does **not** sign or dispatch. | `PENDING RC` | `PENDING RC` | `PENDING RC` |
| **5c. Approve Only → Restart → Verify & Send Now** | Click **Approve Only** (triggers OS auth #1). Restart Cloak (wipes in-memory single-use attestation). Click **Verify & Send Now**: verify Cloak prompts fresh OS auth #2 bound to live `PolicyEpoch` + `proposalHash` before signing. | `PENDING RC` | `PENDING RC` | `PENDING RC` |
| **6. One-Click Approve & Send (No Double Prompt)** | On a fresh `Prepared` op, click **Approve & Send**: verify **exactly one** OS auth prompt fires (single-use attestation consumed by `execute_op`), op signs x402/MPP, uploads to R2 with auth headers stripped, and transitions to `Completed` with verified `Payment`, `Task Action`, and `Indexing` tracks. | `PENDING RC` | `PENDING RC` | `PENDING RC` |
| **7. Cancellation Parity** | Cancel a `Prepared`, `Approved`, or pre-dispatch `Failed` op via Review modal (**Cancel Action**) or Recovery banner (**Cancel**): verify op transitions to `Cancelled`, pending credential is wiped, and in-memory OS attestation is invalidated. Verify in-flight `Dispatched`/`Reconciling` ops refuse cancellation and require reconciliation. | `PENDING RC` | `PENDING RC` | `PENDING RC` |
| **8. Offline / 409 / 503 / 202 Crash Recovery** | Disconnect network or inject `409 intent_in_flight` / `503 facilitator_unavailable` / `202 recording_pending` mid-dispatch, then quit & relaunch Cloak: verify Recovery banner persists across restart, `SpendLedger` hold is **retained** (no double-spend), all 4 tracks (`Payment`, `Task Action`, `Indexing`, `Refund`) + `financialCertainty` render in both banner and Review modal, and clicking **Resume / Reconcile** queries `GET /api/intents` with the frozen UUID idempotency key until settled or refunded. | `PENDING RC` | `PENDING RC` | `PENDING RC` |
| **9. Withdrawal Pin, Withdraw & Deposit Private** | Pin withdrawal address (prompts OS auth), register on-chain + save one-time recovery code (60s auto-clear copy), verify pin vs server, prepare & execute withdrawal (prompts OS auth), and test Step 1 **Deposit into Private Funds** over Tor (prompts OS auth bound to `PolicyEpoch`, blocks if Tor is off or `Local only`). | `PENDING RC` | `PENDING RC` | `PENDING RC` |

---

## 3. Measurable Superiority Gate Protocol (vs. Official `taskmarket.dev` Web & `@lucid-agents/taskmarket` CLI)

Measure on the **exact same Base Sepolia / Tempo Moderato test task, same model, and same agent harness** across all 3 OSes (must win meaningfully on `>= 2` of 5 dimensions with zero critical regression):

| Dimension | Official Taskmarket Web / CLI Baseline | Regents Cloak Measurement Target | Measured Result (macOS / Win / Linux) |
| --- | --- | --- | --- |
| **1. Privacy & Control** | Raw wallet private key in `~/.taskmarket` or env var readable by local agent; zero pre-upload secret/PII/metadata scrubbing; no OS biometric confirmation per action; no clean-room aliasing or private holdouts. | `0` key exposure to agent (`wallet.seal` host-only); `100%` fail-closed OS biometric approval bound to `PolicyEpoch` + `proposalHash`; automatic secret/PII/EXIF/PDF/OOXML scrub + local Library overlap gate. | `PENDING RC` |
| **2. Cost & Reliability** | Cloud API inference runs uncapped (can exceed task reward); interrupted 402/409/503 writes require manual CLI inspection and risk duplicate spends. | `cloak-auto-economy` routes routine turns at `$0` local + `X-Cloak-Task-Id` Margin Guard hard-stops cloud spend (`HTTP 402`) before profit turns negative; 4-track crash-safe journal reconciles via frozen idempotency key with `0` duplicate spends. | `PENDING RC` |
| **3. Agent Usefulness** | Manual CLI flag orchestration per task; no shared cross-harness memory or isolated workspace scaffolding. | 19 scoped MCP tools (`cloak_tm_*`) + 18 JSON CLI commands + 1-click harness wiring across 12 coding tools + shared cross-harness Anti-Basin dead-end bus. | `PENDING RC` |
| **4. Ease of Use** | Separate wallet setup, CLI install, manual file verification, and browser switching. | Single GUI Tour (wallet + network + in-app Legal ToS), 1-click Isolated Chat/Harness launch, in-modal 4-track recovery & Mobile Companion Face ID approvals. | `PENDING RC` |
| **5. Speed & Efficiency** | Direct HTTPS (no Tor overhead; no OS auth dialog latency). | **Disclosed tradeoff:** Optional Tor adds exit hop latency (~150–600ms/call, toggleable to Direct HTTPS in Settings) and OS biometric adds ~1–2s human confirmation per consequential action; `recommend_models_batch` avoids N sequential opens on browse. | `PENDING RC` |

---

## 4. Linux-Specific Packaging Gate (Ubuntu 24.04 LTS & Fedora 41+)

Before marking Linux `PASS`, verify on clean `.deb` and `.rpm` installs:
1. `/usr/share/polkit-1/actions/sh.regents.cloak.policy` is installed and `pkcheck --action-id sh.regents.cloak.authorize-tx --process $$ --allow-user-interaction` prompts the native desktop Polkit agent (GNOME Shell / KDE Plasma Polkit agent).
2. Standalone AppImage without installed `/usr/share/polkit-1/actions/sh.regents.cloak.policy` fails closed with the actionable Polkit install message (never silently downgrading to Hold-to-Confirm).
3. `wallet.seal` persists across logout/login via Freedesktop Secret Service (`oo7`), and honest backing telemetry matches actual keystore state.
