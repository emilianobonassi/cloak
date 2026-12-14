# Zama Confidential Tokens (`Private → Zama`)

> **Status:** Dev-gated Sepolia preview (`#[cfg(feature = "dev-private-funds")]` in Rust, `#if CLOAK_DEV_PRIVATE_FUNDS` in Swift). Strictly excluded from shipped production `Cloak.app` and `libcloak_ffi.a` via `scripts/build_cloak_ffi.sh` and `scripts/verify_prod_exclusion.py`. Ethereum/Polygon Mainnet is compile-locked off (`CLOAK_ZAMA_MAINNET_AUDITED`).

## Product Promise & Honest Boundaries

**Hold and send confidential tokens. Keep control of your keys, approvals, and access permissions in Cloak.**

- **What stays confidential:** Token balances and confidential transfer amounts (via Zama FHEVM / ERC-7984).
- **What stays public onchain:** Sender/recipient addresses, wrapper contract addresses, transaction activity, and entry/exit conversion amounts (`Make confidential` / `Convert to public`).
- **Network & identity gate:** Live Zama traffic is permitted **only** under **All modes** (`SecurityProfile::PrivateCloud`, Strict Offline off, over Tor `socks5h://`/Unix socket when enabled or direct HTTPS) and **hard-blocked** under `LocalOnly`, Strict Offline Session, **and `Anon only` (`AnonCloud`)** even when Tor is running.
- **4-state custody honesty (Phases 2–3):** Private keys stay strictly in macOS Keychain (`ZamaWalletKeychain`, never entering `worker.mjs`) and sign in-memory inside Rust (`cloak-core::zama::signer`) only after Touch ID + live `PolicyEpochStore` + `ApprovalBindingV3` + cumulative multi-tx `maxFeeWei` cap + exact target contract & calldata selector/argument verification (`approve`, `setOperator`, and Zama ACL `delegateForUserDecryption` / `revokeDelegationForUserDecryption`). Watch-only addresses remain local-verify only; Keychain signers broadcast live Sepolia transactions, ERC-7984 `setOperator` grants/revocations, and on-chain Zama ACL delegated-viewer grants/revocations (`0xf0Ffdc93b7E186bC2f8CB3dAA75D86d1930A433D`) through Cloak's pinned host broker and reconcile live `eth_getTransactionReceipt` status into `Activity`. Client-side TFHE encryption uses a `brokerHttp`-bridged custom `fetch` adapter inside Seatbelt and fails closed (`fhe_sdk_not_installed`) until the optional pinned `@zama-fhe/sdk` runtime pack is installed.

## Architecture

1. **Shared Rust Core (`core/crates/cloak-core/src/zama/`, gated `dev-private-funds`):**
   - `policy.rs`: `ZAMA_MAINNET_AUDITED` compile-lock, `evaluate_zama_egress`, `socks5h://`/Unix socket enforcement (rejecting plain `socks5://`), SSRF + pinned per-role origin validation (`zama_chain_rpc`, `zama_fhe_rpc`, `zama_relayer`), and `x-zama-sdk-*` telemetry header blocking.
   - `registry.rs`: Reviewed `zama-ai/protocol-registry` snapshots (`TOKEN_WRAPPER_REGISTRY`: Sepolia `0x2f0750Bbb0A246059d80e94c454586a7F27a128e`, Mainnet `0xeb5015fF021DB115aCe010f23F55C2591059bBA0`; `ACL_HOST`: Sepolia `0xf0Ffdc93b7E186bC2f8CB3dAA75D86d1930A433D`, Mainnet `0xcA2E8f1F656CD25C01F05d0b243Ab1ecd4a8ffb6`) requiring live onchain `isValid == true`, plus 3-category Access & non-holder-revocable observer models (`Unknown` when unchecked).
   - `journal.rs`: `0600` `OwnerOnlyJournal` (zero decrypted balances on disk), two-phase unwrap recovery, live `reconcile_zama_operation_receipt` with immutable terminal guards, true two-phase `ApprovalBindingV3` (`prepare_zama_approval_review` -> `execute_verified_zama_action` against live `PolicyEpochStore` + real 32-byte `tx_hash`), batch proposal grouping (`batch_id` / `batch_label` / `dismiss_zama_proposal_batch`), and fail-closed onchain grant mutations without `tx_hash`.
   - `signer.rs`: Host-custody EIP-1559 transaction signing (`sign_zama_eip1559_tx`, enforcing `ApprovalBindingV3`, target contract & calldata verification for wrapper / exact ERC-20 `approve` / ERC-7984 `setOperator` / Zama ACL `delegateForUserDecryption` & `revokeDelegationForUserDecryption`, and cumulative `maxFeeWei` cap) and EIP-712 `UserDecryptRequestVerification` signing (`sign_zama_user_decrypt_eip712`, bounded `1..=30` days), reusing `EvmSecp256k1Signer` + `encode_signed_eip1559_tx` with `Zeroizing` key wipe.
   - `mcp.rs`: 4 dev-gated local-only MCP tools (`cloak_zama_status`, `cloak_zama_list_activity`, `cloak_zama_propose_payment` supporting single or `1..=16` contractor/recurring payment batches requiring a `VerifiedValid` wrapper and individual owner Touch ID signing per transfer, and `cloak_zama_read_balance_status` failing closed `403` without an explicit local owner grant).
2. **Self-Contained Sandboxed Worker (`wallet/zama-worker/src/worker.mjs`, optional pack `anon_funds_zama` built via `scripts/build_zama_runtime_pack.sh`):**
   - Single SHA-256-pinned file (zero unpinned relative imports, zero `node:fs`/`node:net` escape probes), `ZAMA_SDK_TELEMETRY=off`, RAM-only `VolatileMemoryStorage` wiped on `lock_session`/EOF/SIGTERM, zero private keys and zero relayer API keys inside the worker, spec-compliant Solidity dynamic-`bytes` ABI encoding + Zama ACL `prepare_delegated_decryption`, origin-pinned `createBrokerFetch` bridging `@zama-fhe/sdk` through `brokerHttp` inside Seatbelt, and fail-closed `fhe_sdk_not_installed` if `@zama-fhe/sdk` is absent.
3. **macOS Broker, Signer & UI (`app/Sources/CloakChat/ZamaWalletEngine.swift`, `app/Sources/RegentsCloak/Zama/`):**
   - DM-1 `sandbox-exec` zero-network/read-only worker, pinned per-role broker origins, host-only Keychain `x-api-key` injection for verified `zama_relayer` URLs, dedicated `ZamaWalletKeychain` for 1-click Sepolia signing, `CloakNoRedirectDelegate` `3xx` refusal, 12 MiB cap, live Tor socket check, live Sepolia RPC broadcast & receipt reconciliation, on-chain ERC-7984 `setOperator` and Zama ACL delegated-viewer Grant/Revoke flows, batch payment proposal review/dismiss UI, and **Assets · Access · Activity** workspace.

## Running Local Tests

```bash
# Node worker unit tests (telemetry, ABI dynamic-bytes encoding, fail-closed FHE, lock wipe)
node --test wallet/zama-worker/tests/worker.test.mjs

# Rust domain + FFI feature-gate tests
cargo test --manifest-path core/Cargo.toml -p cloak-core --features dev-private-funds --test zama_tests
cargo test --manifest-path core/Cargo.toml -p cloak-ffi --test zama_gate
cargo test --manifest-path core/Cargo.toml -p cloak-ffi --features dev-private-funds --test zama_gate
```
