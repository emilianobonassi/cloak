# Cloak GPUI Desktop — Route, Modal, Shortcut & Prototype Inventory

**Integration SHA:** `origin/main` (`c92f2b252`, descendant of reviewed baseline `979ddccdb028bf225f68c55b61564cf41855c45c`)
**Pinned GPUI Kit:** `gpui-kit = "=1.0.0"` (`gpui-pre`, `component`, `assets`, `x11`; dev `test-support`)
**Desktop Toolchain:** Rust `1.100.1` (`desktop/rust-toolchain.toml`); `core/` (`rust-version = "1.89"`) and `wallet/clear-sign-core` (`rust-version = "1.89"`) remain MSRV-1.89 compatible.

---

## 1. Local Prototype Module Mapping (`proto/gpui-prototype`)

An unmerged local prototype exists in worktree `proto-gpui-cloak-engine/proto/gpui-prototype/`. Before creating any new crate, its modules were mapped against §2 runtime ownership boundaries:

| Prototype Module | Existing Prototype Responsibility | Target §2 Boundary & Pilot Disposition |
|---|---|---|
| `cloak-app/src/runtime.rs` + `store.rs` | Monolithic runtime mixing chat, catalog, jobs, wallet approvals, and SQLite WAL in one crate | Replaced for the pilot by focused `desktop/crates/cloak-desktop-service` (`ledger.rs`, `service.rs`, `fake_worker.rs`) strictly enforcing §4–§6 host-commit, CAS decision claim, two-phase worker prep, and audience redaction |
| `cloak-app/src/policy.rs` + `resources.rs` | Policy snapshot wrapper and resource tracking | Directly reuse `cloak_core::approval_contract::ApprovalBindingV3`, `cloak_core::agent_home::PolicySnapshot`, and `cloak_core::memory_governor::MemoryGovernor` inside `cloak-desktop-service` |
| `cloak-app/src/ipc.rs` + `gateway.rs` + `mcp.rs` + `cloak-engine` | Separate UDS daemon process + HTTP/MCP proxy | Deferred per §2 ("Prefer an in-process service for the first self-contained build. Introduce a separate engine process only for a demonstrated lifetime or isolation requirement.") |
| `cloak-gpui/src/app_view.rs` + `shell.rs` | Prototype 6-tab UI (`Chat`, `Catalog`, `Surfaces`, `Activity`, `Finance`, `Notebook`) + Quick Bar + `gpui-webview` | Replaced for the pilot by `desktop/crates/cloak-desktop` following actual Cloak spheres (`MainWorkspaceView.swift`, `windows/src/lib/navigation.ts`, `docs/design-guide.md`) with zero `gpui-webview` and zero `Dialog` Enter-to-confirm / `NumberInput` f64 hazards |
| `cloak-gpui/src/benchmark.rs` | Metal frame timing & RSS probe | Deferred to benchmark qualification stage (Change D/E) against matched native Cloak baselines |

---

## 2. Desktop Route, Sphere, Modal, Deep-Link & Shortcut Inventory

Sources: `app/Sources/RegentsCloak/App/MainWorkspaceView.swift`, `windows/src/lib/navigation.ts`, `app/Sources/RegentsCloak/WalletView.swift`, `app/Sources/RegentsCloak/PrivateFundsLifecycle.swift`, `app/Sources/CloakChat/PrivateFundsTeardownCore.swift`, `app/Sources/RegentsCloak/App/AppDelegate+Launch.swift`, and `docs/design-guide.md`.

