# Aztec Private Rail (Testnet & Sandbox)

## Release Boundary & Mainnet Compile Lock

Aztec Private (**Testnet Alpha** and **Local Sandbox**) ships in public Private Funds on macOS with strict custody, sandbox, and Mainnet safety gates:

- **Public macOS UI & Engine (`RegentsCloak` & `CloakChat`):** Compiled into Stable and Beta `Cloak.app` for **Testnet Alpha**, **Local Sandbox**, and native **`zk.money`** (`aztec-labs-eng/zkmoney-public` `prod-v6` / Oxide `dab3d38be`) read-only handle lookup (`yourname.zk.money` via L1 `NameRegistry` + `AccountMetadataRegistry` over Tor), CBOR paylink/payment-request inspection & v3 request generation, DAI/USDC/USDT → Private DAI funding quotes (`< $2,500` early-launch guidance, `$5,000` policy limit), and live Oxide AWS Nitro Enclave `TeeRegistry.PCR0_HASH()` verification (`AztecWalletEngine.swift`, `AztecZkMoney.swift`, `AztecWallet.swift`, `AztecWalletView.swift`, `PrivateFundsLifecycle.swift`, `SettingsChrome.swift`, `ShieldedWalletView.swift`).
- **Runtime pack staging (`app/manifest.py`, `app/build.sh`, `app/release.sh`):** Optional `anon_funds_aztec` pack (`cloak-aztec-helper`, Apple Silicon `bb`, BN254 CRS) is staged and notarized outside `Cloak.app` and pinned by SHA-256 into `Contents/Resources/manifest.json` so users can install over Tor on demand.
- **Mainnet compile lock (`CloakChat` & `cloak-aztec-helper`):** `#if CLOAK_AZTEC_MAINNET_AUDITED` (`false` in Stable/Beta) and Rust `option_env!("CLOAK_AZTEC_MAINNET_AUDITED")` — zero runtime environment-variable unlock.
- **Release bundle exclusion verification:**
  - `scripts/verify_prod_exclusion.py` rejects any shipped `Cloak.app` bundle containing `cloak-aztec-helper`, `bb`, `bn254_g1.dat`, `anon_funds_aztec`, `@aztec-labs`, `@aztec-foundation`, `barretenberg`, `aztec-pxe`, `cloak_aztec_mainnet_audited`, `.wasm`, `.zkey`, `node`/`bun`/`deno`, or `cloak-wallet-testchain`.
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
  - Blocks all network requests when `SecurityProfile == .localOnly` or `offlineSessionEnforced == true`.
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
4. **BN254 & Public L1 Token Boundary:**
   - Displays a persistent BN254 advisory (Aztec UltraHonk uses BN254; keep shielded balances modest).
   - Non-shielded public L1 ecosystem tokens remain outside Private Funds.

## Revolut / zkTLS -> Private Aztec Desktop & Mobile Handoff (Dev Preview Stub)

> **Dev-only unverified preview stub:** Disabled in production macOS builds (`DEBUG || CLOAK_DEV_PRIVATE_FUNDS` only; `revolutRailEnabled` is `false` in production and whenever offline) and disabled on Windows/Linux (`501 aztec_pack_pending`) until the runtime pack, desktop cryptographic zkTLS verifier, and live Aztec PXE settlement ship. Desktop validates SHA-256 commitment binding, public signals, anti-replay nullifiers, and `ApprovalBindingV3` only — it does **not** cryptographically verify raw zkTLS proof bytes yet, and local approval records `approved_preview_stub` with no synthetic `noteCommitment` or `txHash`.

- **Minimal-info QR / URI pointer:** `regentsmobile://aztec-handoff?v=1&sessionId=<uuid>&action=<fund|claim|status>&network=<aztec-sandbox|aztec-testnet>&fp=<16-hex>&expiresAt=<rfc3339>` (also accepts `https://regents.sh/mobile/aztec-handoff?...`, `cloak://aztec-handoff?...`, and JSON `{"v":1,"type":"aztec_handoff",...}`). Requires a paired, non-zero 16-hex desktop fingerprint and rejects embedded credentials, ports, and fragments. Zero banking credentials, IBANs, cookies, or amounts are placed in the QR.
- **HMAC-signed PhoneCompanion routes (`/v1/wallets/aztec/...`):** `GET/POST /v1/wallets/aztec/handoffs`, `GET /v1/wallets/aztec/handoffs/{sessionId}`, and `POST /v1/wallets/aztec/handoffs/{sessionId}/proof`. Paired authentication and mesh-lock checks run before body reads or UUID routing; the 256 KiB HTTP body cap covers the JSON envelope and base64 payload (~192 KiB raw decoded bytes). Commitments and nullifiers use `sha256:<64-lower-hex>`, nullifiers are isolated per network and never FIFO-evicted, and bank-PII / HTML / secret payloads are blocked.
- **Biometric co-sign (`ApprovalBindingV3`):** Proof submissions require a live desktop `PolicySnapshot` (`policyEpoch > 0` and authoritative Rust JCS `postureHash`) and enqueue `aztec_zktls_fund` (`stage: "claimOrFund"`) or `aztec_zktls_claim` (`stage: "execute"`) approvals with `aztecZkTlsMetadata` and canonical `artifactOrArgsSha256` before committing the session or nullifier. Testnet handoffs enforce live desktop Tor routing, `aztec-sandbox` stays loopback (`torRouted: false` when Tor is inactive), and Mainnet remains locked off until security audit completes.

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
