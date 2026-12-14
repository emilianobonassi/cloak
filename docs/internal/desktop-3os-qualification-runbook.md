# Regents Cloak — 3-OS Clean-Installer Qualification Runbook

- **Contract:** Common Desktop Release Contract & Workflow Superiority Gate
- **Gate Validator:** `scripts/qualify_desktop_release.py` (`scripts/test_qualify_desktop_release.py`)
- **Scope:** Exactly 3 narrowed Focus Workflows qualified on **clean installed binaries** across **macOS Apple Silicon**, **Windows 11 x64**, and **Linux (Ubuntu 24.04 DEB + Fedora 41 RPM + x64 AppImage)** before any public release cut.

> No workflow enters the common desktop support promise until all 6 clean-installer builds come from the **same release commit SHA**, pass clean install/uninstall, pass all 7 outcome stages (`install`, `dependency_runtime_download`, `authentication`, `task_completion`, `cancellation`, `persistence`, `recovery`) across all 3 OSes, and demonstrate **>= 2 measured wins across the 5 superiority dimensions with 0 task-critical regressions** against actual official clients.

---

## 0. Generate & Validate an RC Qualification Manifest

```bash
# 1. Generate a fail-closed UNVERIFIED starter manifest for the release candidate
python3 scripts/qualify_desktop_release.py \
  --init-template artifacts/rc-qualification.json \
  --version 0.11.0-rc.1 \
  --git-sha "$(git rev-parse --short HEAD)"

# 2. Validate observed results (exits 0 ONLY when all 3 OSes & superiority gates pass)
python3 scripts/qualify_desktop_release.py artifacts/rc-qualification.json
python3 scripts/qualify_desktop_release.py artifacts/rc-qualification.json --markdown
python3 scripts/qualify_desktop_release.py artifacts/rc-qualification.json --json
```

### Clean-Machine Build Inventory (All 6 Required, Same `gitSha`)
| Build ID | Target OS | Format | Native Auth | Required Evidence |
|---|---|---|---|---|
| `macos_arm64_dmg` | macOS 15+ (`arm64`) | `.dmg` | Touch ID | Signed/notarized install, Launchpad launch, Seatbelt worker, clean uninstall |
| `windows_x64_nsis` | Windows 11 (`x86_64`) | NSIS `.exe` | Windows Hello | Clean install, WebView2 launch, DPAPI/Hello, AppContainer worker, clean uninstall |
| `windows_x64_msi` | Windows 11 (`x86_64`) | `.msi` | Windows Hello | Silent/interactive `msiexec` install, launch, sidecar discovery, clean uninstall |
| `linux_ubuntu_2404_deb` | Ubuntu 24.04 LTS (`x86_64`) | `.deb` | Polkit | `apt install`, `verify-installed-linux.sh`, Secret Service + AppArmor + Landlock, `apt purge` |
| `linux_fedora_41_rpm` | Fedora 41+ (`x86_64`) | `.rpm` | Polkit | `dnf install`, `verify-installed-rpm.sh`, `rpm -V`, Polkit + `cloak doctor`, `dnf remove` |
| `linux_x64_appimage` | Linux (`x86_64`) | `.AppImage` | Polkit | `chmod +x`, pinned sidecar SHA parity vs `.deb`, `--background` + `cloak doctor`, file removal |

Record the actual SHA-256 of every tested installer binary:
```bash
# macOS / Linux
shasum -a 256 <installer-file>
# Windows (PowerShell)
Get-FileHash -Algorithm SHA256 <installer-file>
```

---

## 1. Focus Workflow 1 — Private AI for Coding (`wf1_private_ai_coding`)

**Required Official Baselines:** `venice` (official Venice client with documented local storage/TEE/E2EE) and `near` (official NEAR AI Cloud client with complete-response verification).

**Mandatory Truthfulness Checks:**
- `nearFullResponseVerifyDisclosed = true`: UI and docs explicitly disclose full-response wait prior to signature verification; never claim "verified streaming".
- `externalAgentBoundaryDisclosed = true`: Clearly states Cloak controls inference traffic through `127.0.0.1:8742` and `/v1/context/mcp`, while an external agent's own host shell/filesystem/non-proxy network remains outside the inference proxy (no unqualified "zero-leak" claims).
- `chutesE2eeHonest = true`: Chutes remains honestly labeled Standard HTTPS only (E2EE fails closed `501` until implemented).

