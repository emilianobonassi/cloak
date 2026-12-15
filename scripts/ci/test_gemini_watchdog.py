#!/usr/bin/env python3
"""Unit tests for scripts/ci/gemini_watchdog.py (stdlib only, zero network)."""

from __future__ import annotations

import os
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import gemini_watchdog as gw  # noqa: E402


class GeminiWatchdogTests(unittest.TestCase):
    def test_clean_diff_and_budget_produce_zero_prechecks(self) -> None:
        findings = gw.deterministic_prechecks("+fn ok() {}\n", {"within_budget": True, "violations": []})
        self.assertEqual(findings, [])

    def test_budget_breach_and_removed_cfg_test_flagged(self) -> None:
        diff = "--- a/foo.rs\n+++ b/foo.rs\n-#[cfg(test)]\n+fn x() {}\n"
        budget = {"within_budget": False, "violations": ["prod_loc 307,000 exceeds ceiling 306,000"]}
        findings = gw.deterministic_prechecks(diff, budget)
        severities = [f["severity"] for f in findings]
        categories = [f["category"] for f in findings]
        self.assertIn("P0", severities)
        self.assertIn("P1", severities)
        self.assertIn("LOC Budget", categories)
        self.assertIn("LOC Hygiene", categories)

    def test_added_private_key_header_flagged_p0(self) -> None:
        pem_line = "+-----BEGIN " + "PRIVATE KEY-----\n"
        findings = gw.deterministic_prechecks(pem_line, {"within_budget": True})
        self.assertEqual(len(findings), 1)
        self.assertEqual(findings[0]["severity"], "P0")
        self.assertEqual(findings[0]["category"], "Secret Leak")

    def test_evaluate_verdict_downgrades_pass_when_blocker_present(self) -> None:
        pre = [{"severity": "P1", "category": "LOC Hygiene", "file": "a.rs", "line": "1", "issue": "x", "fix": "y"}]
        merged = gw.evaluate_verdict(pre, {"verdict": "PASS", "summary": "Looks good", "findings": []})
        self.assertEqual(merged["verdict"], "FAIL")
        self.assertEqual(len(merged["findings"]), 1)

        nit_only = gw.evaluate_verdict(
            [],
            {
                "verdict": "PASS",
                "summary": "Clean with minor polish",
                "findings": [{"severity": "nit", "category": "Style", "file": "b.rs", "line": "9", "issue": "a", "fix": "b"}],
            },
        )
        self.assertEqual(nit_only["verdict"], "PASS")

    def test_render_comment_escapes_pipes_and_includes_marker(self) -> None:
        res = {
            "verdict": "FAIL",
            "summary": "Blocked by P0",
            "findings": [{
                "severity": "P0",
                "category": "Security",
                "file": "foo.swift",
                "line": "42",
                "issue": "Allows a | b\nnewline",
                "fix": "Use c | d",
            }],
        }
        md = gw.render_comment("1234567890abcdef", "gemini-2.5-pro", res, {"prod_loc": 305000, "max_prod_loc": 306000})
        self.assertTrue(md.startswith(gw.COMMENT_MARKER))
        self.assertIn("**FAIL**", md)
        self.assertIn("Allows a \\| b newline", md)
        self.assertIn("Use c \\| d", md)

    def test_main_fails_closed_without_api_key(self) -> None:
        with mock.patch.dict(os.environ, {"GEMINI_API_KEY": ""}, clear=False):
            self.assertEqual(gw.main(), 1)

    def test_gemini_request_uses_header_not_query_param_and_scrubs_errors(self) -> None:
        secret = "AIzaSySyntheticTestKeyOnly987654321"
        req = gw.build_gemini_request(secret, "gemini-2.5-pro", "diff")
        self.assertNotIn("key=", req.full_url)
        self.assertNotIn(secret, req.full_url)
        self.assertEqual(req.get_header("X-goog-api-key"), secret)

        dirty = f"HTTP Error 403 at https://generativelanguage.googleapis.com/v1beta/models/m:generateContent?key={secret} (x-goog-api-key: {secret})"
        scrubbed = gw.scrub_secrets(dirty, secret)
        self.assertNotIn(secret, scrubbed)
        self.assertIn("[REDACTED]", scrubbed)

    def test_deterministic_prechecks_catches_cloak_guard_violations(self) -> None:
        diff = (
            "--- a/app/Sources/RegentsCloak/Foo.swift\n"
            "+++ b/app/Sources/RegentsCloak/Foo.swift\n"
            "@@ -10,0 +11,3 @@\n"
            '+let a = 1; let b = 2; let c = 3\n'
            '+if let url = URL(string: "https://example.com") { NSWorkspace.shared.open(url) }\n'
            '+let label = "Automatic fail-closed check"\n'
        )
        findings = gw.deterministic_prechecks(diff, {"within_budget": True, "violations": []})
        categories = {f["category"] for f in findings}
        self.assertIn("LOC Hygiene", categories)
        self.assertIn("Security & UI Tripwire", categories)
        self.assertIn("Public Copy Hygiene", categories)


if __name__ == "__main__":
    unittest.main()
