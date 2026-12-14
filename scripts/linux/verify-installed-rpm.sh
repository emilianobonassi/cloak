#!/usr/bin/env bash
# Real-RPM installed runtime verification for Regents Cloak inside a Fedora container.
# Exercises real `dnf install`, `rpm -V`, glibc <= 2.39, Polkit/sidecar layout, D-Bus +
# Xvfb + Secret Service launch, `cloak status`/`doctor`, kill -9 orphan & stale-socket
# recovery, and clean `dnf remove` uninstall.
set -euo pipefail

RPM_PATH=""
REPORT_PATH="linux-rpm-report.json"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --rpm)    RPM_PATH="$2"; shift 2 ;;
    --report) REPORT_PATH="$2"; shift 2 ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
done

fail() { echo "[FAIL] $*" >&2; exit 1; }
log()  { echo "[verify-rpm] $*"; }

[[ -n "${RPM_PATH}" && -f "${RPM_PATH}" ]] || fail "RPM file not found: ${RPM_PATH}"
DISTRO_ID="$(. /etc/os-release 2>/dev/null && printf '%s' "${PRETTY_NAME:-unknown}" || printf 'unknown')"

log "1. Installing test harness dependencies & Regents Cloak RPM on ${DISTRO_ID}..."
dnf install -y --setopt=install_weak_deps=False \
  python3 binutils findutils procps-ng shadow-utils util-linux \
  xorg-x11-server-Xvfb dbus-daemon dbus-tools gnome-keyring libsecret polkit >/dev/null
RPM_NAME="$(rpm -qp --qf '%{NAME}\n' "${RPM_PATH}")"
[[ -n "${RPM_NAME}" ]] || fail "Could not determine RPM package name from ${RPM_PATH}"
dnf install -y --setopt=install_weak_deps=False "${RPM_PATH}"

RPM_PKG="$(rpm -q --qf '%{NAME}-%{VERSION}-%{RELEASE}.%{ARCH}\n' "${RPM_NAME}")"
log "Installed package: ${RPM_PKG} (name=${RPM_NAME})"
rpm -V --nomtime "${RPM_NAME}" || fail "rpm -V verification failed for ${RPM_NAME}"
rpm -ql "${RPM_NAME}"

log "2. Verifying installed binaries, Polkit policy, glibc <= 2.39, and bundled sidecars..."
for exe in /usr/bin/regents-cloak /usr/bin/cloak /usr/bin/cloak-share-worker; do
  [[ -x "${exe}" ]] || fail "${exe} missing or not executable"
done
POLKIT_FILE="/usr/share/polkit-1/actions/sh.regents.cloak.policy"
[[ -f "${POLKIT_FILE}" ]] || fail "${POLKIT_FILE} missing"
grep -q 'sh.regents.cloak.reveal-key' "${POLKIT_FILE}" || fail "Polkit policy missing reveal-key"
grep -q 'auth_self' "${POLKIT_FILE}" || fail "Polkit policy missing auth_self"

MAX_GLIBC="$(python3 -c '
import re, subprocess
vers = []
for b in ("/usr/bin/regents-cloak", "/usr/bin/cloak", "/usr/bin/cloak-share-worker"):
    out = subprocess.check_output(["objdump", "-T", b], text=True, errors="ignore")
    vers.extend(tuple(map(int, m.groups())) for m in re.finditer(r"GLIBC_(\d+)\.(\d+)", out))
top = max(vers) if vers else (0, 0)
assert top <= (2, 39), f"Binary requires GLIBC_{top[0]}.{top[1]} (> 2.39 baseline)"
print(f"{top[0]}.{top[1]}")
')"
log "Verified max required glibc: ${MAX_GLIBC} (<= 2.39)"

RESOURCE_ROOT=""
for candidate in "/usr/lib/Regents Cloak" "/usr/lib/regents-cloak" "/usr/lib64/Regents Cloak" "/usr/lib64/regents-cloak"; do
  if [[ -f "${candidate}/binaries/tor" && -f "${candidate}/llama-runtime/llama-server" ]]; then
    RESOURCE_ROOT="${candidate}"
    break
  fi
done
[[ -n "${RESOURCE_ROOT}" ]] || fail "Could not locate installed sidecars for RPM"
for rel in binaries/tor binaries/cloak-near binaries/cloak-sender binaries/cloak-wallet llama-runtime/llama-server; do
  [[ -f "${RESOURCE_ROOT}/${rel}" ]] || fail "Missing resource: ${RESOURCE_ROOT}/${rel}"
