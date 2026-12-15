#!/usr/bin/env python3
"""Verify that a test runner actually executed >= N tests with zero failures.

Prevents silent false-green test claims when a mismatched test filter executes
`0 passed; 0 failed` (Rust `cargo test`), `Executed 0 tests` (Swift XCTest),
`Test run with 0 tests` (Swift Testing), `0 tests` (`node --test` / `mix test`),
`Ran 0 tests` (Python `unittest`), or `[no tests to run]` (`go test`).

Usage:
  cargo test --manifest-path core/Cargo.toml ... 2>&1 | python3 scripts/assert_tests_ran.py
  python3 scripts/assert_tests_ran.py path/to/test-output.log
  python3 scripts/assert_tests_ran.py --min 5 path/to/test-output.log
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

_CARGO_RESULT_RE = re.compile(
    r"test result:\s*(ok|FAILED)\.\s*(\d+)\s+passed;\s*(\d+)\s+failed;"
)
_XCTEST_RE = re.compile(
    r"Executed\s+(\d+)\s+tests?,\s+with\s+(\d+)\s+failures?"
)
_SWIFT_TESTING_RE = re.compile(
    r"Test run with\s+(\d+)\s+tests?(?:\s+in\s+\d+\s+suites?)?\s+(passed|failed)"
)
_NODE_TESTS_RE = re.compile(r"(?:^|\n)\s*(?:ℹ|#)\s*tests\s+(\d+)\b")
_NODE_FAIL_RE = re.compile(r"(?:^|\n)\s*(?:ℹ|#)\s*fail\s+(\d+)\b")
_UNITTEST_RAN_RE = re.compile(r"^Ran\s+(\d+)\s+tests?\s+in\s+[0-9.]+s", re.MULTILINE)
_UNITTEST_FAILED_RE = re.compile(r"^FAILED\s+\(", re.MULTILINE)
_MIX_TEST_RE = re.compile(
    r"(?:(\d+)\s+doctests?,\s+)?(\d+)\s+tests?,\s+(\d+)\s+failures?"
)
_GO_PASS_RE = re.compile(r"^---\s+PASS:\s+\S+", re.MULTILINE)
_GO_FAIL_RE = re.compile(r"^(?:---\s+FAIL:\s+\S+|FAIL\s+\S+)", re.MULTILINE)
_GO_OK_PKG_RE = re.compile(r"^ok\s+\S+\s+(?!.*\[no tests to run\])", re.MULTILINE)
_GO_WARN_NO_TESTS_RE = re.compile(r"^testing:\s+warning:\s+no tests to run\b")
_GO_NO_TESTS_RE = re.compile(
    r"(?:testing:\s+warning:\s+no tests to run|\[no test files\]|\[no tests to run\])"
)


def _count_go_passing_packages(text: str) -> int:
    """Count non-empty passing Go packages (`ok <pkg> <dur>`), ignoring `[no tests to run]`."""
    count = 0
    pending_no_tests_warn = False
    for line in text.splitlines():
        if _GO_WARN_NO_TESTS_RE.match(line):
            pending_no_tests_warn = True
            continue
        if line.startswith("ok ") or line.startswith("ok\t"):
            is_real_ok = bool(_GO_OK_PKG_RE.match(line))
            if is_real_ok and not pending_no_tests_warn:
                count += 1
            pending_no_tests_warn = False
        elif line.startswith(("? ", "?\t", "FAIL ", "FAIL\t")):
            pending_no_tests_warn = False
    return count


def analyze_test_output(text: str, min_tests: int = 1) -> tuple[bool, str, dict[str, object]]:
    """Inspect test runner output and return `(ok, message, stats)`."""
    runners: list[str] = []
    executed = 0
    failures = 0

    cargo_matches = _CARGO_RESULT_RE.findall(text)
    if cargo_matches:
        runners.append("cargo")
        for status, passed_s, failed_s in cargo_matches:
            passed = int(passed_s)
            failed = int(failed_s)
            executed += passed + failed
            failures += failed
            if status != "ok" and failed == 0:
                failures += 1

    xctest_matches = _XCTEST_RE.findall(text)
    if xctest_matches:
        runners.append("xctest")
        # XCTest emits per-suite lines plus a final "All tests" total; max captures the total without double-counting.
        executed += max(int(count_s) for count_s, _ in xctest_matches)
        failures += max(int(fail_s) for _, fail_s in xctest_matches)

    swift_testing_matches = _SWIFT_TESTING_RE.findall(text)
    if swift_testing_matches:
        runners.append("swift-testing")
        for count_s, outcome in swift_testing_matches:
            executed += int(count_s)
            if outcome != "passed":
                failures += 1

    node_tests_matches = _NODE_TESTS_RE.findall(text)
    if node_tests_matches:
        runners.append("node")
        executed += sum(int(n) for n in node_tests_matches)
        failures += sum(int(n) for n in _NODE_FAIL_RE.findall(text))

    unittest_matches = _UNITTEST_RAN_RE.findall(text)
    if unittest_matches:
        runners.append("unittest")
        executed += sum(int(n) for n in unittest_matches)
        if _UNITTEST_FAILED_RE.search(text):
            failures += len(_UNITTEST_FAILED_RE.findall(text))

    mix_matches = _MIX_TEST_RE.findall(text)
    if mix_matches:
        runners.append("mix")
        for doctests_s, tests_s, fail_s in mix_matches:
            executed += int(tests_s) + (int(doctests_s) if doctests_s else 0)
            failures += int(fail_s)

    go_passes = _GO_PASS_RE.findall(text)
    go_fails = _GO_FAIL_RE.findall(text)
    go_ok_pkgs = _count_go_passing_packages(text)
    go_no_tests = bool(_GO_NO_TESTS_RE.search(text))
    if go_passes or go_fails or go_ok_pkgs or go_no_tests:
        runners.append("go")
        if go_passes or go_fails:
            executed += len(go_passes) + len(go_fails)
            failures += len(go_fails)
        elif go_ok_pkgs:
            executed += go_ok_pkgs

    stats: dict[str, object] = {
        "runners": runners,
        "executed": executed,
        "failures": failures,
        "min_tests": min_tests,
    }

    if not runners:
        return (
            False,
            "ASSERT_TESTS_RAN_FAIL: no recognized test runner summary found in output.",
            stats,
        )
    if failures > 0:
        return (
            False,
            f"ASSERT_TESTS_RAN_FAIL: {'+'.join(runners)} reported {failures} failure(s) ({executed} executed).",
            stats,
        )
    if executed < min_tests:
        return (
            False,
            f"ASSERT_TESTS_RAN_FAIL: {'+'.join(runners)} executed {executed} test(s) (required >= {min_tests}). Check test filter spelling.",
            stats,
        )
    return (
        True,
        f"ASSERT_TESTS_RAN_OK: {'+'.join(runners)} executed {executed} test(s), 0 failures.",
        stats,
    )


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(
        description="Fail non-zero if a test log executed 0 tests or had failures."
    )
    ap.add_argument(
        "logfile",
        nargs="?",
        help="Optional path to a captured test output log (reads stdin if omitted).",
    )
    ap.add_argument(
        "--min",
        dest="min_tests",
        type=int,
        default=1,
        help="Minimum number of tests required to have executed (default: 1).",
    )
    ap.add_argument(
        "--quiet",
        action="store_true",
        help="Do not echo piped stdin back to stdout.",
    )
    args = ap.parse_args(argv)

    if args.min_tests < 1:
        print("ASSERT_TESTS_RAN_FAIL: --min must be >= 1.", file=sys.stderr)
        return 2

    if args.logfile:
        path = Path(args.logfile)
        if not path.is_file():
            print(f"ASSERT_TESTS_RAN_FAIL: log file not found: {path}", file=sys.stderr)
            return 2
        raw = path.read_text(encoding="utf-8", errors="replace")
    else:
        raw = sys.stdin.read()
        if not args.quiet and raw:
            sys.stdout.write(raw)
            if not raw.endswith("\n"):
                sys.stdout.write("\n")

    ok, msg, _ = analyze_test_output(raw, min_tests=args.min_tests)
    if ok:
        print(msg)
        return 0
    print(msg, file=sys.stderr)
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