| Surface / Route | macOS Owner (`origin/main`) | Windows/Linux Owner (`origin/main`) | New GPUI Owner | Shortcuts / Deep Links | Fixture Coverage (Changes A–C) | macOS | Windows | Linux |
|---|---|---|---|---|---|---|---|---|
| **Chat** (`chat`) | `MainWorkspaceView.swift` (`ChatView`) | `windows/src/App.tsx` (`chat`) | `cloak-desktop` (`Sphere::Chat`, `ChatStore`) | `⌘⌥1` / `Ctrl+Alt+1`; double-click toggles threads | Large streaming chat replay running concurrently alongside wallet review; caret & scroll preservation | Verified (`pilot_acceptance` + `recovery_and_lifecycle` 100-tick rollover test + macOS smoke) | NOT RUN | NOT RUN |
| **Local** (`local`: Models, Files, Voice/Translate, Inbox & Profile, Secrets & SSH, Offline Packs) | `LocalWorkspaceView` (`MainWorkspaceView.swift`) | `LOCAL_PILLARS` (`navigation.ts`) | `cloak-desktop` (`Sphere::Local`) | `⌘⌥2` / `Ctrl+Alt+2`; routes `local`, `local-models`, `library`, `websites`, `voice`, `inbox`, `profile`, `projects`, `secrets-broker`, `offline` | Shell route + platform-only tab notation (`voiceMedia` Windows/macOS vs `Translate` Linux; `notebooks` macOS-first) | Shell route compiled & smoke-opened (Change E pending) | NOT RUN | NOT RUN |
| **Cloud & Credits** (`cloud`: Overview, Anon Inference `zkapi`, NEAR, Phala, Venice, Surplus, Boundless, Pearl, Prime, OpenRouter, Engy, DeepInfra, AkashML, Malibu, Chutes, Orbio, OpenGradient) | `CloudAndCreditsView` + `WalletView.swift` (`FundsTab.visibleTabs(for:)`) | `CLOUD_PROVIDER_TABS` + `isCloudTabAllowed` (`navigation.ts`) | `cloak-desktop` (`Sphere::Cloud`) | `⌘⌥3` / `Ctrl+Alt+3`; routes `cloud`, `zkapi`, `malibu` | Profile-gated tab visibility (`LocalOnly` => 0 cloud tabs, `AnonCloud` => `zkapi` only, `PrivateCloud` => all tabs); no automatic discovery of funding accounts by agents | Shell route + profile gate compiled (Change E pending) | NOT RUN | NOT RUN |
| **Apps & Agent Home** (`apps`: Connected Apps, Agent Home Inbox, Activity, Permissions) | `ConnectedAppsWorkspaceView` + `UnifiedAgentProposalsStore` | `appsTab: "apps" \| "agentHome" \| "activity" \| "permissions"` | `cloak-desktop` (`Sphere::Apps`, `InboxStore`, `WalletReviewView`) | `⌘⌥4` / `Ctrl+Alt+4`; routes `apps`, `agent-home`, `proposals`, `activity`, `permissions` | Redacted global inbox (`"Wallet review requested"` only), on-demand authorized detail load for `p1` (rev 7 -> rev 8 mutation), `p2` (two-ID private op), `p3` (simulated confirm + restart), `p4` (Safe v1.4.1 batch) | Verified (`pilot_acceptance` 2/2 + `recovery_and_lifecycle` 6/6 + macOS smoke) | NOT RUN | NOT RUN |
| **Private Funds** (`privateFunds`: macOS ships `Overview`, `Privacy Pools v2`, `RAILGUN`, `Zcash (ZEC)`, `PQAI Ethereum`, `Tacit`, `SEAL (Sepolia)`, and `Zama` [only `Aztec (Dev)` is `#if DEBUG \|\| CLOAK_SHIELDED_WALLET_DEV`]; Win/Linux ships `EVM Shielded` + `Zcash (ZEC)`) | `ShieldedWalletView.swift:196-212` + `PrivateFundsLifecycle.swift:6-19` + `PrivateFundsTeardownCore.swift` | `ShieldedWalletView.tsx:53` (`RAIL_OPTIONS`: `evm`, `zcash`) + `ZcashWalletView.tsx` (`PQAI Ethereum`, `Tacit`, `SEAL`, `Zama` pending shared port) | `cloak-desktop` (`Sphere::PrivateFunds`, `FundsStore`) | `⌘⌥5` / `Ctrl+Alt+5`; routes `privateFunds`, `shieldedWallet` | Offline pilot: `evm-fixture` / `zcash-fixture` teardown on `LeavePrivateFunds`, `RailChanged`, `WindowHidden`, `WindowClosed`, `Sleep`, `SessionLock`, `Lockdown`, `OfflineEnforced`, `LocalOnly`, clipboard clear, + `p2` two-ID fixture; live `Privacy Pools v2`, `RAILGUN`, `Zcash`, `PQAI Ethereum`, `Tacit`, `SEAL`, `Zama` pending Change E | Offline pilot verified (`pilot_acceptance` + `recovery_and_lifecycle`); live rails pending Change E | NOT RUN | NOT RUN |
| **Local Work** (`localWork`: `Overview` + all 10 `LocalWorkTab.integrations` on macOS: `Darkbloom`, `Antseed`, `Malibu`, `Taskmarket`, `POIDH`, `Arkhai SCM`, `Yukon`, `Bio`, `Pearl`, `IMD`; vs 6 `LOCAL_WORK_TABS` on Win/Linux: `darkbloom`, `antseed`, `taskmarket`, `arkhai`, `yukon`, `pearl` [Pearl joined Win post-0.11.1]) | `LocalWorkWorkspaceView` (`MainWorkspaceView.swift:25-28`, `Overview` + 10 integrations) | `LOCAL_WORK_TABS` (`navigation.ts:6-7`, 6 tabs; Pearl joined Win post-0.11.1) | `cloak-desktop` (`Sphere::Work`) | `⌘⌥6` / `Ctrl+Alt+6`; routes `local-work`, `arkhai`, `antseed`, `darkbloom`, `taskmarket`, `yukon`, `pearl` | Shell route + explicit pending-shared vs host-only separation: **Malibu** (shared client route pending; MLX **Malibu Host** macOS-only), **POIDH** (pending shared route), **IMD** (pending shared route), **Darkbloom** (macOS host-only), **Bio/marimo** (macOS-first; embedded notebook evaluated separately) | Shell route compiled & smoke-opened (Change E pending) | NOT RUN | NOT RUN |
| **Regents** (`regents`) | `RegentsWorkspaceView` | `regents` (`navigation.ts`) | `cloak-desktop` (`Sphere::Regents`) | `⌘⌥7` / `Ctrl+Alt+7`; route `regents` | Shell route | Shell route compiled & smoke-opened (Change E pending) | NOT RUN | NOT RUN |
| **Settings** (`settings`: Preferences, Status & Proofs, Advanced, Feedback) | `SettingsView` + global Security Profile | `SETTINGS_TABS` (`navigation.ts`) | `cloak-desktop` (`Sphere::Settings`, `AppSession`) | `⌘,` / `Ctrl+,`; routes `settings`, `general`, `updates`, `status`, `trust-proofs`, `advanced`, `feedback` | Single global Security Profile selector (`Local only`, `Anonymous cloud`, `Private cloud`), Pause toggle, Offline Session switch, Display Locale toggle (`en-US` / `de-DE` / `fr-FR`) | Verified (pause/profile persistence in `recovery_and_lifecycle`) | NOT RUN | NOT RUN |
| **Wallet Review Surface** (dedicated view, NOT `Dialog`) | `WalletClearSignModels.swift` + `WalletView.swift` | `WalletSignerToolsPanel.tsx` | `cloak-desktop` (`WalletReviewView`, `ReviewSession`) | Opened from Agent Home row; `Esc` closes without approving; `Enter` on initial focus never approves | All 6 §3 sections: identity, exact U256 effects + checked text amount parser, certainty + live diff, disclosure, deliberate choice with risk acks cleared on rev/gen change, result & recovery (`"We couldn’t confirm whether it was sent. Check status before trying again."`) | Verified (`pilot_acceptance` AccessKit + keyboard + restart + `wallet-clear-sign-core` 5/5 + `cloak-wallet` parity 2/2) | NOT RUN | NOT RUN |
| **Modals / Sheets & System Prompts** | `WalletView.ActiveSheet` (`crossRailBridge`, `terms`, `recovery`, `allowances`), `modalEditingGuard`, Permission & Tripwire sheets | Tauri modals + permission prompts | Deferred to Change D/E (dedicated review view used for pilot) | `Esc` dismisses safely (deny/block for permission & Tripwire) | Simulated OS presence check & foreground-loss vs genuine lock differentiation tested in service + UI suite | Service verified (`recovery_and_lifecycle`); native sheets Change D/E | NOT RUN | NOT RUN |
| **OS Hooks, Deep Links & Lifecycle** | `AppDelegate+Launch.swift` (`NSWorkspace.willSleep`, `screensDidSleep`, `applicationDidHide`, `cloak://oauth/orbio/callback`, Sparkle updates, Tray/MenuBar, Quick Bar) | `windows/src-tauri/src/lib.rs` (Tray, close-to-tray, updater, single-instance) | Service lifecycle commands in Change C; native OS adapters in Change D | `cloak://`, `cloak-dev://`, global Quick Bar shortcut | Service-level `LifecycleEvent` state machine tested across all §6 rows; native tray/Sparkle/single-instance deferred to Change D | Service verified (`recovery_and_lifecycle`); native OS hooks Change D | NOT RUN | NOT RUN |