done
TOR_VER="$(LD_LIBRARY_PATH="${RESOURCE_ROOT}/binaries${LD_LIBRARY_PATH:+:${LD_LIBRARY_PATH}}" "${RESOURCE_ROOT}/binaries/tor" --version | head -n 1)"
LLAMA_VER="$(LD_LIBRARY_PATH="${RESOURCE_ROOT}/llama-runtime${LD_LIBRARY_PATH:+:${LD_LIBRARY_PATH}}" "${RESOURCE_ROOT}/llama-runtime/llama-server" --version 2>&1 | head -n 1)"
log "Bundled Tor (${RESOURCE_ROOT}): ${TOR_VER}"
log "Bundled llama-server (${RESOURCE_ROOT}): ${LLAMA_VER}"

WORK_ROOT="$(mktemp -d /tmp/cloak-rpm-smoke.XXXXXX)"
trap 'rm -rf "${WORK_ROOT}"' EXIT
id -u cloaktest >/dev/null 2>&1 || useradd -m -s /bin/bash cloaktest
export TEST_HOME="${WORK_ROOT}/home" TEST_RUNTIME="${WORK_ROOT}/runtime" TEST_CONFIG="${WORK_ROOT}/config" \
       TEST_DATA="${WORK_ROOT}/data" TEST_CACHE="${WORK_ROOT}/cache" TEST_LOG_DIR="${WORK_ROOT}/logs"
mkdir -p "${TEST_HOME}" "${TEST_RUNTIME}" "${TEST_CONFIG}" "${TEST_DATA}" "${TEST_CACHE}" "${TEST_LOG_DIR}"
chmod 755 "${WORK_ROOT}"
chmod 700 "${TEST_RUNTIME}"
chown -R cloaktest:cloaktest "${WORK_ROOT}"

SHARE_JSON="$(runuser -u cloaktest -- /usr/bin/cloak models share-status --json --data-dir "${WORK_ROOT}/share-data")"
python3 -c '
import json, sys
s = json.loads(sys.argv[1])
assert s["workerBinaryAvailable"] is True, f"installed RPM cannot find cloak-share-worker: {s}"
' "${SHARE_JSON}" || fail "Model-sharing helper discovery failed: ${SHARE_JSON}"
log "Model-sharing helper discovered (mode=$(python3 -c 'import json,sys; print(json.loads(sys.argv[1])["posture"]["sandboxMode"])' "${SHARE_JSON}"))"

INNER_SCRIPT="${WORK_ROOT}/run-rpm-session.sh"
cat > "${INNER_SCRIPT}" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
export HOME="${TEST_HOME}" XDG_RUNTIME_DIR="${TEST_RUNTIME}" XDG_CONFIG_HOME="${TEST_CONFIG}" \
       XDG_DATA_HOME="${TEST_DATA}" XDG_CACHE_HOME="${TEST_CACHE}" WEBKIT_DISABLE_DMABUF_RENDERER=1 GDK_BACKEND=x11

fail() {
  echo "[FAIL] $*" >&2
  for f in rpm-app.log rpm-app-relaunch.log; do
    if [[ -f "${TEST_LOG_DIR}/${f}" ]]; then echo "--- ${f} ---" >&2; cat "${TEST_LOG_DIR}/${f}" >&2 || true; fi
  done
  exit 1
}

wait_for_socket() {
  local sock="$1" pid="$2" label="$3"
  for _ in $(seq 1 120); do
    kill -0 "${pid}" 2>/dev/null || fail "${label} exited before control socket ready"
    [[ -S "${sock}" ]] && /usr/bin/cloak status --json >/dev/null 2>&1 && return 0
    sleep 0.25
  done
  fail "Timed out waiting for ${label} at ${sock}"
}

stop_pid() {
  local pid="$1"
  kill -TERM "${pid}" 2>/dev/null || true
  for _ in $(seq 1 40); do kill -0 "${pid}" 2>/dev/null || break; sleep 0.2; done
  kill -9 "${pid}" 2>/dev/null || true
  wait "${pid}" 2>/dev/null || true
}

