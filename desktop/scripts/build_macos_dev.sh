#!/usr/bin/env bash
# Builds, signs, verifies, and installs an isolated macOS GPUI Dev bundle:
#   /Applications/Cloak Dev <Letter>.app  (sh.regents.cloak.dev.<letter>)
#
# Rules enforced:
# - Requires a single uppercase letter A-Z (refuses unlabeled Cloak Dev.app).
# - Never modifies /Applications/Cloak.app or any other letter's Cloak Dev app.
# - Uses shared CARGO_TARGET_DIR (/tmp/cloak-gpui-swarm-target) + lockf + sccache
#   so desktop/target/, core/target/, and agent-worker/target/ are never created.
# - Signs inside-out (Helpers first -> manifest.json SHA-256 pins -> outer .app)
#   and removes its temporary staging directory so Spotlight indexes only one copy.
#
# Usage:
#   ./desktop/scripts/build_macos_dev.sh <Letter>
#   ./desktop/scripts/build_macos_dev.sh --debug <Letter>
#   ./desktop/scripts/build_macos_dev.sh --no-install <Letter>
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

DEV_LABEL="${CLOAK_DEV_LABEL:-}"
CLI_LABEL_SET=0
BUILD_PROFILE="release"
DO_INSTALL=1
BUNDLE_HELPERS=1

usage() {
  cat >&2 <<'EOF'
usage: desktop/scripts/build_macos_dev.sh [--release|--debug] [--no-install] [--no-helpers] <A-Z>

Options:
  --release      Build optimized release binaries (default)
  --debug        Build unoptimized debug binaries for fast iteration
  --no-install   Stage, sign, and verify in a temp dir without writing to /Applications
  --no-helpers   Skip building/staging cloak-agent and cloak-share-worker
  <A-Z>          Mandatory single uppercase letter label (e.g. S -> Cloak Dev S.app)
EOF
}

for arg in "$@"; do
  case "$arg" in
    --release) BUILD_PROFILE="release" ;;
    --debug) BUILD_PROFILE="debug" ;;
    --no-install) DO_INSTALL=0 ;;
    --no-helpers) BUNDLE_HELPERS=0 ;;
    -h|--help)
      usage
      exit 0
      ;;
    [A-Za-z])
      if [ "$CLI_LABEL_SET" -eq 1 ]; then
        echo "error: multiple dev letter labels supplied ('$DEV_LABEL' and '$arg'); provide exactly one A-Z." >&2
        usage
        exit 2
      fi
      DEV_LABEL="$(printf '%s' "$arg" | tr '[:lower:]' '[:upper:]')"
      CLI_LABEL_SET=1
      ;;
    *)
      echo "error: unrecognized argument '$arg'" >&2
      usage
      exit 2
      ;;
  esac
done

DEV_LABEL="$(printf '%s' "$DEV_LABEL" | tr '[:lower:]' '[:upper:]')"
case "$DEV_LABEL" in
  [A-Z]) ;;
  *)
    echo "error: single uppercase letter A-Z is required (unlabeled Cloak Dev.app is refused)." >&2
    usage
    exit 2
    ;;
esac

DEV_LABEL_LOWER="$(printf '%s' "$DEV_LABEL" | tr '[:upper:]' '[:lower:]')"
DISPLAY_NAME="Cloak Dev ${DEV_LABEL}"
BUNDLE_ID="sh.regents.cloak.dev.${DEV_LABEL_LOWER}"
INSTALL_APP="/Applications/${DISPLAY_NAME}.app"

# Hard safety guard: never touch production Cloak.app or an unlabeled Cloak Dev.app.
if [ "$INSTALL_APP" = "/Applications/Cloak.app" ] || [ "$INSTALL_APP" = "/Applications/Cloak Dev.app" ]; then
  echo "error: refusing unsafe install target '$INSTALL_APP'" >&2
  exit 2
fi

if [ -n "${CLOAK_DICTATION_BIN:-}" ] && [ ! -f "$CLOAK_DICTATION_BIN" ]; then
  echo "error: CLOAK_DICTATION_BIN points to missing file '$CLOAK_DICTATION_BIN'" >&2
  exit 1