---

## 3. Private Funds Rail Coverage by Surface (`c92f2b252`)

| Rail (`PrivateFundsLifecycle.swift:6-19`) | macOS (`ShieldedWalletView.swift:196-212`) | Windows / Linux (`ShieldedWalletView.tsx:53`) | Offline GPUI Pilot (Changes A–C) | Shared GPUI Target |
|---|---|---|---|---|
| `Overview` | Shipped | Shipped (EVM overview) | Position summary & rail switcher | Change E |
| `Privacy Pools v2` & `RAILGUN` (EVM Shielded) | Shipped | Shipped (`RAIL_OPTIONS: evm`) | `evm-fixture` teardown + clipboard clear | Change E |
| `Zcash (ZEC)` | Shipped | Shipped (`RAIL_OPTIONS: zcash`, `ZcashWalletView.tsx`) | `zcash-fixture` rail-switch teardown + `p2` two-ID fixture | Change E |
| `PQAI Ethereum` | Shipped (`0.11.2-1414` & `c92f2b252`) | Pending port | Not yet wired in offline pilot | Shared workflow pending port (Change E) |
| `Tacit` | Shipped (`0.11.2-1414` & `c92f2b252`) | Pending port | Not yet wired in offline pilot | Shared workflow pending port (Change E) |
| `SEAL (Sepolia)` | Shipped (`0.11.2-1414` & `c92f2b252`) | Pending port | Not yet wired in offline pilot | Shared workflow pending port (Change E) |
| `Zama` | Shipped (`0.11.2-1414` & `c92f2b252`) | Pending port | Not yet wired in offline pilot | Shared workflow pending port (Change E) |
| `Aztec (Dev)` | Conditional (`#if DEBUG \|\| CLOAK_SHIELDED_WALLET_DEV`) | Not shipped | Excluded from pilot | Dev-only conditional |

---

## 4. Security & Teardown Parity Checklist (Preserved from `PrivateFundsTeardownCore.swift`)

- **Hard-lock reasons** (invalidate pending owner authority, tear down active wallet sessions, clear owned clipboard, require fresh authorized snapshot on return):
  `SystemSleep`, `ScreenSleep`, `SessionLock`, `UserSwitch`, `EmergencyLockdown`, `OfflineEnforced`, `LocalOnlyProfile`, `PolicyChanged`.
- **Soft deactivation reasons** (redact sensitive surface, clear owned clipboard, preserve already-claimed dispatches, never auto-reopen on selection reset):
  `LeavePrivateFunds`, `RailChanged`, `WindowHidden`, `WindowMinimized`, `WindowClosed`, `DoorPaused`.
- **Expected OS authentication prompt vs. genuine lock:** Foreground loss caused by an in-flight OS presence prompt disables unrelated actions and returns to the exact `(proposal_id, revision)` after completion, discarding stale results if revision/generation drifted.
