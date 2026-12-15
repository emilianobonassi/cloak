#!/usr/bin/env python3
"""Unit tests for scripts/generate_capability_manifest.py."""
from __future__ import annotations

import json
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import generate_capability_manifest as gcm  # noqa: E402


class CapabilityManifestTests(unittest.TestCase):
    def test_manifest_counts_match_provider_catalog(self) -> None:
        manifest = gcm.build_manifest()
        summary = manifest["providerSummary"]
        self.assertEqual(summary["localRouteCount"], 1)
        self.assertEqual(
            summary["totalRouteDefinitions"],
            summary["localRouteCount"] + summary["cloudRouteCount"],
        )
        self.assertGreaterEqual(summary["cloudProviderGroupCount"], 15)
        self.assertLessEqual(summary["cloudProviderGroupCount"], summary["cloudRouteCount"])

    def test_strict_offline_update_gate_is_detected_from_updates_swift(self) -> None:
        manifest = gcm.build_manifest()
        by_id = {c["id"]: c for c in manifest["capabilities"]}
        self.assertEqual(by_id["strict_offline_pauses_updates"]["statusTier"], "enforced")
        self.assertIn("Updates.swift", by_id["strict_offline_pauses_updates"]["enforcementSite"])
        # Milestone A & B wired contracts report enforced + runtimeConnected=True, released=False.
        for wired_id in ("exact_effect_approval_binding_v3", "shared_financial_query_contract"):
            cap = by_id[wired_id]
            self.assertEqual(cap["statusTier"], "enforced", f"{wired_id} should be enforced once runtime-connected")
            lc = cap["lifecycle"]
            self.assertTrue(lc["contractImplemented"])
            self.assertTrue(lc["runtimeConnected"])
            self.assertFalse(lc["released"])
            self.assertEqual(lc["platformVerified"], {"macos": True, "windows": False, "linux": False})
        # Unwired contract modules MUST report "implemented" and runtimeConnected=False.
        for cap_id in (
            "property_matched_route_failover",
            "tuf_signed_attestation_pin_updates",
            "bounded_observation_receipts_v2",
        ):
            self.assertEqual(by_id[cap_id]["statusTier"], "implemented", f"{cap_id} must not claim enforced before runtime wiring")
            self.assertFalse(by_id[cap_id]["lifecycle"]["runtimeConnected"])
        # Every capability MUST carry explicit lifecycle honesty stages.
        for cap in manifest["capabilities"]:
            lc = cap["lifecycle"]
            for key in ("contractImplemented", "runtimeConnected", "platformVerified", "released", "highestStage"):
                self.assertIn(key, lc, f"{cap['id']} missing lifecycle.{key}")
            self.assertEqual(set(lc["platformVerified"].keys()), {"macos", "windows", "linux"})

    def test_near_orbio_and_phala_preserve_distinct_privacy_properties(self) -> None:
        manifest = gcm.build_manifest()
        routes = {r["id"]: r for r in manifest["routes"]}
        self.assertEqual(routes["near"]["plaintextAccess"], "enclaveAfterAttestedE2ee")
        self.assertEqual(routes["phala"]["plaintextAccess"], "gatewayAndServingHost")
        self.assertNotEqual(routes["near"]["plaintextAccess"], routes["phala"]["plaintextAccess"])
        self.assertEqual(routes["malibu"]["verificationStatus"], "none")

    def test_formal_summary_contains_honesty_boundary(self) -> None:
        manifest = gcm.build_manifest()
        formal = manifest["formalSummary"]
        self.assertGreaterEqual(formal["tlaModels"], 46)
        self.assertGreaterEqual(formal["tlaConfigs"], 214)
        self.assertIn("no full-implementation", formal["honestyScope"])


if __name__ == "__main__":
    unittest.main()