### Clean-Machine Steps (Run on macOS, Windows 11, Ubuntu DEB, Fedora RPM)
1. **Install (`install`):** Install the exact signed RC artifact on a clean user profile; confirm `cloak status --json` and `cloak doctor --json` pass.
2. **Runtime & Routing (`dependency_runtime_download`):** Verify local gateway `http://127.0.0.1:8742/v1` opens and validates all 6 3-OS routes (`local`, `near`, `phala`, `venice`, `surplus`, `opengradient`).
3. **Owner Auth & Custody (`authentication`):** Save provider credentials / approve value-moving action and verify OS native custody + owner prompt (Touch ID / Windows Hello / Linux Polkit).
4. **Task Completion (`task_completion`):** Wire a coding agent (e.g., `Claude Code` or `Codex`) via 1-click setup, trigger a Secret Tripwire test (`sk-proj-...`) to confirm local block before egress, then complete a real coding prompt across `local`, `near`, `phala`, `venice`, `surplus` (streaming SSE), and `opengradient`; verify tamper-evident receipt.
5. **Cancellation (`cancellation`):** Abort an active streaming cloud completion mid-flight and confirm clean stop with no stuck turn or leaked spend reservation.
6. **Persistence (`persistence`):** Quit and relaunch Cloak; verify wired agent policy, SpendLedger totals, and receipts persist accurately.
7. **Recovery (`recovery`):** Force-kill (`kill -9` / Task Manager End Task) while idle or mid-request; relaunch and verify stale socket/lock cleanup, zero orphaned helpers, and intact ledger.

---

## 2. Focus Workflow 2 — Find, Download & Run Local Model (`wf2_local_model_lifecycle`)

**Required Official Baselines:** At least 2 of `ollama`, `lm_studio`, `huggingface_cli` (same model quantization, prompt, and hardware).

**Mandatory Invariants:**
- `confinedShareWorkerVerified = true`: `cloak-share-worker` packaged and confined on macOS Seatbelt, Windows AppContainer (`cloak-share-worker.exe`), and Linux Landlock+seccomp.
- `streamingSmokeV2Passed = true`: Local model studio runs streaming `smoke-v2` (not `smoke-v1`).
- `localOnlyModeGateVerified = true`: Strict `Local only` blocks external egress with inline download mode toggle when user intentionally downloads a model.

### Clean-Machine Steps (Run on macOS, Windows 11, Ubuntu DEB, Fedora RPM)
1. **Install (`install`):** Confirm `cloak models share-status --json` reports `workerBinaryAvailable: true` and `sandboxEnforced: true`.
2. **Verified Download (`dependency_runtime_download`):** Browse hardware-appropriate catalog, verify disk-space estimate, verify `Local only` inline gate, download a GGUF/MLX model over verified HTTPS (and test confined P2P worker), confirming SHA-256/Ed25519 verification.
3. **Auth & Permissions (`authentication`):** Confirm no unexpected elevation required for normal model execution and confined worker rejects unauthorized filesystem/network access.
4. **Task Completion (`task_completion`):** Start the model, pass streaming `smoke-v2`, complete a chat turn, and run 1 request through `:8742` from a connected coding agent.
5. **Cancellation (`cancellation`):** Cancel an in-progress download (verify partial file cleanup) and stop a running model mid-generation (verify `MemoryGovernor` releases lease cleanly).
6. **Persistence (`persistence`):** Restart Cloak; confirm downloaded model remains indexed and ready without re-downloading.
7. **Recovery (`recovery`):** `kill -9` / terminate app while model runtime is active; verify `0` orphaned `llama-server` / `vmlx` / `cloak-share-worker` processes and clean restart.

---

## 3. Focus Workflow 3 — Personal Agent Home + Taskmarket (`wf3_agent_home_taskmarket`)

**Required Official Baselines:** `taskmarket_web_cli` (official Daydreams Taskmarket web/CLI client).

**Mandatory Invariants:**
- `policyEpochBound = true`: Changing Security Profile / Offline Session invalidates stale proposals.
- `approvalBindingV3Verified = true`: Execution enforces `ApprovalBindingV3` over exact action payload + policy epoch.
- `nativeOsBiometricApproval = true`: Execution & withdrawal require Touch ID (macOS), Windows Hello (Windows), or Polkit `auth_self` (Linux) — **never** a hold-to-confirm bypass.
- `crashRecoveryReconciled = true`: Restart after mid-flight interruption reconciles the durable 4-track journal without duplicate submission or spend.

### Clean-Machine Steps (Run on macOS, Windows 11, Ubuntu DEB, Fedora RPM)
1. **Install (`install`):** Verify `AgentHomeView` and Taskmarket workspace load cleanly and share state with `cloak taskmarket snapshot --json` and MCP tools.
2. **Runtime & Discovery (`dependency_runtime_download`):** Browse live tasks on testnet/staging, verify model recommendation (`cloak-auto-economy`), and create an isolated workspace.
3. **Biometric Approval (`authentication`):** Queue a proposal via CLI/MCP → review in `AgentHomeView` → verify changing posture bumps `PolicyEpoch` and rejects stale approval → approve fresh proposal via native OS biometric prompt (Touch ID / Windows Hello / Polkit).
4. **Task Completion (`task_completion`):** Stage artifact through Two-Way Disclosure Airlock (confirm secret/PII scan), execute approved action, and verify receipt + `X-Cloak-Task-Id` margin tracking.
5. **Cancellation (`cancellation`):** Deny/cancel an OS auth prompt or queued proposal; verify fail-closed abort with zero network broadcast or spend deduction.
6. **Persistence (`persistence`):** Restart Cloak; verify proposals inbox, job journal, and execution receipts survive cleanly and listing never mutates running/completed jobs.
7. **Recovery (`recovery`):** Simulate offline/network drop or hard kill during reconciliation; relaunch and run recovery/reconcile confirming exact-once convergence.

