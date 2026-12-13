# Cloak Integration Architecture & Scaling Standard

This document defines the mandatory architecture, UX pattern, performance rules, and LOC hygiene required for every integration added to or merged into Regents Cloak across **Local**, **Cloud**, **Private**, and **Work**.

---

## 1. Descriptor-Driven Registration (No Parallel Enum Fan-Out)

Cloak ships 50+ integrations across four spheres. Adding a new integration must stay `O(1)` in metadata wiring instead of duplicating switches across dozens of Swift, Rust, and TypeScript files.

- **Single source of truth in Rust (`core/crates/cloak-core`):**
  - Cloud inference providers register static metadata, allowed origins, protocol family, privacy fact matrix, and privacy taxonomy in `reference/provider-catalog.v1.json` and `ProviderRegistry` (`core/crates/cloak-core/src/provider_registry.rs`).
  - Cross-sphere discovery metadata (`Local`, `Cloud`, `Private`, `Work`) is exposed via `ProviderRegistry::integration_catalog(Option<IntegrationSphere>)` and FFI op `providers.integration_catalog`.
  - Standard OpenAI-compatible Cloud providers MUST reuse `ProtocolFamily::OpenAiCompat` and `providers.compat_prepare_request` / `providers.compat_postprocess` rather than creating bespoke per-provider Swift/TS HTTP clients.
  - Keychain storage MUST reuse `ProviderKeychain.<provider>` (macOS) and `EncryptedCredentialStore` keyed by canonical provider ID (Windows/Linux) — never add duplicate per-provider keychain helper structs.
- **Settings Search Indexing:**
  - Every new Cloud, Work, or Private integration MUST appear in `SettingsSearchIndex` (`app/Sources/RegentsCloak/Settings/SettingsChrome.swift`) via its typed `SettingsSearchEntry.Destination` so users can jump to it directly from `⌘,` search.

---

## 2. Scalable Navigation UX (Enabled Sidebar + Catalog Gallery)

Horizontal pill bars overflow once a sphere passes 4–5 integrations.

- **Default sphere layout (`Cloud`, `Work`, and incoming `Private` rails):**
  - Open on an **Overview / Catalog Gallery** (with category filter pills, live search box, status badges, and hover-highlighted cards) rather than eagerly mounting or starting a heavyweight runtime.
  - Pair the gallery with a **collapsible left sidebar** (`~192–196pt`, auto-collapsing below `~900–940pt` to a compact header menu picker, matching `LocalWorkWorkspaceView` and `RegentsWorkspaceView`).
  - Support `⌘[` to return from any integration detail view back to the sphere's Overview gallery.
  - External website links on integration cards MUST open through `ExternalBrowserConfirmSheet` (never raw `NSWorkspace.shared.open` without confirmation).
- **Chat Provider Picker (`ChatProviderModelPicker`):**
  - Group **Ready / Configured** cloud providers at the top; collapse unconfigured providers under a `DisclosureGroup("More Providers (N)")` so adding more providers never bloats the dropdown.

---

## 3. Mandatory Performance & Hot-Path Rules

Every PR adding or updating an integration MUST satisfy these invariants:

1. **Zero sync FFI or blocking I/O on `@MainActor` / Tauri main thread:**
   - macOS: use `CloakFFI.invokeDetached(...)` inside async `Task` for network, wallet, catalog, or SQLite FFI calls. `CloakFFI` codecs are lock-free per call (no global `Mutex`).
   - Windows/Linux (Tauri): commands doing disk, SQLite, keystore, or HTTP work MUST be `async fn` and run blocking Rust work inside `tokio::task::spawn_blocking`.
2. **No eager singleton instantiation on app launch or unrelated views:**
   - Every heavyweight service singleton (`ShieldedWallet`, `ZcashWallet`, `OfflineDataManager`, `SecretsBrokerService`, `ClipboardSecretGuard`, `DarkbloomMode`, `AntseedMode`, `OrbioMode`, `OpenGradientMode`) MUST expose a non-instantiating handle (`static var ifInitialized` or `made*Mode`) for status badges, shutdown hooks, and `securityProfile` observers.
   - Never call `darkbloom()` / `antseed()` / `ShieldedWallet.shared` just to inspect whether something is running or to close it on tab switch.
3. **Isolate hover and streaming state:**
   - macOS gallery cards MUST keep `@State private var isHovered` **inside the card view** — never hoist `hoveredItem` onto the parent list/grid.
   - Windows/Linux React chat streaming MUST publish token chunks through `useSyncExternalStore` (`history.subscribeStreams` / `history.readStream`) rather than calling root `setChats(...)` per token.
4. **Memoize repeated evaluations & reuse heavy objects:**
   - Cache deterministic FFI snapshots (`CloudPrivacyTaxonomy`, `PrivacyFactMatrixView` payload cache) keyed by `Hashable` context.
   - Hoist `CIContext`, `NSCache` for QR bitmaps, and `Decimal.FormatStyle` as `static` constants.
   - Pool direct HTTPS HTTP clients (`!via_tor`); ALWAYS create fresh isolated SOCKS5 clients when `via_tor == true` so Tor circuit isolation is preserved.
   - Batch fan-out calls (e.g., `recommend_models_batch` + stateless fast paths in `taskmarket.rs`) instead of N sequential controller-lock reloads.
   - Gate polling timers (`NetworkTelemetry`, `DetailsView` memory monitor, `MenuPanel` `TimelineView`) on window/panel visibility so idle background cost stays near zero.
5. **Security & Consent Parity:**
   - Any wallet or paid inference activation flow MUST present `WalletTermsGateView` (never call `settings.acceptWalletTerms()` directly from a pane button).

---

## 4. LOC & Budget Discipline (`scripts/check_budgets.py`)

- Keep all code idiomatic and multi-line; never pack statements onto long lines or semicolon-cram `@State` properties.
- Place brand-new Rust unit/integration tests in external `tests/*.rs` files (do not bloat production `src/*.rs` files or relocate existing inline `#[cfg(test)]` blocks).
- Run `python3 scripts/check_budgets.py --report` before opening or rebasing any integration branch.
