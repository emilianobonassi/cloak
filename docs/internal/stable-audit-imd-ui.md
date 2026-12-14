# Stable Confidence Audit — Area #10A: IMD Work Integration (`Work → IMD`)

- **Branch:** `feat/stable-audit-imd-ui` (rebased cleanly onto `origin/main @ 54e698d4`)
- **Scope:** `app/Sources/RegentsCloak/LocalWork/{IMDModels,IMDStore,IMDWorkspaceView}.swift`, `core/crates/cloak-core/src/imd/{mod,models,client,mcp}.rs`, `app/Tests/CloakTests/IMDHardeningTests.swift`
- **Verification Status:** `SOURCE-ONLY` (Phase 1 zero local Rust/Swift build rule observed: `swiftc -swift-version 6 -parse`, `python3 scripts/check_budgets.py`, `git diff --check`, and static hygiene audits executed; `cargo test` and `swift test` pending Co-Chief's serialized `lockf` Phase 2 slot after Wave 2A lands).

---

## 1. Audited Surfaces & What Already Held Up

The `origin/main @ 3478174c` IMD implementation already preserved several strong architectural boundaries:
1. **External browser confirmation (`LocalWorkWorkspaceView.swift:146, 257`):** All external URL opens route through `onExternalURL` → `.cloakExternalBrowserSheet($confirmExternalURL)` (`ExternalBrowserConfirmSheet`). Zero silent `NSWorkspace.shared.open` calls exist in IMD.
2. **Effective security posture & fail-closed networking (`LocalWorkWorkspaceView.swift:249-250`, `client.rs:157-172`):** IMD uses `settings.effectiveSecurityProfile.allowsCloudIntegrations` and `WorkBlockedBanner`, retains `TorSocksResolver` across sequential sub-requests, enforces a 4 MiB streaming cap, clamps `Retry-After` to `[1s, 900s]`, and checks live policy mid-flight before every sub-request.
3. **Markdown / format-string injection hygiene (`IMDWorkspaceView.swift`):** Dynamic public strings render through `Text(verbatim:)` rather than `LocalizedStringKey` interpolation, and `ImdPageView::safe_chat_draft` excludes raw public objectives, filenames, and job UUIDs.
4. **Scoped MCP surface (`core/crates/cloak-core/src/imd/mcp.rs`):** Exposes strictly 6 read/draft tools (`cloak_imd_status`, `cloak_imd_list_workers`, `cloak_imd_get_worker`, `cloak_imd_list_activity`, `cloak_imd_get_work_detail`, `cloak_imd_draft_request`) with zero signing, payment, or owner-control authority.

---

## 2. Findings & Surgical Fixes Applied

### P0 — Disclosure Check Bypass After Brief Edit & Async RAG Race
- **Where:** `IMDWorkspaceView.swift:250-283`, `IMDStore.swift:247-302`
- **Bug:** After **Run Disclosure Check** passed once, **Open on explorer.imd.fun** remained unlocked even if the user subsequently edited `requestBrief`, `requestSourceURL`, or `requestKind` to insert secrets, PII, or private notes. In addition, `runDraftDisclosureCheck` lacked a generation token, allowing a slower earlier `LocalFolderRAGIndex.shared.buildPrivateCorpus` run to overwrite a newer check or re-unlock handoff after an edit.
- **Fix:** Added `draftCheckGen: UInt64` and `clearDraftCheck()` in `IMDStore.swift`; bumped `draftCheckGen` and cleared `draftCheck` at the start of every check and on every edit (`.onChange(of: [requestKind, requestBrief, requestSourceURL])` in `IMDWorkspaceView.swift`); discarded stale async completions where `gen != draftCheckGen`.

### P1 — Slow Offline Disk Cache Load Could Overwrite Live Snapshot
- **Where:** `IMDStore.swift:326-358`
- **Bug:** `loadCachedSnapshot(for:)` unconditionally wrote `snapshots[target]` with `fromCache: true` when `imd.inspect` returned, even if the connection transitioned online (`available == true`) or a live `refresh()` populated `snapshots[target]` while the disk read was in flight.
- **Fix:** Guarded cached publication with `, !available, snapshots[target] == nil` and deduplicated `InspectReq` + `IMDSnapshot` construction across `refresh()`, `loadPersistedState()`, and `loadCachedSnapshot()`.

### P1 — Non-Watchable Routes Enabled `Watch` Button & Swallowed Persistence Errors
- **Where:** `IMDModels.swift:48-58`, `IMDStore.swift:222-243`, `IMDWorkspaceView.swift:308-323`
- **Bug:** `Button("Watch")` was enabled whenever `IMDRoute.lookup(watchInput) != nil`, which includes job UUIDs and `explorer.imd.fun/jobs|goals/...` URLs even though Rust `ImdController::add_watch_target` only accepts `0x` wallets and numeric seats. Clicking **Watch** cleared `watchInput`, Rust returned `Err(...)`, and `IMDStore.updateWatchlist` (`try?`) silently dropped the error.
- **Fix:** Added `IMDRoute.isWatchTarget` (true only for `.wallet` and `.worker`), gated both the **Watch** button and `.onSubmit` on `isWatchTarget`, and surfaced `store.watchError` in `settingsTab` instead of swallowing FFI errors.

### P1 — Corrupt `watchlist.json` / `cache.json` Recovery & Cache Route Integrity
- **Where:** `core/crates/cloak-core/src/imd/mod.rs:113-175, 240-325`
- **Bug:** `read_json_opt(&path).unwrap_or_default()` silently discarded corrupt `watchlist.json` bytes (overwriting user data on the next mutation without preserving a backup), left corrupt `cache.json` broken on disk, performed an unlocked read of `cache.json` before locked write in `inspect_with_transport`, and served cached entries in `inspect_or_cached_live` without verifying `c.route == *route` or non-empty summary (and skipped cached fallback when Tor was stopped even though `IMDStore` requests it when `!available`).
- **Fix:** Added `read_json_recover` backed by `crate::storage::{quarantine_corrupt_file, remove_file_if_exists}` (preserving corrupt `watchlist.json` into an owner-only `watchlist.corrupt-<ts>-<id>.json` backup and removing corrupt `cache.json`), unified read-prev + upsert atomically inside `upsert_cache_entry` using `write_json_pretty_atomically`, and verified `c.route == *route && !c.page.summary.trim().is_empty()` before returning cached snapshots.

### P1 — Prompt-Injection / Smuggling Sanitization, Quarantine Traversal & MCP `limit` Enforcement
- **Where:** `core/crates/cloak-core/src/imd/{models,client,mcp}.rs`
- **Bugs:**
  1. `clean_single_line` (`models.rs:455`) did not strip invisible smuggling / BiDi override / control characters or bound extreme lengths; `DeliveryTrack::from_raw` (`models.rs:193`), `normalize_enrollment_status` (`models.rs:429`), `build_worker` `daemonVersion` (`client.rs:670`), and `build_job` `blockedReason` (`client.rs:904`) bypassed `clean_single_line`.
  2. `quarantine_deliverable_bytes` (`client.rs:1038-1064`) sanitized `../../.env` to `_.._.env` instead of taking the final path basename after `/` and `\` first, and returned raw UTF-8 in `preview_text` without stripping BiDi override / invisible smuggling / C0 control characters.
  3. `dispatch_imd_mcp_tool` → `read_route` (`mcp.rs:97-123`) attached `"limit": lim` to JSON for `cloak_imd_list_workers` and `cloak_imd_list_activity` without actually truncating `page.sections[i].rows` to `lim`.
- **Fix:** Hardened `clean_single_line` via `PrivacyShield::strip_invisible_smuggling_chars`, control-char stripping, and a 280-char cap; routed `DeliveryTrack::Failed`, `normalize_enrollment_status`, `daemonVersion`, and `blockedReason` through `clean_single_line`; extracted strict path basename (`rsplit(['/', '\\'])`) and stripped smuggling/control chars in `quarantine_deliverable_bytes`; enforced `sec.rows.truncate(lim)` in `mcp.rs`; unified `network_block_reason` across `ImdCapabilityMatrix::evaluate` and `ImdNetworkPolicy::check_allowed`; reused `work_http::read_bounded_bytes` in `client.rs` (dropping superseded manual chunk-loop and keeping `54e698d4`'s `work_http::InFlightRegistry`).

### P1 — Human-First Simplicity, Selectable Text, External Link & Full-Row Disclosure Hitbox
- **Where:** `app/Sources/RegentsCloak/LocalWork/IMDWorkspaceView.swift`
- **Violations fixed (`~/.gemini/config/rules/cloak-human-first-simplicity.md`):**
  - **Rule #6:** Added `.textSelection(.enabled)` at the top-level `Form` in `screen(at:)` so every banner, summary, `Previously`, `boundaryNotice`, disclosure finding, and row is selectable.
  - **Rule #9:** Replaced `"Open on explorer.imd.fun…"` with a trailing `arrow.up.right` icon (RTL-flipped, `accessibilityHidden(true)`), keeping external confirmation via `onExternalURL` → `.cloakExternalBrowserSheet`.
  - **Rule #10:** Replaced bare `DisclosureGroup` on collapsible `Files` sections with Cloak's shared `DisclosureHeader` (full-row click hitbox, tactile hover/press feedback, RTL chevron flip, Reduce Motion support, and VoiceOver expanded/collapsed value).
  - **Rule #1 & `better-writing`:** Replaced internal engineering jargon (`Phase 1–2`, `PR 4–5`, `eip155:1 IMD Permit2 + QuoteApproval`, `WalletKind::Imd`, `U256`, `UNLICENSED package`, `/jobs`) on primary human surfaces with calm, plain-English copy.

---

## 3. Regression Coverage Added (Uncapped, 0 Production LOC)

Added `app/Tests/CloakTests/IMDHardeningTests.swift` covering via real `CloakFFI` dispatch:
- Fail-closed lockout across `localOnly`, `anonCloud`, `offlineSessionEnforced`, and `viaTor + nil torSocksProxy` on `imd.state`, `imd.inspect`, and `imd.mcp_call`.
- Corrupt `watchlist.json` backup quarantine (`watchlist.corrupt-*.json`), corrupt `cache.json` auto-recovery, valid offline/needsTor cached serving, mismatched-route & empty-summary cache rejection, and MCP `cloak_imd_list_workers` `limit` row truncation.
- Watchlist rejection of job UUIDs, Explorer URLs, invalid addresses, and 64-char label capping; lookup parser bounds against extra segments, fragments, `http://`, `u64` overflow, and >256-char inputs.
- Two-Way Disclosure Firewall bounds (unsupported kind, empty & >8,000-char briefs, `http://` & credentialed URLs, deterministic `draftCheckToken` change on edit, 8-word local private corpus overlap + path leaks, and MCP `disclosure_blocked`).
- Deliverable quarantine hardening (`../../.env` → `env`, `C:\Users\alice\.bashrc` → `bashrc`, BiDi RLO/ZWSP/ESC stripping in `previewText`, SHA-256 match/mismatch, Mach-O executable preview suppression, and >4 MiB cap rejection).

---

## 4. Phase 1 Zero-Build Verification & Budget Accounting

- `swiftc -swift-version 6 -parse` on `IMDModels.swift`, `IMDStore.swift`, `IMDWorkspaceView.swift`, and `IMDHardeningTests.swift`: **PASS**
- `python3 scripts/check_budgets.py`: **`+25` raw prod lines (`+17` non-blank/non-comment prod LOC) vs `origin/main @ 54e698d4`** (total `308,018 / <= 306,000`; `origin/main @ 54e698d4` itself sits at `307,993` pending Track 2 Wave 2A slimming).
- `git diff --check origin/main..HEAD`: **PASS**
- Static audit across all touched IMD production files: `0 #[allow]`, `0 chunks_exact(`, `0 .unwrap()/.expect()/try!/fatalError(`, `0` new Swift semicolons, `0` new/edited lines > 120 chars, `0` unescaped dynamic `Text`/`Label` interpolations, `0` local `core/target` or `app/.build` artifacts.
- **Not yet executed (deferred until Wave 2A lands & Co-Chief grants serialized `lockf` build slot):** `cargo check`/`cargo test --test imd_contract_tests` and `swift test --filter IMD`.
