# Tacit V2 STARFISH, Swarm Node (`Prove`), and ERC-8810 PQ Recovery (Dev-Preview)

## Compile-Time Release Exclusion Gate

All Tacit, STARFISH V2, Swarm Node, and ERC-8810 preview surfaces are strictly compile-time gated and compiled **out** of release builds:

- **Rust crates (`cloak-core`, `cloak-door`, `cloak-ffi`):** `--features dev-private-funds`
- **macOS Swift (`RegentsCloak`, `CloakChat`, `CloakDoor`):** `-Xswiftc -DCLOAK_DEV_PRIVATE_FUNDS`
- **Build scripts:**
  - `./app/build.sh dev <Letter>` enables `-DCLOAK_DEV_PRIVATE_FUNDS` and calls `./scripts/build_cloak_ffi.sh release --dev-private-funds`.
  - Release builds omit both flags, and `scripts/build_cloak_ffi.sh` + `scripts/verify_prod_exclusion.py` verify that zero `starfish`/`tacit`/`aztec`/`dev_private_funds` symbols or strings exist in release Mach-O binaries or static libraries.
- **No runtime env-var unlock:** Release binaries have no environment variable or hidden toggle that reveals Tacit/STARFISH or Private Funds dev previews.

## Verified Mainnet Contracts (STARFISH V2 & ERC-8810)

| Contract | Ethereum Mainnet Address | Role |
|---|---|---|
| `TacitBlocksV2` | `0x0000000000000c9e1d42cbd694a1dd3715e22d83` | Yield-bearing 4-asset (`ETH`/`TAC`/`DAI`/`wstETH`) dual-leg pool |
| `TacitSeatsV2` | `0x000000000001d9435df37952cec1fa0745303698` | `1,000 TAC`/seat relayer seat staking (`10 min` exclusive window) |
| `TacitV2Boxes` | `0x000000000000405778dce503380cfc52cd3b4116` | Single-use `CREATE2` EIP-712 deposit boxes (never reuse) |
| `TacitV2Zap` | `0x0000000000002b78a4b9cdfc4578cd47576b6d16` | Permit2 + 1-tx `ETH -> wstETH` double-yield shield |
| `ZirenBlockVerifier` | `0x000000000001a487b4bf52ac31f5f678f6375644` | Leg 0 entry (WHIR over KoalaBear + 30-round Poseidon2) |
| `Ziren Verifier` | `0x00000000000142412d89f92d9bb215f96cf8741d` | Hash-based STARK verifier (`3-tx` settlement) |
| `SP1BlockVerifier` | `0x0000000000014948b52365a4bf3456aa6cd4a5a1` | Leg 1 entry (Groth16 BN254; 7-day one-way drop timelock) |
| `SP1 Verifier` | `0x0000000000018f42cc24fb231a34e79ab7a88ff4` | Keyed by 283-contribution Praxis ceremony |
| `TacitV2Hasher` | `0x000000000001ff6d6228b14c7120565e801fbc0e` | On-chain Poseidon2 for trustless 30-day exodus |
| `PQRecoveryRegistry` | `0x0000000000002128fD14004c9f5EA831e93f2022` | ERC-8810 ML-DSA-44 backup registry (Ethereum, Base, Arbitrum, OP) |

## Honesty & Security Invariants

1. **Quantum posture (`docs/QUANTUM-STATUS.md`):**
   > V2 block proofs on the Ziren leg are hash-based, with no known quantum attack. Their parameters are chosen for a stated target under named assumptions, and a complete quantum security proof does not exist yet. Note memos are hybrid ML-KEM-768 and secp256k1, so reading one takes breaking both.
   Cloak never claims "proven post-quantum", "NIST security category", or "128 quantum bits", and notes that ECDSA exit accounts and reused deposit boxes are outside PQ scope.
2. **Offline Archive Verifier:** Checks canonical JSON shape, `SHA-256("tacit-v2-list" || tag || count_be64 || bytes)` commitments, state-chain continuity, and `u128` migration totals completely offline. It explicitly does **not** verify SP1 or Ziren ZK proofs.
3. **Swarm Node (`tacit.finance/prove/`) & QoS Safety:**
   - Local `tacit-prover` (`127.0.0.1:47815/health`) is probed strictly on demand (never polled at launch).
   - Native `CREATE2` vanity salt mining runs off the main thread in bounded Rust batches (`<= 500,000` iterations) and enforces `ServingQoS` (auto-pauses on battery, Low Power Mode, high thermal state, quiet hours, or `Offline Session`).
   - BLS12-381 Phase-1 ceremony requires `>= 22 GB` free disk, `>= 4` CPU cores, pinned `darwin-arm64` SHA-256 verification (`773f9513be4d195e31d1ff07ced00a7c4e83d3142c5240469be1f26f956dc626`), explicit opt-in acknowledging raw HTTP coordinator transport (`http://136.36.139.116:18518` authenticated by its pinned Ed25519 key), and releases its `IOPMAssertion` wake lock on any teardown.
4. **Unified Lifecycle Teardown (`PrivateFundsLifecycle`):**
   - All Private Funds rails (EVM RAILGUN + Privacy Pools v2, Zcash Orchard, dev-gated Tacit/STARFISH, and future Multi-Chain / Aztec adapters) register with `PrivateFundsLifecycle`.
   - Window close/hide/miniaturize, Mac sleep, display sleep, sphere/rail change, security profile change, project profile switch, offline enforcement, emergency lockdown, and app quit all increment `sessionGeneration`, wipe volatile Tacit state, stop mining/polling, release wake locks, and clear Cloak-owned clipboard secrets.
5. **Cloak Door MCP (`cloak_tacit_review`):**
   - Compiled only under `dev-private-funds` / `CLOAK_DEV_PRIVATE_FUNDS`, local-only (blocked on Remote MCP Bridge leases), requires `write_drafts` permission, and strictly refuses folder-scoped grants (Private Inbox only). Zero wallet or key access.
6. **Multi-Chain Wallet Handoff (Workstream A):**
   - Live signing, shielded STARFISH deposits/sends/exits (`tacit-wallet-v2`), 1-click Keychain ML-DSA-44 registration, and `127.0.0.1:8742/v1/wallet/*` agent execution bind cleanly once the dedicated multi-chain wallet (`EVM + Bitcoin + Solana + Zcash`) registers its adapter with `PrivateFundsLifecycle`.
