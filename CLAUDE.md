# Regents Cloak

Read and follow [AGENTS.md](AGENTS.md) before making any changes.

Quick gate checklist before pushing to `origin/main`:
- `bash scripts/prepush_fast.sh origin/main` (fast `< 4s` zero-lock local gate: diff check, budgets, capability manifest, contracts, release readiness, static Cloak guards, Swift PROD+DEV parse, and Rust fmt/syntax check)
- `python3 scripts/check_budgets.py` (`BUDGET_GATE_OK`; reads live `MAX_PROD_LOC` ceiling directly from `scripts/check_budgets.py` — never duplicate the numeric ceiling in docs; `total_loc` uncapped — tests, `formal/`, `app/Sources/RegentsCloak/Dev/`, and Rust `#[cfg(test)]` blocks excluded from prod)
- `python3 scripts/bench_memory.py --smoke` (`13/13 [OK]`, incl. `2048 MiB` VM boot / `512 MiB` idle balloon floor)
- `./formal/check.sh --require-prover` (`50` TLA+ models / `233` configs + `6` OpenShell Z3 checks + `21` Lean 4 theorems)
- `python3 scripts/check_release_readiness.py --ci` (enforces `CHANGELOG.md`, `app/release-notes.md`, repo docs & formal count parity; pass `--audit-checklist --regents-dir <path>` on every macOS, Windows, or Linux release to sync `/changelog/cloak` and audit every changelog bullet against both `cloak` and `regents` `/docs/cloak` docs)
- `scripts/verify_prod_exclusion.py` (enforced on macOS `Cloak.app` releases — `0` dev/JS/Node/ZK artifacts in bundle)