SECRET_SERVICE_OK=false
if command -v gnome-keyring-daemon >/dev/null 2>&1; then
  mkdir -p "${XDG_DATA_HOME}/keyrings" && chmod 700 "${XDG_DATA_HOME}/keyrings"
  printf 'login' > "${XDG_DATA_HOME}/keyrings/default"
  printf '[keyring]\ndisplay-name=Login\nctime=1700000000\nmtime=1700000000\nlock-on-idle=false\nlock-after=false\n' > "${XDG_DATA_HOME}/keyrings/login.keyring"
  chmod 600 "${XDG_DATA_HOME}/keyrings/login.keyring"
  eval "$(printf 'cloak-ci-keyring\n' | gnome-keyring-daemon --daemonize --replace --unlock --components=secrets 2>/dev/null || gnome-keyring-daemon --start --components=secrets 2>/dev/null || true)"
  if command -v gdbus >/dev/null 2>&1 && gdbus call --session --dest org.freedesktop.secrets --object-path /org/freedesktop/secrets --method org.freedesktop.DBus.Peer.Ping >/dev/null 2>&1; then
    SECRET_SERVICE_OK=true
  fi
  if [[ "${SECRET_SERVICE_OK}" == "true" ]] && command -v secret-tool >/dev/null 2>&1; then
    printf 'cloak-rpm-probe' | secret-tool store --label='Cloak RPM Probe' application sh.regents.cloak purpose rpm-probe || fail "secret-tool store failed"
    PROBE_VAL="$(secret-tool lookup application sh.regents.cloak purpose rpm-probe || true)"
    secret-tool clear application sh.regents.cloak purpose rpm-probe >/dev/null 2>&1 || true
    [[ "${PROBE_VAL}" == "cloak-rpm-probe" ]] || fail "secret-tool round-trip failed"
  fi
fi

CONTROL_DIR="${XDG_RUNTIME_DIR}/regents-cloak"
CONTROL_SOCK="${CONTROL_DIR}/control.sock"
/usr/bin/regents-cloak --background >"${TEST_LOG_DIR}/rpm-app.log" 2>&1 &
APP_PID=$!
wait_for_socket "${CONTROL_SOCK}" "${APP_PID}" "installed .rpm regents-cloak"

DIR_MODE="$(stat -c '%a' "${CONTROL_DIR}")"
SOCK_MODE="$(stat -c '%a' "${CONTROL_SOCK}")"
[[ "${DIR_MODE}" == "700" && "${SOCK_MODE}" == "600" ]] || fail "Bad socket perms: dir=${DIR_MODE}, sock=${SOCK_MODE}"

STATUS_JSON="$(/usr/bin/cloak status --json)"
python3 -c 'import json,sys; assert json.loads(sys.argv[1])["status"]["state"] in ("paused","running","starting")' "${STATUS_JSON}" || fail "Unexpected status: ${STATUS_JSON}"
DOCTOR_JSON="$(/usr/bin/cloak doctor --json)"
python3 -c '
import json, sys
findings = {f["name"]: f for f in json.loads(sys.argv[1]).get("findings", [])}
req = ["PC", "tor", "near", "sender", "worker"]
bad = [k for k in req if not findings.get(k, {}).get("passed")]
assert not bad, f"Doctor findings failed/missing: {bad}; got {findings}"
print("[verify-rpm:session] Doctor verified:", ", ".join(f"{k}=PASS" for k in req))
' "${DOCTOR_JSON}"

kill -9 "${APP_PID}" 2>/dev/null || true; wait "${APP_PID}" 2>/dev/null || true; sleep 1
LEFTOVER="$(python3 -c '
import os, pathlib
names = {"regents-cloak", "tor", "cloak-near", "cloak-sender", "cloak-wallet", "cloak-zcash-wallet", "cloak-share-worker", "cloak-handoff", "cloak-web", "cloak-workspace-agent", "llama-server", "firecracker"}
uid, me, found = os.getuid(), os.getpid(), []
for p in pathlib.Path("/proc").iterdir():
    if not p.name.isdigit() or int(p.name) == me: continue
    try:
        if p.stat().st_uid != uid: continue
        raw = (p / "cmdline").read_bytes().split(b"\0")
        base = os.path.basename(raw[0].decode("utf-8", "ignore")) if raw else ""
        if base in names: found.append(f"{p.name}:{base}")
    except OSError: continue
print(" ".join(found))
')"
[[ -z "${LEFTOVER}" ]] || fail "Orphaned processes after kill -9: ${LEFTOVER}"

/usr/bin/regents-cloak --background >"${TEST_LOG_DIR}/rpm-app-relaunch.log" 2>&1 &
APP_PID2=$!
wait_for_socket "${CONTROL_SOCK}" "${APP_PID2}" "relaunched .rpm regents-cloak"
python3 -c 'import json,sys; assert "status" in json.loads(sys.argv[1])' "$(/usr/bin/cloak status --json)" || fail "Relaunch status failed"
stop_pid "${APP_PID2}"

