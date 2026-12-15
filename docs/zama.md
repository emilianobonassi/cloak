# Zama Confidential Tokens (`Private → Zama`)

> **Status:** Dev-gated Sepolia preview (`#[cfg(feature = "dev-private-funds")]` in Rust, `#if CLOAK_DEV_PRIVATE_FUNDS` in Swift). Strictly excluded from shipped production `Cloak.app` and `libcloak_ffi.a` via `scripts/build_cloak_ffi.sh` and `scripts/verify_prod_exclusion.py`. Ethereum/Polygon Mainnet is compile-locked off (`CLOAK_ZAMA_MAINNET_AUDITED`).

## Product Promise & Honest Boundaries

**Hold and send confidential tokens. Keep control of your keys, approvals, and access permissions in Cloak.**

- **What stays confidential:** Token balances and confidential transfer amounts (via Zama FHEVM / ERC-7984).
- **What stays public onchain:** Sender/recipient addresses, wrapper contract addresses, transaction activity, and entry/exit conversion amounts (`Make confidential` / `Convert to public`).
- **Network & identity gate:** Live Zama traffic is permitted **only** under **All modes** (`SecurityProfile::PrivateCloud`, Strict Offline off, over Tor `socks5h://`/Unix socket when enabled or direct HTTPS) and **hard-blocked** under `LocalOnly`, Strict Offline Session, **and `Anon only` (`AnonCloud`)** even when Tor is running.
- **4-state custody honesty:** Cloak prepares transactions, checks official registry validity, and mints/verifies `ApprovalBindingV3` locally with Touch ID; live Sepolia onchain signing/broadcast and onchain ERC-7984 operator grants/revocations stay blocked until a funded Cloak EVM signer is linked (never recording `Submitted`, `Complete`, or `Revoked` without a real 32-byte `tx_hash`).

## Architecture

1. **Shared Rust Core (`core/crates/cloak-core/src/zama/`, gated `dev-private-funds`):**
   - `policy.rs`: `ZAMA_MAINNET_AUDITED` compile-lock, `evaluate_zama_egress`, `socks5h://`/Unix socket enforcement (rejecting plain `socks5://`), SSRF + pinned per-role origin validation (`zama_chain_rpc`, `zama_fhe_rpc`, `zama_relayer`), and `x-zama-sdk-*` telemetry header blocking.
   - `registry.rs`: Reviewed `zama-ai/protocol-registry` snapshots (`Sepolia 0x2f0750Bbb0A246059d80e94c454586a7F27a128e`, `Mainnet 0xeb5015fF021DB115aCe010f23F55C2591059bBA0`) requiring live onchain `isValid == true`, plus 3-category Access & non-holder-revocable observer models (`Unknown` when unchecked).
   - `journal.rs`: `0600` `OwnerOnlyJournal` (zero decrypted balances on disk), two-phase unwrap recovery, true two-phase `ApprovalBindingV3` (`prepare_zama_approval_review` -> `execute_verified_zama_action` against live `PolicyEpochStore` + real 32-byte `tx_hash`), and blocking onchain grant mutations without a real `tx_hash`.
   - `mcp.rs`: 4 dev-gated local-only MCP tools (`cloak_zama_status`, `cloak_zama_list_activity`, `cloak_zama_propose_payment` requiring a `VerifiedValid` wrapper, and `cloak_zama_read_balance_status` returning `403` without an explicit local owner grant).
2. **Self-Contained Sandboxed Worker (`wallet/zama-worker/src/worker.mjs`, optional pack `anon_funds_zama`):**
   - Single SHA-256-pinned file (zero unpinned relative imports, zero `node:fs`/`node:net` escape probes), `ZAMA_SDK_TELEMETRY=off`, RAM-only `VolatileMemoryStorage` wiped on `lock_session`/EOF/SIGTERM, zero private keys and zero relayer API keys inside the worker, spec-compliant Solidity dynamic-`bytes` ABI encoding, and returning `fhe_sdk_not_installed` if `@zama-fhe/sdk` is absent.
3. **macOS Broker & UI (`app/Sources/CloakChat/ZamaWalletEngine.swift`, `app/Sources/RegentsCloak/Zama/`):**
   - DM-1 `sandbox-exec` zero-network/read-only worker, pinned per-role broker origins, host-only Keychain `x-api-key` injection for verified `zama_relayer` URLs, `CloakNoRedirectDelegate` `3xx` refusal, 12 MiB cap, live Tor socket check, and **Assets · Access · Activity** workspace.

## Running Local Tests

```bash
# Node worker unit tests (telemetry, ABI dynamic-bytes encoding, blocked missing FHE SDK, lock wipe)
node --test wallet/zama-worker/tests/worker.test.mjs

# Rust domain + FFI feature-gate tests
cargo test --manifest-path core/Cargo.toml -p cloak-core --features dev-private-funds --test zama_tests
cargo test --manifest-path core/Cargo.toml -p cloak-ffi --test zama_gate
cargo test --manifest-path core/Cargo.toml -p cloak-ffi --features dev-private-funds --test zama_gate
```