fi

CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/cloak-gpui-swarm-target}"
BUILD_LOCK="${CLOAK_GPUI_BUILD_LOCK:-/tmp/cloak-gpui-build.lock}"
TOOLCHAIN="${CLOAK_GPUI_TOOLCHAIN:-1.100.1}"

if [ -z "${RUSTC_WRAPPER+x}" ] && command -v sccache >/dev/null 2>&1; then
  export RUSTC_WRAPPER=sccache
fi

CARGO_CMD=(cargo)
if command -v rustup >/dev/null 2>&1 && rustup toolchain list 2>/dev/null | grep -q "^${TOOLCHAIN}"; then
  CARGO_CMD=(cargo "+${TOOLCHAIN}")
fi

run_cargo() {
  local workdir="$1"
  shift
  local -a env_cmd=(env "CARGO_TARGET_DIR=${CARGO_TARGET_DIR}")
  if [ -n "${RUSTC_WRAPPER:-}" ]; then
    env_cmd+=("RUSTC_WRAPPER=${RUSTC_WRAPPER}")
  fi
  if command -v lockf >/dev/null 2>&1; then
    (cd "$workdir" && lockf -k "$BUILD_LOCK" "${env_cmd[@]}" "${CARGO_CMD[@]}" "$@")
  else
    (cd "$workdir" && "${env_cmd[@]}" "${CARGO_CMD[@]}" "$@")
  fi
}

PROFILE_ARGS=()
if [ "$BUILD_PROFILE" = "release" ]; then
  PROFILE_ARGS=(--release)
fi

echo "==> Building cloak-desktop (${BUILD_PROFILE}, target=${CARGO_TARGET_DIR})"
run_cargo "$ROOT/desktop" build --locked ${PROFILE_ARGS[@]+"${PROFILE_ARGS[@]}"} -p cloak-desktop --bin cloak-desktop

if [ "$BUNDLE_HELPERS" -eq 1 ]; then
  echo "==> Building cloak-share-worker (${BUILD_PROFILE})"
  run_cargo "$ROOT/core" build --locked ${PROFILE_ARGS[@]+"${PROFILE_ARGS[@]}"} -p cloak-model-share --bin cloak-share-worker
  echo "==> Building cloak-agent (${BUILD_PROFILE})"
  run_cargo "$ROOT/agent-worker" build --locked ${PROFILE_ARGS[@]+"${PROFILE_ARGS[@]}"} --bin cloak-agent
fi

BIN_DIR="${CARGO_TARGET_DIR}/${BUILD_PROFILE}"
DESKTOP_BIN="${BIN_DIR}/cloak-desktop"
SHARE_BIN="${BIN_DIR}/cloak-share-worker"
AGENT_BIN="${BIN_DIR}/cloak-agent"

if [ ! -f "$DESKTOP_BIN" ]; then
  echo "error: expected built binary at '$DESKTOP_BIN'" >&2
  exit 1
fi
if [ "$BUNDLE_HELPERS" -eq 1 ]; then
  for req_bin in "$AGENT_BIN" "$SHARE_BIN"; do
    if [ ! -f "$req_bin" ]; then
      echo "error: expected built helper binary at '$req_bin'" >&2
      exit 1
    fi
  done
fi

ICON_SRC="$ROOT/app/AppIcon.icns"
PLIST_TEMPLATE="$ROOT/desktop/packaging/macos/Info.plist.template"
ENTITLEMENTS="$ROOT/desktop/packaging/macos/CloakGPUI.entitlements"

for req in "$ICON_SRC" "$PLIST_TEMPLATE" "$ENTITLEMENTS"; do
  if [ ! -f "$req" ]; then
    echo "error: missing required packaging asset '$req'" >&2
    exit 1
  fi
done

STAGE_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/cloak-gpui-stage.XXXXXX")"
TMP_INSTALL=""
OLD_INSTALL=""
cleanup() {
  rm -rf "$STAGE_ROOT"
  if [ -n "$TMP_INSTALL" ] && [ -e "$TMP_INSTALL" ]; then
    rm -rf "$TMP_INSTALL"
  fi
  if [ -n "$OLD_INSTALL" ] && [ -e "$OLD_INSTALL" ]; then
    if [ ! -e "$INSTALL_APP" ]; then
      mv "$OLD_INSTALL" "$INSTALL_APP" 2>/dev/null || true
    else
      rm -rf "$OLD_INSTALL"
    fi
  fi
}
trap cleanup EXIT

