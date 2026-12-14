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

    def test_absent_vs_null_and_utf16be_ordering_vectors(self) -> None:
        doc = json.loads(cc.VECTORS_PATH.read_text(encoding="utf-8"))
        by_name = {v["name"]: v for v in doc["vectors"]}
        self.assertNotEqual(
            by_name["absent_vs_null_absent"]["sha256"],
            by_name["absent_vs_null_explicit_null"]["sha256"],
        )
        unicode_canon = by_name["unicode_utf16be_key_ordering"]["canonicalJson"]
        self.assertLess(unicode_canon.index("\U0001d11e"), unicode_canon.index("\ue000"))
        self.assertLess(unicode_canon.index("\U0001f512"), unicode_canon.index("\ufb33"))

    def test_mcp_authz_matrix_covers_all_registered_prefixes_and_defaults_deny_remote(self) -> None:
        self.assertEqual(cc.verify_mcp_authz_matrix(), [])

    def test_contract_metadata_and_real_typescript_serializer_verify(self) -> None:
        self.assertEqual(cc.verify_contract_metadata(), [])
        executed, errors = cc.verify_runtime_serializers(run_ts=True, run_go=False, run_rust=False)
        self.assertEqual(errors, [])
        self.assertIn("typescript(windows/src/lib/jcs.ts)", executed)

    def test_contracts_manifest_states_metadata_boundary_honestly(self) -> None:
        m = cc.build_contracts_manifest()
        self.assertEqual(m["abi"]["kind"], "json_c_abi_synchronized_stateful_handles")
        self.assertEqual(m["contracts"]["ApprovalBindingV3"]["schemaVersion"], 3)
        self.assertIn("does NOT by itself prove", m["verificationBoundary"])
        self.assertGreaterEqual(m["canonicalHashAuthority"]["vectorCount"], 9)
        self.assertEqual(
            m["canonicalHashAuthority"]["implementations"]["typescript"],
            "windows/src/lib/jcs.ts",
        )


if __name__ == "__main__":
    unittest.main()
