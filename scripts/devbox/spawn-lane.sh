#!/usr/bin/env bash
set -euo pipefail

# Spawn an isolated Regents Cloak Linux cloud devbox lane sharing host sccache + Cargo registry.
# Usage: ./scripts/devbox/spawn-lane.sh <lane-slug> ["<task-prompt>"]
# Example: ./scripts/devbox/spawn-lane.sh feat-pearl-rust "Implement M6 qualification tests"

LANE="${1:?lane slug required (e.g. feat-pearl-rust)}"
PROMPT="${2:-}"

if [[ ! "${LANE}" =~ ^[a-z0-9][a-z0-9._-]{0,62}$ ]]; then
  echo "ERROR: Invalid lane slug '${LANE}'. Use lowercase alphanumeric, '.', '_', or '-' only." >&2
  exit 2
fi

BASE_REPO="${CLOAK_BASE_REPO:-/srv/cloak/repo}"
WORKTREE_ROOT="${CLOAK_WORKTREES:-/srv/cloak/worktrees}"
CACHE_ROOT="${CLOAK_CACHE:-/srv/cloak/cache}"
IMAGE="${CLOAK_DEVBOX_IMAGE:-cloak-devbox:latest}"
GEMINI_MODEL="${CLOAK_GEMINI_MODEL:-gemini-2.5-pro}"
BRANCH="feat/${LANE#feat-}"
WT_DIR="${WORKTREE_ROOT}/${LANE}"

if [[ "${BRANCH}" == "main" || "${BRANCH}" == "beta" ]]; then
  echo "ERROR: Refusing to run a cloud agent directly on protected branch '${BRANCH}'." >&2
  exit 2
fi

mkdir -p "${WORKTREE_ROOT}" "${CACHE_ROOT}/sccache" "${CACHE_ROOT}/cargo-registry" "${CACHE_ROOT}/cargo-git"

: "${GH_TOKEN:?set GH_TOKEN}"

ASKPASS_SCRIPT="$(mktemp)"
chmod 700 "${ASKPASS_SCRIPT}"
trap 'rm -f "${ASKPASS_SCRIPT}"' EXIT
cat > "${ASKPASS_SCRIPT}" <<'EOF'
#!/usr/bin/env sh
case "$1" in
  *Username*) printf '%s\n' "x-access-token" ;;
  *Password*) printf '%s\n' "${GH_TOKEN:-}" ;;
  *) printf '\n' ;;
esac
EOF

if [ ! -d "${BASE_REPO}/.git" ]; then
  GIT_TERMINAL_PROMPT=0 GIT_ASKPASS="${ASKPASS_SCRIPT}" \
    git clone "https://github.com/regents-ai/cloak.git" "${BASE_REPO}"
fi

GIT_TERMINAL_PROMPT=0 GIT_ASKPASS="${ASKPASS_SCRIPT}" \
  git -C "${BASE_REPO}" fetch origin main
if [ ! -d "${WT_DIR}" ]; then
  git -C "${BASE_REPO}" worktree add -B "${BRANCH}" "${WT_DIR}" origin/main
fi

DOCKER_ARGS=(
  --rm -it
  --name "cloak-${LANE}"
  --cpus="${CLOAK_LANE_CPUS:-4}"
  --memory="${CLOAK_LANE_MEMORY:-12g}"
  -v "${WT_DIR}:/workspace"
  -v "${BASE_REPO}/.git:${BASE_REPO}/.git"
  -v "${CACHE_ROOT}/sccache:/cache/sccache"
  -v "${CACHE_ROOT}/cargo-registry:/usr/local/cargo/registry"
  -v "${CACHE_ROOT}/cargo-git:/usr/local/cargo/git"
  -e GEMINI_API_KEY
  -e "GOOGLE_CLOUD_PROJECT=${GOOGLE_CLOUD_PROJECT:-}"
  -e "GOOGLE_CLOUD_LOCATION=${GOOGLE_CLOUD_LOCATION:-global}"
  -e "GOOGLE_GENAI_USE_VERTEXAI=${GOOGLE_GENAI_USE_VERTEXAI:-false}"
  -e GH_TOKEN
  -e "GIT_TERMINAL_PROMPT=0"
  -e "GIT_AUTHOR_NAME=Cloak Cloud Agent (${LANE})"
  -e "GIT_COMMITTER_NAME=Cloak Cloud Agent (${LANE})"
)

if [ -n "${PROMPT}" ]; then
  FULL_PROMPT="${PROMPT}

Mandatory verification before finishing:
1. Run cargo clippy --manifest-path core/Cargo.toml --workspace --all-targets -- -D warnings
2. Run cargo test --manifest-path core/Cargo.toml --workspace
3. Run python3 scripts/check_budgets.py
4. Push ONLY to branch ${BRANCH} (NEVER main or beta) and open/update a Draft PR via gh pr create --draft."

  docker run "${DOCKER_ARGS[@]}" "${IMAGE}" \
    gemini -m "${GEMINI_MODEL}" --approval-mode=auto_edit -p "${FULL_PROMPT}"
else
  docker run "${DOCKER_ARGS[@]}" "${IMAGE}" gemini -m "${GEMINI_MODEL}"
fi