STAGE_APP="${STAGE_ROOT}/${DISPLAY_NAME}.app"
mkdir -p "$STAGE_APP/Contents/MacOS" "$STAGE_APP/Contents/Helpers" "$STAGE_APP/Contents/Resources"

install -m 0755 "$DESKTOP_BIN" "$STAGE_APP/Contents/MacOS/cloak-desktop"
if [ "$BUILD_PROFILE" = "release" ]; then
  strip -x "$STAGE_APP/Contents/MacOS/cloak-desktop"
fi

STAGED_HELPERS=()
if [ "$BUNDLE_HELPERS" -eq 1 ]; then
  install -m 0755 "$AGENT_BIN" "$STAGE_APP/Contents/Helpers/cloak-agent"
  install -m 0755 "$SHARE_BIN" "$STAGE_APP/Contents/Helpers/cloak-share-worker"
  if [ "$BUILD_PROFILE" = "release" ]; then
    strip -x "$STAGE_APP/Contents/Helpers/cloak-agent" "$STAGE_APP/Contents/Helpers/cloak-share-worker"
  fi
  STAGED_HELPERS+=("cloak-agent" "cloak-share-worker")
fi

# Build or stage the native macOS Apple Speech dictation helper (`cloak-dictate`).
DICTATE_CANDIDATE=""
if [ -n "${CLOAK_DICTATION_BIN:-}" ]; then
  if [ ! -f "$CLOAK_DICTATION_BIN" ]; then
    echo "error: CLOAK_DICTATION_BIN points to missing file '$CLOAK_DICTATION_BIN'" >&2
    exit 1
  fi
  DICTATE_CANDIDATE="$CLOAK_DICTATION_BIN"
elif [ "$BUNDLE_HELPERS" -eq 1 ] && [ -x "$ROOT/desktop/helpers/macos-dictate/build.sh" ]; then
  echo ">>> Building macOS on-device dictation helper (cloak-dictate)..."
  DICTATE_BUILT="$STAGE_ROOT/cloak-dictate"
  "$ROOT/desktop/helpers/macos-dictate/build.sh" "$DICTATE_BUILT"
  DICTATE_CANDIDATE="$DICTATE_BUILT"
else
  for cand in "${BIN_DIR}/cloak-dictate" "$ROOT/desktop/build/cloak-dictate"; do
    if [ -f "$cand" ]; then
      DICTATE_CANDIDATE="$cand"
      break
    fi
  done
fi
if [ -n "$DICTATE_CANDIDATE" ] && [ -f "$DICTATE_CANDIDATE" ]; then
  install -m 0755 "$DICTATE_CANDIDATE" "$STAGE_APP/Contents/Helpers/cloak-dictate"
  if [ "$BUILD_PROFILE" = "release" ]; then
    strip -x "$STAGE_APP/Contents/Helpers/cloak-dictate" 2>/dev/null || true
  fi
  STAGED_HELPERS+=("cloak-dictate")
fi

# Optional non-fatal build/stage of macOS Virtualization check host + arm64 Linux guest init.
STAGED_CHECK_HOST=0
if [ "$BUNDLE_HELPERS" -eq 1 ] && [ -x "$ROOT/desktop/helpers/macos-check-host/build.sh" ]; then
  CHECK_HOST_STAGE="$STAGE_ROOT/check-host-out"
  if "$ROOT/desktop/helpers/macos-check-host/build.sh" "$CHECK_HOST_STAGE"; then
    if [ -f "$CHECK_HOST_STAGE/cloak-check-host" ]; then
      install -m 0755 "$CHECK_HOST_STAGE/cloak-check-host" \
        "$STAGE_APP/Contents/Helpers/cloak-check-host"
      if [ "$BUILD_PROFILE" = "release" ]; then
        strip -x "$STAGE_APP/Contents/Helpers/cloak-check-host" 2>/dev/null || true
      fi
      STAGED_CHECK_HOST=1
    fi
    if [ -f "$CHECK_HOST_STAGE/cloak-check-linux-arm64" ]; then
      install -m 0644 "$CHECK_HOST_STAGE/cloak-check-linux-arm64" \
        "$STAGE_APP/Contents/Resources/cloak-check-linux-arm64"
    fi
  else
    echo "warning: optional macos-check-host build failed; continuing without check host." >&2
  fi
