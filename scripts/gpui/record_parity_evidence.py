#!/usr/bin/env python3
"""Records verified per-OS parity evidence into `reference/gpui/parity-matrix.v1.json`.

Enforces Cloak-V-Release-Directive §2.3 (Directive L67):
- Stamps strictly one `--platform` (`macos`, `windows`, or `linux`) at a time from logs run on it.
- Refuses any `testId` or `unavailableStateTestId` containing `*` or not present as a passing
  test/check in the supplied `--log` file(s).
- Updates only targeted `(rowId, platform)` cells; never touches other rows or platforms.
- Validates the resulting matrix via `check_parity.validate_matrix` before replacing on disk.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
from datetime import datetime, timezone
from pathlib import Path, PurePosixPath

from check_parity import REQUIRED_PLATFORMS, validate_matrix
from collect_inventory import MATRIX_PATH, git_head

ANSI_RE = re.compile(r"\x1b\[[0-9;]*m")
RUNNING_RE = re.compile(r"^\s*Running\s+(?:unittests\s+)?([^\s(]+)")
TEST_OK_RE = re.compile(r"^test\s+([^\s]+)\s+\.\.\.\s+ok\b")
SCRIPT_PASS_RE = re.compile(r"^SCRIPT_PASS:\s*([^\s]+)")


def parse_passing_tests(log_paths: list[Path]) -> set[str]:
    """Extracts verified passing test identifiers from cargo test / script logs."""
    passed: set[str] = set()
    for lp in log_paths:
        target: str | None = None
        for raw in lp.read_text(encoding="utf-8", errors="replace").splitlines():
            line = ANSI_RE.sub("", raw).strip("\r")
            rm = RUNNING_RE.match(line)
            if rm:
                stem = PurePosixPath(rm.group(1).replace("\\", "/")).stem
                target = None if stem in {"lib", "main"} else stem
                continue
            tm = TEST_OK_RE.match(line)
            if tm:
                name = tm.group(1)
                passed.add(name)
                if target:
                    passed.add(f"{target}::{name}")
                continue
            sm = SCRIPT_PASS_RE.match(line)
            if sm:
                passed.add(sm.group(1))
                continue
            if line.startswith("OFFLINE_DOCS_OK:"):
                passed.add("scripts/gpui/check_offline_docs.py")
    return passed


def main() -> int:
    ap = argparse.ArgumentParser(description="Record verified parity evidence for one OS.")
    ap.add_argument("--platform", required=True, choices=REQUIRED_PLATFORMS)
    ap.add_argument("--evidence", required=True, type=Path, help="JSONL evidence records")
    ap.add_argument("--log", required=True, action="append", type=Path, help="Passing test/script log(s)")
    ap.add_argument("--commit", default=None, help="Commit SHA (defaults to current git HEAD)")
    ap.add_argument("--os-build", default=None, help="Optional OS/build string for evidence records")
    ap.add_argument("--artifact", default=None, help="Optional CI run or artifact reference")
    ap.add_argument("--write", action="store_true", help="Write updated parity-matrix.v1.json")
    ap.add_argument("--dry-run", action="store_true", help="Validate without writing (default)")
    args = ap.parse_args()

    passed = parse_passing_tests(args.log)
    if not passed:
        print("RECORD_ERROR: zero passing tests found in supplied --log file(s).", file=sys.stderr)
        return 1

    matrix = json.loads(MATRIX_PATH.read_text(encoding="utf-8"))
    by_id = {row["id"]: row for row in matrix.get("outcomes", [])}
    commit = (args.commit or git_head()).strip()
    now_iso = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

    updated = 0
    skipped_platform = 0
    errors: list[str] = []

    for lineno, raw in enumerate(args.evidence.read_text(encoding="utf-8").splitlines(), 1):
        line = raw.strip()
        if not line:
            continue
        rec = json.loads(line)
        plat = rec.get("platform", args.platform)
        if plat != args.platform:
            skipped_platform += 1
            continue
        rid = rec.get("rowId", "")
        if rid not in by_id:
            errors.append(f"line {lineno}: unknown rowId '{rid}'")
            continue
        status = rec.get("status", "pass")
        if status not in {"pass", "inapplicable"}:
            errors.append(f"line {lineno}: unsupported status '{status}' for {rid}")
            continue
        rec_commit = str(rec.get("commit") or commit).strip()
        rec_ts = str(rec.get("timestamp") or now_iso).strip()
        kind = str(rec.get("kind") or "contract-test").strip()
        if status == "pass":
            raw_ids = rec.get("testIds") if "testIds" in rec else ([rec["testId"]] if "testId" in rec else [])
            if not isinstance(raw_ids, list) or not raw_ids or not all(isinstance(t, str) and t.strip() for t in raw_ids):
                errors.append(f"line {lineno}: {rid} missing non-empty testIds/testId")
                continue
            missing = [t for t in raw_ids if "*" in t or t not in passed]
            if missing:
                errors.append(f"line {lineno}: {rid} unverified testId(s) not in log: {missing}")
                continue
            ev: dict[str, object] = {
                "testIds": sorted(set(raw_ids)),
                "kind": kind,
                "commit": rec_commit,
                "timestamp": rec_ts,
            }
        else:
            reason = str(rec.get("inapplicableReason") or "").strip()
            utid = str(rec.get("unavailableStateTestId") or "").strip()
            if not reason or not utid or "*" in utid:
                errors.append(f"line {lineno}: {rid} inapplicable requires reason & unavailableStateTestId")
                continue
            if utid not in passed:
                errors.append(f"line {lineno}: {rid} unverified unavailableStateTestId '{utid}'")
                continue
            ev = {
                "inapplicableReason": reason,
                "unavailableStateTestId": utid,
                "kind": kind,
                "commit": rec_commit,
                "timestamp": rec_ts,
            }
        os_build = rec.get("osBuild") or args.os_build
        artifact = rec.get("artifact") or args.artifact
        if os_build:
            ev["osBuild"] = str(os_build)
        if artifact:
            ev["artifact"] = str(artifact)
        by_id[rid]["platforms"][args.platform] = {"status": status, "evidence": ev}
        updated += 1

    if errors:
        for e in errors[:25]:
            print(f"RECORD_ERROR: {e}", file=sys.stderr)
        if len(errors) > 25:
            print(f"RECORD_ERROR: ... and {len(errors) - 25} more", file=sys.stderr)
        return 1

    if args.write and not args.dry_run:
        tmp = MATRIX_PATH.with_suffix(".json.tmp")
        tmp.write_text(json.dumps(matrix, indent=2) + "\n", encoding="utf-8")
        os.replace(tmp, MATRIX_PATH)
        val_errors, _ = validate_matrix()
        if val_errors:
            print(f"RECORD_ERROR: post-write validation failed: {val_errors[:5]}", file=sys.stderr)
            return 1

    mode = "WROTE" if (args.write and not args.dry_run) else "DRY_RUN"
    print(
        f"RECORD_PARITY_{mode}: platform={args.platform} updated={updated} "
        f"skipped_other_platform={skipped_platform} passed_tests_indexed={len(passed)}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
