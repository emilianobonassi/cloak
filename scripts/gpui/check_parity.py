#!/usr/bin/env python3
"""Executable parity matrix verifier for the Regents Cloak GPUI Kit rebuild.

Enforces PRD Rev 1 §3.1:
- Rejects duplicate IDs, unclassified live checkout items, missing destinations, and invalid states.
- Rejects any `pass` cell without concrete test/commit/timestamp evidence.
- Rejects any `inapplicable` cell without a documented reason and unavailable-state test ID.
- `--report`: prints real uncovered work during development (exits 0 if structurally valid).
- `--release`: fails non-zero if ANY required OS cell is still `unverified`, `blocked`, or `failed`.
"""

from __future__ import annotations

import argparse
import json
import sys
from collections import Counter, defaultdict
from pathlib import Path

from collect_inventory import MATRIX_PATH, ROOT, SEED_PATH, collect_live_rows

VALID_STATUSES = {"unverified", "pass", "blocked", "failed", "inapplicable"}
REQUIRED_PLATFORMS = ("macos", "windows", "linux")


def validate_matrix() -> tuple[list[str], dict]:
    errors: list[str] = []
    if not SEED_PATH.exists():
        return ([f"Missing seed inventory: {SEED_PATH}"], {})
    if not MATRIX_PATH.exists():
        return ([f"Missing parity matrix: {MATRIX_PATH}"], {})

    seed = json.loads(SEED_PATH.read_text(encoding="utf-8"))
    matrix = json.loads(MATRIX_PATH.read_text(encoding="utf-8"))
    outcomes = matrix.get("outcomes", [])

    seen_ids: set[str] = set()
    for idx, row in enumerate(outcomes):
        rid = row.get("id", "")
        if not rid:
            errors.append(f"Outcome #{idx} missing id")
            continue
        if rid in seen_ids:
            errors.append(f"Duplicate outcome id: {rid}")
        seen_ids.add(rid)

        if not row.get("destinationOwner"):
            errors.append(f"{rid}: missing destinationOwner")

        platforms = row.get("platforms", {})
        for os_name in REQUIRED_PLATFORMS:
            cell = platforms.get(os_name)
            if not isinstance(cell, dict):
                errors.append(f"{rid}: missing platform cell '{os_name}'")
                continue
            status = cell.get("status")
            if status not in VALID_STATUSES:
                errors.append(f"{rid}.{os_name}: invalid status '{status}'")
                continue
            ev = cell.get("evidence")
            if status == "pass":
                tids = ev.get("testIds") if isinstance(ev, dict) else None
                tids_ok = (
                    isinstance(tids, list)
                    and len(tids) > 0
                    and all(isinstance(t, str) and t.strip() and "*" not in t for t in tids)
                )
                commit_ok = isinstance(ev, dict) and isinstance(ev.get("commit"), str) and bool(ev["commit"].strip())
                ts_ok = isinstance(ev, dict) and isinstance(ev.get("timestamp"), str) and bool(ev["timestamp"].strip())
                if not (tids_ok and commit_ok and ts_ok):
                    errors.append(
                        f"{rid}.{os_name}: status 'pass' requires evidence with non-empty testIds list (no wildcards), commit, and timestamp"
                    )
            elif status == "inapplicable":
                reason_ok = isinstance(ev, dict) and isinstance(ev.get("inapplicableReason"), str) and bool(ev["inapplicableReason"].strip())
                test_ok = (
                    isinstance(ev, dict)
                    and isinstance(ev.get("unavailableStateTestId"), str)
                    and bool(ev["unavailableStateTestId"].strip())
                    and "*" not in ev["unavailableStateTestId"]
                )
                if not (reason_ok and test_ok):
                    errors.append(
                        f"{rid}.{os_name}: status 'inapplicable' requires non-empty inapplicableReason and unavailableStateTestId"
                    )

    seed_ids = {r["id"] for r in seed.get("rows", [])}
    missing_seed = sorted(seed_ids - seen_ids)
    if missing_seed:
        errors.append(f"{len(missing_seed)} seed IDs missing from parity matrix (first 5: {missing_seed[:5]})")

    live_ids = {r["id"] for r in collect_live_rows(ROOT)}
    missing_live = sorted(live_ids - seen_ids)
    if missing_live:
        errors.append(f"{len(missing_live)} live checkout IDs missing from parity matrix (first 5: {missing_live[:5]})")

    return (errors, matrix)


def main() -> int:
    parser = argparse.ArgumentParser(description="Validate and report Cloak GPUI parity matrix.")
    parser.add_argument("--report", action="store_true", help="Print status breakdown by category and OS")
    parser.add_argument("--release", action="store_true", help="Fail if any required platform cell is unfinished")
    parser.add_argument("--json", action="store_true", help="Emit machine-readable summary JSON")
    args = parser.parse_args()

    errors, matrix = validate_matrix()
    if errors:
        for err in errors:
            print(f"PARITY_ERROR: {err}", file=sys.stderr)
        return 1

    outcomes = matrix.get("outcomes", [])
    totals = {os_name: Counter() for os_name in REQUIRED_PLATFORMS}
    by_category: dict[str, Counter] = defaultdict(Counter)
    unfinished_cells = 0

    for row in outcomes:
        cat = row.get("category", "other")
        for os_name in REQUIRED_PLATFORMS:
            st = row["platforms"][os_name]["status"]
            totals[os_name][st] += 1
            by_category[cat][st] += 1
            if st not in {"pass", "inapplicable"}:
                unfinished_cells += 1

    summary = {
        "schema": matrix.get("schema"),
        "seedCommit": matrix.get("seedCommit"),
        "lastCollectedCommit": matrix.get("lastCollectedCommit"),
        "totalOutcomes": len(outcomes),
        "totalPlatformCells": len(outcomes) * len(REQUIRED_PLATFORMS),
        "unfinishedCells": unfinished_cells,
        "byPlatform": {os_name: dict(totals[os_name]) for os_name in REQUIRED_PLATFORMS},
    }

    if args.json:
        print(json.dumps(summary, indent=2))
    else:
        print(
            f"PARITY_REPORT: outcomes={summary['totalOutcomes']} "
            f"cells={summary['totalPlatformCells']} unfinished={unfinished_cells}"
        )
        for os_name in REQUIRED_PLATFORMS:
            c = totals[os_name]
            print(
                f"  {os_name:<8} pass={c['pass']} inapplicable={c['inapplicable']} "
                f"unverified={c['unverified']} blocked={c['blocked']} failed={c['failed']}"
            )
        if args.report:
            print("  Categories:")
            for cat in sorted(by_category):
                c = by_category[cat]
                print(
                    f"    {cat:<18} cells={sum(c.values()):>4} "
                    f"pass={c['pass']} inapplicable={c['inapplicable']} "
                    f"unverified={c['unverified']} blocked={c['blocked']} failed={c['failed']}"
                )

    if args.release and unfinished_cells > 0:
        print(
            f"PARITY_RELEASE_GATE_FAILED: {unfinished_cells} platform cells are not yet verified.",
            file=sys.stderr,
        )
        return 2

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
