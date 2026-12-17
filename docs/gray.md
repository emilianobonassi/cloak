# MegaETH Gray.ai

MegaETH Gray.ai (`gray.ai` / `api.gray.ai`) is integrated into Cloak across both
**Cloud** (inference buyer) and **Work** (inference supplier) on macOS, Windows,
and Linux, backed by shared Rust core/door logic (`core/crates/cloak-core/src/gray.rs`,
`core/crates/cloak-door/src/providers/gray.rs`).

> **Current status (0.11.6):** Shipped end-to-end across native Chat, Cloak
> Incognito (`127.0.0.1:8742/v1`), Cloud settings, Work supplier pre-flight
> validator, and 4 local-only read-only MCP tools (`cloak_gray_*`).

## Trust Boundary & Privacy Disclosures

- **Intel TDX gateway:** Requests pass through Gray's zero-retention Intel TDX
  confidential VM gateway, which strips your account, API key, and source IP
  before forwarding to upstream model hosts.
- **Serving hosts see plaintext:** Upstream model hosts still receive prompt
  plaintext under their own terms (confidential GPU enclaves are not live yet).
  Keep **Trusted hosts only** enabled to restrict routing to TLS-verified
  official vendors and verified AWS Bedrock endpoints, and keep Cloak Privacy
  Shield active.
- **Receipt verification:** Response header `x-receipt-id` is recorded as
  received and unverified by Cloak. Verify receipts independently within 30 days
  using open-source `gray-lane-verify` (`v1.17.0`, Node 22+) downloaded from
  `releases.gray.ai`.
- **Decoupled Tor routing:** Gray.ai's `gray_via_tor` toggle is independent of
  Private Funds' mandatory Tor policy. When enabled, Gray.ai routes strictly
  through Cloak's loopback/Unix Tor SOCKS5 proxy (remote DNS) and blocks
  requests while Tor is stopped rather than falling back to direct HTTPS.
- **Security profile:** Requires **Cloud allowed** (`privateCloud`). Disabled
  under **Local only**, **Anon only**, and **Offline Session**.

## Settlement & Supplier Economics

| Item | Detail |
| --- | --- |
| **Unit of account** | `1 gCREDIT = $1.00 USD` on MegaETH Mainnet (chain `4326`) |
| **Contracts** | `USDm`: `0xfafddbb3fc7688494971a79cc65dca3ef82079e7`; `gCREDIT`: `0x2157b9e097dabfb8bb0978c5ae9c81bcfe8b4265` |
| **Funding** | Deposit `USDm` on MegaETH or `USDC` on Base (instant), ETH/BSC stablecoins, or cards |
| **Buyer fee** | Direct API suppliers keep 100% of their set price; Gray adds 5% to buyers (`max supplier = floor(buyer / 1.05)`) |
| **Withdrawals & holdback** | Earnings accrue in `gCREDIT` on MegaETH; withdrawals are not open yet. Holdback is 25% for 14 days (new) → 10% for 7 days (30 days clean) on Direct API, or 5% for 7 days on BYOC CVM. Automated check spend is capped at `max($10/day, 1% of 24h earnings)` |

## Production Domains & Endpoints

- `https://api.gray.ai` — OpenAI-compatible gateway (`/v1/models`,
  `/v1/chat/completions`, `/v1/responses`, `/v1/key`), Anthropic Messages
  (`/v1/messages`), and Gemini (`/v1beta`).
- `https://gray.ai` — Console, documentation, public live catalog
  (`/api/v1/catalog`), and incident feed (`/api/v1/incidents`).
- `https://releases.gray.ai` — `gray-lane-verify` standalone receipt verifier
  (`lane-verify/1.17.0/gray-lane-verify-1.17.0.mjs`).
- **AWS Bedrock BYOK (Work validator / optional probe):**
  `https://bedrock-runtime.{region}.amazonaws.com` (derived from an AWS Bedrock
  application inference profile ARN; Standard v2.9 enforces port 443, public CA
  TLS, and zero 3xx redirects).

API keys (`gray_key_...`) stay in the OS keychain/keyring (macOS Keychain,
Windows DPAPI, or Linux Secret Service). Optional provider probe keys are held
only in memory for the active probe and cleared when leaving the view or
downgrading posture.

## Local-Only MCP Tools (`cloak_gray_*`)

All 4 tools are registered in `app_platform.rs` and `reference/mcp-authz-matrix.v1.json`
as **read-only** and **local-only** (`remoteAllowedByDefault: false`):

1. `cloak_gray_describe` — Posture, trust boundary, settlement, and supplier economics disclosures.
2. `cloak_gray_catalog_status` — Side-effect-free read of the cached local catalog snapshot, incidents, and optional 64-hex `provider_ref` / `supplier_ref` self-route matches (never triggers network or disk writes).
3. `cloak_gray_validate_provider_endpoint` — Offline Direct API Provider Standard v2.9 pre-flight validator (blocks credential inputs).
4. `cloak_gray_agent_route_plan` — Secret-free Cloak Incognito (`127.0.0.1:<port>/v1`), `x-gray-routing`, and `gray-lane-verify` recipes.
