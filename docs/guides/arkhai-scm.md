# Arkhai Simple Compute Market (SCM) in Regents Cloak

Rent dedicated, fixed-term GPUs through **Arkhai Simple Compute Market (SCM)** and **Alkahest** conditional USDC escrow — with local offer comparison, hardware verification, bounded escrow caps, and Touch ID–gated agent tools.

## Modes & Supported Networks

Open **Work → Arkhai SCM** on macOS, Windows, or Linux.

1. **Simulation (Default, no funds):** Run the full five-step Alkahest lifecycle (Demand → Escrow → Verify → Fulfilled → Settled/Reclaimed) locally on your device without moving funds.
2. **Live On-Chain (Direct HTTPS · Private Cloud):**
   - **Ethereum Mainnet (Chain 1 · Default):** Pinned to Arkhai's verified `ERC20EscrowObligation` (`0xB2c808911E84E80156101983897Da7c80e13cB47`) and Ethereum USDC (`0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48`). Uses `reclaimExpired(bytes32)` for post-deadline reclaim.
   - **Base Sepolia (Chain 84532 · Testnet):** Pinned to Arkhai's verified Base Sepolia `ERC20EscrowObligation` (`0x235E4D9d329460fEE53A45cC6b14109bC74818AA`) and Base Sepolia USDC (`0x036CbD53842c5426634e7929541eC2318f3dCF7e`). Uses `reclaim(bytes32)` for post-deadline reclaim.
   - **Base Mainnet (Chain 8453 · Read-Only):** Base Mainnet USDC (`0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913`) is supported for balance checks; live Alkahest escrow stays unavailable on Base Mainnet until Arkhai publishes audited Base Mainnet contracts.

## Privacy & Regular Internet First

- Live Alkahest RPC calls and SCM Registry fetches currently use **regular internet (direct HTTPS)** in **Private Cloud** mode, with DNS-pinned public IP verification and no proxy override.
- **Local only**, **Offline Session**, and **Anon only** block live direct-HTTPS Arkhai requests so Tor-only sessions never send clearnet traffic. Tor routing is planned next.

## Two-Step Escrow & Reclaim Safety

1. **Dedicated Arkhai Wallet:** Arkhai uses its own isolated **Arkhai Wallet** (created in one click inside **Work → Arkhai SCM** and backed up inside your encrypted Cloak `.cloakvault`), kept completely separate from Venice, Base, Surplus, and Taskmarket wallets. Private keys are never shared with agents.
2. **Step 1 · Confirm Compute Terms (Zero Funds):** Locks the demand specification and cryptographic digest.
3. **Step 2 · Lock Escrow (Owner Verification):** Requires Touch ID (macOS), Windows Hello (Windows), or Polkit (Linux). Cloak verifies chain ID, real-time gas cost, and USDC balance, signs a **bounded** exact-cap `USDC.approve` only when needed (never unlimited), encodes ABI-valid `TrustedOracleArbiter.DemandData` with your wallet as self-oracle, calls `ERC20EscrowObligation.doObligation` with a mandatory non-zero reclaim deadline, and stores the `EscrowMade` UID locally.
4. **Hardware Verification & Reclaim:** Paste `nvidia-smi --query-gpu=name,memory.total,ecc.mode.current --format=csv,noheader` output to verify delivered GPU model, count, VRAM, and ECC. Live mode supports **on-chain escrow lock and 100% post-deadline reclaim** (`reclaimExpired` on Ethereum Mainnet, `reclaim` on Base Sepolia); automated on-chain arbiter release (`arbitrate` / `confirm`) is planned next.

## Live Registry & Coding Agents (6 MCP Tools)

- Open **Market → Arkhai SCM Inventory → Connect Live Registry**, which defaults to `https://registry.arkhai.io` (or enter any HTTPS SCM Registry URL plus an optional session-only read API key that is never saved or shared in cache), and select **Fetch Listings**.
- Every response is size-capped (256 KiB), filtered for prompt injections and leaked secrets, cached in memory for 60 seconds for public listings, and fed into **Local LLM Comparison**.
- Local coding agents (Claude Code, Codex, OpenCode, Hermes) can use Cloak's local Context MCP server (`http://127.0.0.1:8742/v1/context/mcp`) with 6 Permission Center–gated tools:
  - `cloak_arkhai_fetch_live_listings` (reads the owner-configured registry URL only; local MCP only, Private Cloud only)
  - `cloak_arkhai_compare_quotes`
  - `cloak_arkhai_route_intent`
  - `cloak_arkhai_verify_hardware`
  - `cloak_arkhai_deal_status`
  - `cloak_arkhai_propose_deal` (queues a human-approval proposal — agents can never lock escrow or move funds autonomously)