---

## 4. Platform-Specific Qualification Checklists (§4B Linux & §4C Windows)

### §4B Linux Qualification (Ubuntu 24.04 LTS + Fedora 41+, Kernel >= 6.7)
- **DEB & AppImage (Ubuntu 24.04 x64/arm64):**
  ```bash
  sudo apt-get install -y ./regents-cloak_*.deb
  ./scripts/linux/verify-installed-linux.sh --appimage ./Regents*.AppImage --report ubuntu-report.json
  CLOAK_SHARE_WORKER_BIN=/usr/bin/cloak-share-worker CLOAK_SHARE_TEST_PUBLIC_DNS=github.com \
    cargo test --manifest-path core/Cargo.toml -p cloak-model-share --test worker_confinement -- --nocapture
  sudo apt-get purge -y regents-cloak
  ```
- **RPM (Fedora 41 x64/arm64):**
  ```bash
  docker run --rm --security-opt seccomp=unconfined --security-opt apparmor=unconfined \
    -v "$PWD:/work" -w /work fedora:41 \
    bash /work/scripts/linux/verify-installed-rpm.sh \
      --rpm "/work/$(ls windows/src-tauri/target/release/bundle/rpm/*.rpm | head -n 1)" \
      --report /work/fedora-rpm-report.json
  ```
- **Desktop/Auth/Backend Checks (real desktop session):**
  - Wayland + X11 window open/tray toggle, file dialog open/save, clipboard guard.
  - Freedesktop Secret Service (`oo7` / GNOME Keyring / KWallet) locked vs unlocked behavior (verify explicit degraded-fallback warning, never silent custody downgrade).
  - Polkit `sh.regents.cloak.reveal-key` (`auth_self`) approve, cancel, and missing-agent fail-closed paths.
  - Bundled `llama-server` CPU + Vulkan discovery, idle sleep, and `kill -9` orphan count `== 0`.
  - **Update-channel truth:** `windows/src-tauri/tauri.linux.conf.json` sets `plugins.updater.endpoints: []` and `WindowsUpdates.tsx` explicitly documents manual `.deb`/`.rpm`/`.AppImage` updates.
  - **Scope truth:** Sealed zkAPI VM remains explicitly unavailable/deferred on Linux and excluded from the 3-OS common promise.

### §4C Windows 11 Qualification (x64 NSIS + MSI)
- **Installer Lifecycle:** Clean install NSIS `*-setup.exe` and `.msi`, verify upgrade-in-place, verify bundled sidecars (`cloak.exe`, `cloak-share-worker.exe`, `cloak-near.exe`, `cloak-sender.exe`, `cloak-wallet.exe`, `tor.exe`, `llama-server.exe`), and verify clean uninstall removes binaries and stops helpers.
- **Native Custody & Auth:** Verify DPAPI + Windows Hello (`confirm_owner_for`) on credential reveal, Taskmarket execution/withdrawal, and value-moving wallet/provider ops (approve, cancel, locked session).
- **Confinement & Worker Lifecycle:** Verify `cloak-share-worker.exe` runs inside Windows AppContainer (`cloak-win-sandbox`), passes confinement tests, survives sleep/resume, and leaves `0` orphaned processes after forced termination.
- **GPU/CPU Backends & Optional Hyper-V:** Verify bundled CPU/Vulkan/CUDA discovery and `MemoryGovernor` lease denial/eviction; if qualifying Hyper-V Sealed VM on supported Windows Pro/Enterprise, verify preflight checks, boot, stop/restart, and note that encrypted zkAPI payment disk remains macOS-only unless explicitly shipped.

---

## 5. Tracked Deferred Rust Follow-Up (Post Active Tier A/B `lib.rs` Merges)

- **`windows/src-tauri/src/lib.rs:3824-3829` (`open_main_window` allowlist):** TypeScript `SCREEN_ROUTES` and `TrayScreen` already cover `"yukon"`, `"arkhai"`, `"antseed"`, `"secrets-broker"`, `"memory"`, `"shieldedWallet"`, and `"malibu"` (landed in `9d2f4d4d`), while the Rust `open_main_window` match arm still omits those 7 route strings. Apply that 3-line Rust allowlist sync once the active Tier A/B `lib.rs` PRs land to keep deep-link IPC 1-to-1 with `SCREEN_ROUTE_IDS`.
