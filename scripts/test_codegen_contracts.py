#!/usr/bin/env python3
"""Unit tests for scripts/codegen_contracts.py."""
from __future__ import annotations

import json
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import codegen_contracts as cc  # noqa: E402


class CodegenContractsTests(unittest.TestCase):
    def test_jcs_vectors_verify_cleanly(self) -> None:
        self.assertEqual(cc.verify_jcs_vectors(), [])

    def test_absent_vs_null_produce_distinct_jcs_hashes(self) -> None:
        doc = json.loads(cc.VECTORS_PATH.read_text(encoding="utf-8"))
        by_name = {v["name"]: v for v in doc["vectors"]}
        self.assertNotEqual(
            by_name["absent_vs_null_absent"]["sha256"],
            by_name["absent_vs_null_explicit_null"]["sha256"],
        )

    def test_mcp_authz_matrix_covers_all_registered_prefixes_and_defaults_deny_remote(self) -> None:
        self.assertEqual(cc.verify_mcp_authz_matrix(), [])

    def test_contracts_manifest_describes_synchronized_handles_not_lock_free(self) -> None:
        m = cc.build_contracts_manifest()
        self.assertEqual(m["abi"]["kind"], "json_c_abi_synchronized_stateful_handles")
        self.assertEqual(m["contracts"]["ApprovalBindingV3"]["schemaVersion"], 3)


if __name__ == "__main__":
    unittest.main()
