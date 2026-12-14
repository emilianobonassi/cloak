# Cloak Cloud Linux Devbox Fleet

Offload heavy Rust (`core/`, `guest/`, `wallet/`, `windows/src-tauri`), Go (`handoff/`), and formal (`formal/`) development lanes to ephemeral Linux containers sharing one `sccache` + Cargo registry volume, keeping your local Mac free for 1–2 interactive macOS SwiftUI / MLX / signing lanes.

## Security Boundary

| Allowed in Cloud Devboxes | Strictly Local-Only (Mac Only) |
| --- | --- |
| Scoped GitHub fine-grained PAT (`feat/*` branches + Pull Requests only; protected `main` & `beta`) | macOS Keychain (`ProviderKeychain.*`, live provider API keys) |
| `GEMINI_API_KEY` or GCP Vertex AI ADC (with monthly budget alert) | Apple Developer ID certs, notarization credentials, Sparkle EdDSA private key |
| Synthetic test fixtures (`CLOAK_ALLOW_PLAINTEXT_KEYFILE=1`) | Self-custodial EVM/Zcash wallet seeds, `.cloakvault` files, `.env*` |

## Quick Start

```bash
# 1. Build the devbox image once on your Linux host (matches .github/workflows/linux-ci.yml)
docker build -f scripts/devbox/Dockerfile.cloak-devbox -t cloak-devbox:latest .

# 2. Spawn an isolated lane (interactive or one-shot)
export GH_TOKEN="<scoped-pat-for-feat-branches>"
export GEMINI_API_KEY="<gemini-key>"
./scripts/devbox/spawn-lane.sh feat-pearl-rust "Add M6 qualification tests"
```

## Local Mac Companion Tip (Shared `sccache` + `CARGO_TARGET_DIR`)

For the 1–2 SwiftUI / MLX lanes that remain on macOS, share a single Rust build cache across worktrees:

```bash
brew install sccache
export RUSTC_WRAPPER="$(which sccache)"
export SCCACHE_CACHE_SIZE="25G"
export CARGO_TARGET_DIR="$HOME/.cache/cloak-cargo-target"
export CARGO_INCREMENTAL=0
```
