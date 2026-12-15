# Aztec Private Rail (Dev-Preview)

## Compile-Time Release Exclusion Gate

All Aztec Private UI and mainnet activation paths are strictly compile-time gated and compiled **out** of production releases:

- **macOS Swift UI (`RegentsCloak`):** `#if DEBUG || CLOAK_SHIELDED_WALLET_DEV` (`AztecWallet.swift`, `AztecWalletView.swift`, `PrivateFundsLifecycle.swift`, `SettingsChrome.swift`, `ShieldedWalletView.swift`).
- **Mainnet compile lock (`CloakChat` & `cloak-aztec-helper`):** `#if CLOAK_AZTEC_MAINNET_AUDITED` (`false` in Alpha/Beta) and Rust `option_env!("CLOAK_AZTEC_MAINNET_AUDITED")` — zero runtime environment-variable unlock.
- **Release verification:**
  - `scripts/verify_prod_exclusion.py` rejects any shipped `Cloak.app` bundle containing `cloak-aztec-helper`, `bb`, `bn254_g1.dat`, `anon_funds_aztec`, `@aztec-*`, `barretenberg`, or `aztec-pxe`.
  - `scripts/build_cloak_ffi.sh` blocks `Aztec` symbols from release `libcloak_ffi.a`.

## External Helper & Sandbox Boundary

Aztec custody and proving live in a separate Rust workspace (`cloak-aztec-helper`, distributed on demand as the SHA-256-verified `anon_funds_aztec` runtime pack) rather than inside Cloak's core Rust/Swift crates:

- **DM-1 macOS Seatbelt (`AztecTransport.sandboxed`):**
  - Verifies exact binary SHA-256 before launch.
  - Creates owner-only (`0o700`) data and `tmp` directories and resolves canonical paths via `Darwin.realpath()` before generating Seatbelt `(subpath ...)` rules.
  - Enforces `(deny network*)` and `(deny file-write*)` except `/dev/null` and the active network's data directory.
  - Communicates over line-delimited stdio JSON-RPC v1 (`schemaVersion: 1`) with 64 KiB `Darwin.poll`/`Darwin.read` + `Darwin.memset_s` buffer zeroization and `SIGTERM` + 250 ms `SIGKILL` teardown on lock/cancel/quit.
- **Host-Brokered Networking (`AztecBrokerPolicy` & `AztecBrokerHTTP`):**
  - All external HTTP/RPC traffic is brokered by Cloak over an isolated per-wallet Tor circuit (`SingleFlightTorLauncher`) with session-level `CloakNoRedirectDelegate.shared`, `URLSession.cloakBoundedData(for:maxBytes: 12 MiB)`, and explicit `300...399` `redirect_blocked` refusal (loopback `.sandbox` sessions additionally set `connectionProxyDictionary = [:]`).
  - Blocks all network actions when `SecurityProfile == .localOnly` or `offlineSessionEnforced == true`.
  - Blocks canonical and non-canonical IPv4/IPv6/DNS SSRF targets (loopback HTTP `http://127.0.0.1` permitted strictly on `.sandbox` when online).
  - Enforces allowlisted broker roles (`aztec_sync`, `aztec_submit`, `aztec_fpc`, `aztec_l1_read`, `aztec_l1_submit`), HTTP methods (`GET`/`POST`), and active `opId` binding.

## Custody, Privacy & Honesty Invariants

1. **Isolated Keychain & SQLCipher 4.6.1 Custody:**
   - Separate Keychain service namespace (`sh.regents.cloak.aztec-wallet.<network>`), isolated from EVM and Zcash vaults.
   - `cloak-aztec-helper` encrypts local custody state with mandatory SQLCipher 4.6.1 and rejects plaintext SQLite files.
2. **Portable Encrypted Backups (`.cloakaztec` v1):**
   - Sealed with `PBKDF2-HMAC-SHA512` (600,000 iterations, `>= 12`-char passphrase), `ChaCha20-Poly1305` with canonical metadata AAD, and `HMAC-SHA256` integrity MAC.
   - Restoring a backup verifies target network match before touching Keychain/DB and always opens in spend-locked `reconciling` status until an L1 `MessageSent` `0..20` gap-limit scan completes.
3. **Transfer Privacy & Touch ID Review:**
   - Single-use `cloak-aztec-pay:v1:` receive URIs carry payer-scoped tagging secrets (copied with 30 s sensitive clipboard auto-clear and `.privacySensitive()`).
   - Untrusted payment memos are sanitized of ASCII controls / BiDi overrides and rendered via `Text(verbatim:)`.
   - Fee rail defaults to `private_fpc`; `native_fee_juice` and public `non_interactive_handshake()` require explicit opt-in toggles and a *"Who can see this?"* review sheet before Touch ID (`OwnerAuth`, `bypassGrace: true`) and per-session HMAC-SHA256 `v1:` approval signing.
   - Unloads loaded local LLM models (`beforeProving`) before proving to preserve macOS unified memory headroom.
4. **BN254 & Public L1 `Olla` Boundary:**
   - Displays a persistent BN254 advisory (Aztec UltraHonk uses BN254; keep shielded balances modest).
   - Public L1 `Olla` is strictly excluded from Private Funds.

## Local Dev Preview (`DEBUG` Builds)

In `DEBUG` builds without a manifest-installed `anon_funds_aztec` pack, point Cloak at a locally built `cloak-aztec-helper` binary pinned by exact SHA-256:

```sh
HELPER_BIN="/path/to/cloak-aztec-helper"
export CLOAK_AZTEC_HELPER_BIN="$HELPER_BIN"
export CLOAK_AZTEC_HELPER_SHA256="$(shasum -a 256 "$HELPER_BIN" | awk '{print $1}')"
```

Run tests (once granted a build slot):

```sh
swift test --package-path app --jobs 2 --filter AztecWalletTests
```