printf '%s\n' "${SECRET_SERVICE_OK}" > "${WORK_ROOT}/secret_ok"
printf '%s\n' "${DIR_MODE}" > "${WORK_ROOT}/dir_mode"
printf '%s\n' "${SOCK_MODE}" > "${WORK_ROOT}/sock_mode"
printf '%s\n' "${STATUS_JSON}" > "${WORK_ROOT}/status.json"
printf '%s\n' "${DOCTOR_JSON}" > "${WORK_ROOT}/doctor.json"
EOF

chmod 755 "${INNER_SCRIPT}"
chown cloaktest:cloaktest "${INNER_SCRIPT}"
export WORK_ROOT
if command -v xvfb-run >/dev/null 2>&1; then
  runuser -u cloaktest -- env \
    WORK_ROOT="${WORK_ROOT}" TEST_HOME="${TEST_HOME}" TEST_RUNTIME="${TEST_RUNTIME}" \
    TEST_CONFIG="${TEST_CONFIG}" TEST_DATA="${TEST_DATA}" TEST_CACHE="${TEST_CACHE}" TEST_LOG_DIR="${TEST_LOG_DIR}" \
    xvfb-run -a -s "-screen 0 1280x800x24" -- dbus-run-session -- "${INNER_SCRIPT}"
else
  Xvfb :99 -screen 0 1280x800x24 >/dev/null 2>&1 &
  XVFB_PID=$!
  trap 'kill "${XVFB_PID}" 2>/dev/null || true; rm -rf "${WORK_ROOT}"' EXIT
  runuser -u cloaktest -- env DISPLAY=:99 \
    WORK_ROOT="${WORK_ROOT}" TEST_HOME="${TEST_HOME}" TEST_RUNTIME="${TEST_RUNTIME}" \
    TEST_CONFIG="${TEST_CONFIG}" TEST_DATA="${TEST_DATA}" TEST_CACHE="${TEST_CACHE}" TEST_LOG_DIR="${TEST_LOG_DIR}" \
    dbus-run-session -- "${INNER_SCRIPT}"
  kill "${XVFB_PID}" 2>/dev/null || true
fi

log "3. Verifying clean RPM uninstall (${RPM_NAME})..."
dnf remove -y "${RPM_NAME}" >/dev/null
if rpm -q "${RPM_NAME}" >/dev/null 2>&1; then fail "${RPM_NAME} still registered in RPM database after dnf remove"; fi
for removed in /usr/bin/regents-cloak /usr/bin/cloak /usr/bin/cloak-share-worker "${POLKIT_FILE}"; do
  [[ ! -e "${removed}" ]] || fail "${removed} remained after RPM uninstall"
done

python3 - "${REPORT_PATH}" "${DISTRO_ID}" "${RPM_PKG}" "${RESOURCE_ROOT}" "${TOR_VER}" "${LLAMA_VER}" \
  "${MAX_GLIBC}" "${WORK_ROOT}" "${SHARE_JSON}" <<'PY'
import json, pathlib, sys
report, distro, pkg, root, tor, llama, glibc, work, share = sys.argv[1:]
w = pathlib.Path(work)
with open(report, "w", encoding="utf-8") as fh:
    json.dump({
        "passed": True,
        "distro": distro,
        "rpmPackage": pkg,
        "rpmInstallPassed": True,
        "rpmVerifyPassed": True,
        "rpmUninstallPassed": True,
        "resourceRoot": root,
        "bundledTorVersion": tor,
        "bundledLlamaVersion": llama,
        "maxGlibcVersion": glibc,
        "secretServicePingPassed": (w / "secret_ok").read_text().strip() == "true",
        "controlDirMode": (w / "dir_mode").read_text().strip(),
        "controlSockMode": (w / "sock_mode").read_text().strip(),
        "rpmStatus": json.loads((w / "status.json").read_text()),
        "rpmDoctor": json.loads((w / "doctor.json").read_text()),
        "staleSocketRecoveryPassed": True,
        "kill9OrphanCount": 0,
        "modelShare": {k: json.loads(share)[k] for k in ("posture", "workerBinaryAvailable")},
        "updateChannel": "manual",
    }, fh, indent=2)
print(f"[verify-rpm] Wrote verification report to {report}")
PY
chmod 644 "${REPORT_PATH}"

log "ALL Fedora installed-RPM checks PASSED."
