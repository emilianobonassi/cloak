# Regents Cloak — Cross-Platform Design Guide (Apple macOS System Settings Craft)

**Applies to:** macOS (`app/Sources/RegentsCloak/`), Windows (`windows/src/`), and Linux (`windows/src/`).

**North Star:** Cloak should feel unmistakably like **Apple macOS System Settings** — calm, spacious, neutral, high-contrast typography, structured grouped rows, pure blue links, restrained accent color, and zero "AI-generated dashboard" badge clutter — even on Windows and Linux.

---

## 1. Visual Language & Layout Anatomy

### Surfaces & Grouping
- **Window & Canvas:** Clean dark charcoal / light system neutral background with generous padding (`18–20 pt` page inset, `16–20 pt` vertical rhythm between groups).
- **Grouped Cards (`AppleSettingsGroup` / `.cloakSettingsGroup`):**
  - Subtle translucent neutral fill (`Color.primary.opacity(0.04)` in dark mode / white card surface in light mode), `10 pt` continuous corner radius, faint `0.5–0.75 pt` hairline border (`Color.primary.opacity(0.08)`).
  - Inside a group, separate rows cleanly with inset `Divider()` lines — **never nest card-inside-card-inside-card**.
- **Section Headers:** Bold `13 pt` (`.subheadline.weight(.semibold)` / `.headline`) left-aligned above the grouped card, with optional muted `12 pt` secondary explanation underneath (like macOS Settings → *Notification Center*).
- **Labeled Rows (`AppleSettingsRow`):**
  - Left side: crisp `13 pt` primary title (`.callout` / `.body`), with optional `11–12 pt` muted `.secondary` subtitle directly beneath.
  - Right side: quiet right-aligned secondary value (`Apple M4 Max`, `48 GB`, `Local only`), native toggle switch, subtle popup control, disclosure chevron (`>`), or compact neutral push button (`Details…`, `Manage…`, `Add…`, `Open…`).
- **Full-Row External Links (`AppleExternalLinkRow`):**
  - Full-width grouped row with primary label on the left and a subtle trailing diagonal arrow (`arrow.up.right` / `↗`) on the right (matching macOS System Settings → *Get Support on Web ↗*).
  - Inline links inside explanatory/legal prose use pure system **blue** (`Color.accentColor`) with ellipsis where appropriate (`Learn more…`, `See details…`).
- **Modal Sheets:**
  - Centered title or leading bold title (`17–18 pt`), clean grouped info cards inside, muted legal/explanatory footer with blue links, and **one prominent blue CTA button** (`Done`, `Save`, `Approve`) at the bottom-right.

---

## 2. Strict Color Discipline (No Badge Soup)

Colored pill/tag clusters are an AI-generated UI smell. **Remove them by default.**

| Color Role | Allowed Usage | Forbidden Usage |
|---|---|---|
| **Neutral Primary / Secondary (~90% of UI)** | Surfaces, headers, row titles, right-aligned metadata values, quiet push buttons (`Details…`, `Manage…`), subtle dividers | — |
| **Blue (`Color.accentColor`)** | Clickable inline text links (`Learn more…`), active toggles/checkboxes, active sidebar/segmented tab, **one** primary action CTA per view/sheet | Decorative icons, non-interactive badges |
| **Green (Max 1–2 elements per page)** | Focal live-updated results/metrics (e.g., live flash on update), a single live readiness dot, or at most 1–2 primary positive CTAs | Header pills (`Literature & Conformational Science Only`), 5-pill runtime strips, static "Configured"/"Recommended" tags |
| **Orange** | Security, trust, legal, and non-ZK encryption notices ONLY (e.g., `"Rights interpretation: Not computed by Cloak"`, non-ZK lab key access) | Routine status metadata, chain IDs, generic info pills |
| **Red** | Blocking errors, destructive actions, failed Two-Way Disclosure / IP X-Ray checks ONLY | Mild cautions or unavailable states |

---

## 3. Single Global Network Security Control