fi

cp "$ICON_SRC" "$STAGE_APP/Contents/Resources/AppIcon.icns"
if [ -d "$ROOT/agent-worker/THIRD_PARTY_LICENSES/nanocode" ]; then
  mkdir -p "$STAGE_APP/Contents/Resources/Nanocode-Licenses"
  for lic in LICENSE-APACHE LICENSE-MIT; do
    if [ -f "$ROOT/agent-worker/THIRD_PARTY_LICENSES/nanocode/$lic" ]; then
      cp "$ROOT/agent-worker/THIRD_PARTY_LICENSES/nanocode/$lic" \
        "$STAGE_APP/Contents/Resources/Nanocode-Licenses/"
    fi
  done
fi

BUILD_NUMBER="$(git -C "$ROOT" rev-list --count HEAD 2>/dev/null || echo 1)"
SHORT_VERSION="1.0.0-gpui-dev"
# Dev bundles MUST register only cloak-dev:// so they never hijack production cloak:// links.
URL_SCHEME="cloak-dev"

python3 - "$PLIST_TEMPLATE" "$STAGE_APP/Contents/Info.plist" \
  "$DISPLAY_NAME" "$BUNDLE_ID" "$SHORT_VERSION" "$BUILD_NUMBER" "$URL_SCHEME" <<'PY'
import plistlib, sys
from pathlib import Path

tpl_path, out_path, display_name, bundle_id, short_ver, build_num, url_scheme = sys.argv[1:8]
if url_scheme != "cloak-dev":
    raise SystemExit(f"refusing non-dev URL scheme '{url_scheme}' in dev bundle")
xml = Path(tpl_path).read_text(encoding="utf-8")
replacements = {
    "__BUNDLE_DISPLAY_NAME__": display_name,
    "__BUNDLE_NAME__": display_name,
    "__BUNDLE_IDENTIFIER__": bundle_id,
    "__BUNDLE_SHORT_VERSION__": short_ver,
    "__BUNDLE_VERSION__": build_num,
    "__URL_SCHEME_NAME__": f"{bundle_id}.action",
    "__URL_SCHEME__": url_scheme,
}
for key, val in replacements.items():
    xml = xml.replace(key, val)
if "__" in xml:
    raise SystemExit("rendered Info.plist still contains unreplaced '__' template placeholder")
Path(out_path).write_text(xml, encoding="utf-8")

parsed = plistlib.loads(Path(out_path).read_bytes())
if parsed.get("CFBundleDisplayName") != display_name:
    raise SystemExit(f"CFBundleDisplayName mismatch: {parsed.get('CFBundleDisplayName')!r}")
if parsed.get("CFBundleName") != display_name:
    raise SystemExit(f"CFBundleName mismatch: {parsed.get('CFBundleName')!r}")
if parsed.get("CFBundleIdentifier") != bundle_id:
    raise SystemExit(f"CFBundleIdentifier mismatch: {parsed.get('CFBundleIdentifier')!r}")
schemes = [
    s
    for entry in parsed.get("CFBundleURLTypes", [])
    for s in entry.get("CFBundleURLSchemes", [])
]
if schemes != ["cloak-dev"]:
    raise SystemExit(f"expected CFBundleURLSchemes == ['cloak-dev'], got {schemes!r}")
PY

plutil -lint "$STAGE_APP/Contents/Info.plist" >/dev/null

# Discover signing identity (explicit override -> app/release.json Developer ID ->
# Keychain Developer ID -> Apple Development -> ad-hoc fallback).
SIGN_IDENTITY="${CLOAK_SIGN_IDENTITY:-}"
SIGN_MODE="adhoc"
AVAILABLE_IDS="$(security find-identity -v -p codesigning 2>/dev/null || true)"

if [ -z "$SIGN_IDENTITY" ] && [ -f "$ROOT/app/release.json" ]; then
  RELEASE_ID="$(plutil -extract identity raw "$ROOT/app/release.json" 2>/dev/null || true)"
  if [ -n "$RELEASE_ID" ] && printf '%s\n' "$AVAILABLE_IDS" | grep -Fq "$RELEASE_ID"; then
    SIGN_IDENTITY="$RELEASE_ID"
  fi
fi
if [ -z "$SIGN_IDENTITY" ]; then
  SIGN_IDENTITY="$(printf '%s\n' "$AVAILABLE_IDS" \
    | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -n 1)"
fi
if [ -z "$SIGN_IDENTITY" ]; then
  SIGN_IDENTITY="$(printf '%s\n' "$AVAILABLE_IDS" \
    | sed -n 's/.*"\(Apple Development: [^"]*\)".*/\1/p' | head -n 1)"
fi
if [ -z "$SIGN_IDENTITY" ]; then
  SIGN_IDENTITY="-"
fi

case "$SIGN_IDENTITY" in
  "Developer ID Application:"*) SIGN_MODE="developer_id" ;;
  "Apple Development:"*) SIGN_MODE="apple_dev" ;;
  "-") SIGN_MODE="adhoc" ;;
  *) SIGN_MODE="custom" ;;
esac

sign_target() {
  case "$SIGN_MODE" in
    developer_id)
      codesign --force --sign "$SIGN_IDENTITY" --options runtime --timestamp "$@"
      ;;
    apple_dev|custom)
      codesign --force --sign "$SIGN_IDENTITY" --options runtime "$@"
      ;;
    adhoc)
      codesign --force --sign - "$@"
      ;;
  esac
}

echo "==> Signing bundle inside-out (identity=${SIGN_IDENTITY}, mode=${SIGN_MODE})"
for helper in ${STAGED_HELPERS[@]+"${STAGED_HELPERS[@]}"}; do
  sign_target "$STAGE_APP/Contents/Helpers/$helper"
done
if [ "$STAGED_CHECK_HOST" -eq 1 ]; then
  sign_target --entitlements "$ROOT/desktop/helpers/macos-check-host/CheckHost.entitlements" \
    "$STAGE_APP/Contents/Helpers/cloak-check-host"
fi

# Pin SHA-256 digests AFTER helper signing (codesign rewrites Mach-O headers)
# and BEFORE sealing the outer .app bundle.
python3 - "$STAGE_APP/Contents/Helpers" "$STAGE_APP/Contents/Resources/manifest.json" \
  "$SHORT_VERSION" "$BUILD_NUMBER" <<'PY'
import hashlib, json, sys
from pathlib import Path

helpers_dir = Path(sys.argv[1])
manifest_out = Path(sys.argv[2])
short_ver, build_num = sys.argv[3], sys.argv[4]

pins = []
for helper in sorted(helpers_dir.iterdir()):
    if not helper.is_file():
        continue
    h = hashlib.sha256()
    with helper.open("rb") as f:
        while chunk := f.read(1 << 20):
            h.update(chunk)
    pins.append({
        "part": helper.name.replace("-", "_"),
        "path": f"Helpers/{helper.name}",
        "sha256": h.hexdigest(),
    })

manifest = {
    "channel": "dev",
    "release": short_ver,
    "build": build_num,
    "pins": pins,
}
manifest_out.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
PY

sign_target --entitlements "$ENTITLEMENTS" "$STAGE_APP"
codesign --verify --deep --strict --verbose=2 "$STAGE_APP"

if [ "$SIGN_MODE" = "developer_id" ]; then
  while IFS= read -r part; do
    details="$(codesign -dvv "$part" 2>&1)"
    if ! printf '%s\n' "$details" | grep -q '^CodeDirectory .*flags=0x[0-9a-f]*([^)]*runtime' ||
       ! printf '%s\n' "$details" | grep -q '^Timestamp='; then
      echo "error: $part lacks hardened runtime or secure timestamp" >&2
      exit 1
    fi
  done < <(find "$STAGE_APP" -type f -perm +111)