- Cloak's **global Security Profile** (**Local**, **Tor**, **Allow All**) is the **only** place a user configures network security.
- **Hard Rule:** Individual apps, Work tabs, and inspectors MUST NEVER ship their own competing network security dropdowns (e.g., `Local-only / Research Network / Publish / Financial / Legal`) or redundant transport toggles.
- Every app reads `settings.effectiveSecurityProfile` + `settings.offlineSessionEnforced` directly. If a capability is paused by the global mode, show one calm plain-English line (and optional blue link to global Settings).

---

## 4. Cloak UI Element Labeling Scheme & "Agent Details"

Non-technical humans should never see internal evidence grades (`Source-observed (Read-Only)`), raw chain IDs (`Chain 8453`), protocol fail-closed states (`Envelope Unverified · Fail-Closed`), raw `0x...` addresses, or MCP tool names cluttering primary screens. Yet power users and coding agents need exact, copyable references to discuss and automate every surface.

### Standard Element Naming Scheme
Every annotated UI element has two identifiers:
1. **Element ID (`<domain>.<surface>.<item>`):** Stable, lowercase dot-separated ID used in docs, Bug/BreakUI reports, accessibility identifiers, and agent prompts:
   - Examples: `bio.header`, `bio.explore.runtime`, `bio.explore.studio`, `bio.explore.study`, `bio.research.workbench`, `bio.research.claim`, `bio.labs.airlock`, `bio.labs.room`, `bio.labs.file`, `bio.funding.launchpad`, `bio.funding.ip`, `notebooks.workspace`, `notebooks.hub`.
2. **Element Tier (5 standard tiers):**
   - `Surface` — Top-level page or tab (e.g. `bio.labs`)
   - `Group` — Apple Settings grouped section/card (e.g. `bio.labs.room`)
   - `Row` — Single labeled row or list item inside a group (e.g. `bio.labs.file`)
   - `Action` — Primary/secondary button, link, or sheet trigger (e.g. `bio.labs.upload`)
   - `Notice` — Security, trust, or legal callout (e.g. `bio.labs.rights`)

### Behavior (`Settings → Advanced → Show Agent Tooltips`)
- **Default: `OFF` (`AppSettings.showAgentTooltips = false`).** Zero visual clutter on screen.
- **When `ON`:** Hovering over any annotated element (`View.cloakAgentDetails(_:settings:)`) reveals a small, unobtrusive **bottom-left icon** (`cpu` / info glyph).
- **On Click:** Opens the Apple Settings-style **Agent Details** modal displaying:
  - Element ID & Tier (`bio.labs.room · Group`)
  - Structured key-value rows (Evidence Grade, Chain ID, Contract Address, Encryption/Envelope State, Safety Boundary)
  - Copyable MCP tool names (`cloak_mol_get_lab`, `cloak_mol_list_files`, etc.)
  - **100% selectable text**, a **"Copy for Agent"** button (copies clean structured Markdown/JSON), and a single blue **"Done"** button.

---

## 5. Windows & Linux Tauri Parity Tokens

When porting or styling `windows/src/` (React + CSS), replicate the exact macOS System Settings hierarchy:
- **Font Stack:** `-apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI Variable", "Inter", system-ui, sans-serif` (tabular numbers via `font-variant-numeric: tabular-nums`).
- **Grouped Surface:** `background: rgba(255, 255, 255, 0.045)` (dark) / `#ffffff` (light); `border: 1px solid rgba(255, 255, 255, 0.08)`; `border-radius: 10px`; inner row hairline `border-top: 1px solid rgba(255, 255, 255, 0.06)`.
- **Link Blue:** `#0A84FF` (dark) / `#007AFF` (light).
- **Security Orange:** `#FF9F0A` (dark) / `#FF9500` (light).
- **Sparing Live Green (1–2 max/page):** `#30D158` (dark) / `#34C759` (light).
- **Agent Details Hover Trigger:** Mirrors macOS `Show Agent Tooltips` setting in `Advanced` — bottom-left `22×22 px` subtle translucent button visible on hover, opening the identical copyable Agent Details dialog.