fi

echo "==> Probing staged bundle helper discovery & manifest verification"
PROBE_JSON="$("$STAGE_APP/Contents/MacOS/cloak-desktop" --bundle-probe-json -)"
printf '%s\n' "$PROBE_JSON"

python3 - "$DISPLAY_NAME" "$BUNDLE_ID" "$DEV_LABEL" "$BUNDLE_HELPERS" "$PROBE_JSON" <<'PY'
import json, sys

display_name, bundle_id, dev_label, bundle_helpers_flag, raw = sys.argv[1:6]
data = json.loads(raw)
assert data["channel"] == "dev", f"expected dev channel: {data}"
assert data["displayName"] == display_name, f"displayName mismatch: {data}"
assert data["bundleId"] == bundle_id, f"bundleId mismatch: {data}"
assert data["defaultDataDir"].endswith(f"Regents Cloak GPUI Dev {dev_label}"), (
    f"unexpected dev defaultDataDir: {data}"
)
assert data["appIconExists"] is True, f"AppIcon.icns missing: {data}"
assert data["manifestPath"], f"manifest.json not discovered: {data}"
if bundle_helpers_flag == "1":
    by_name = {h["name"]: h for h in data["helpers"]}
    for req in ("cloak-agent", "cloak-share-worker"):
        assert req in by_name, f"missing probe entry for {req}"
        h = by_name[req]
        assert h["discoverable"] is True, f"{req} not discoverable: {h}"
        assert h["manifestVerified"] is True, f"{req} manifest check failed: {h}"
PY

if [ "$DO_INSTALL" -eq 1 ]; then
  echo "==> Installing atomically to ${INSTALL_APP}"
  TMP_INSTALL="/Applications/.${DISPLAY_NAME}.app.staging.$$"
  OLD_INSTALL="/Applications/.${DISPLAY_NAME}.app.previous.$$"
  rm -rf "$TMP_INSTALL" "$OLD_INSTALL"
  ditto "$STAGE_APP" "$TMP_INSTALL"
  if [ -e "$INSTALL_APP" ]; then
    mv "$INSTALL_APP" "$OLD_INSTALL"
  fi
  mv "$TMP_INSTALL" "$INSTALL_APP"
  TMP_INSTALL=""
  if [ -e "$OLD_INSTALL" ]; then
    rm -rf "$OLD_INSTALL"
  fi
  OLD_INSTALL=""

  # Remove staged copy immediately so Spotlight indexes only /Applications/Cloak Dev <Letter>.app.
  rm -rf "$STAGE_ROOT"

  codesign --verify --deep --strict --verbose=2 "$INSTALL_APP"
  ACTUAL_NAME="$(plutil -extract CFBundleDisplayName raw "$INSTALL_APP/Contents/Info.plist")"
  ACTUAL_ID="$(plutil -extract CFBundleIdentifier raw "$INSTALL_APP/Contents/Info.plist")"
  ACTUAL_SCHEMES="$(python3 -c 'import plistlib,sys; p=plistlib.loads(open(sys.argv[1],"rb").read()); print(",".join(s for e in p.get("CFBundleURLTypes",[]) for s in e.get("CFBundleURLSchemes",[])))' "$INSTALL_APP/Contents/Info.plist")"
  if [ "$ACTUAL_NAME" != "$DISPLAY_NAME" ] || [ "$ACTUAL_ID" != "$BUNDLE_ID" ] || [ "$ACTUAL_SCHEMES" != "cloak-dev" ]; then
    echo "error: installed Info.plist mismatch ($ACTUAL_NAME / $ACTUAL_ID / schemes=$ACTUAL_SCHEMES)" >&2
    exit 1
  fi
  echo "==> Installed and verified: ${INSTALL_APP} (${ACTUAL_ID}, scheme=${ACTUAL_SCHEMES})"
  du -sh "$INSTALL_APP" "$INSTALL_APP/Contents/MacOS/cloak-desktop"
else
  echo "==> Verified staged bundle (--no-install); cleaning up ${STAGE_ROOT}"
fi
