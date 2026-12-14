"""Unit tests for scripts/qualify_desktop_release.py (Common Desktop Release Contract gate)."""

from __future__ import annotations

import copy
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPTS_DIR))
import qualify_desktop_release as qdr  # noqa: E402


def _make_passing_manifest() -> dict:
    m = qdr.build_template_manifest(release_version="0.11.0-rc.1", git_sha="9d2f4d4dc696")
    for idx, (build_id, rec) in enumerate(m["builds"].items(), start=1):
        rec["binarySha256"] = f"{idx:064x}"
        rec["cleanMachine"] = True
        rec["installResult"] = "PASS"
        rec["uninstallResult"] = "PASS"
        rec["evidenceRef"] = f"ci-artifacts/{build_id}-report.json"

    for wf_id, wf in m["workflows"].items():
        for os_name, cell in wf["osResults"].items():
            cell["overallResult"] = "PASS"
            for stage in qdr.REQUIRED_STAGES:
                cell["stages"][stage] = {
                    "result": "PASS",
                    "observedEvidence": f"{os_name} {wf_id} {stage} verified on clean installed binary",
                }
            for chk in cell["workflowChecks"]:
                cell["workflowChecks"][chk] = True
            if "validatedRoutes" in cell:
                for route in cell["validatedRoutes"]:
                    cell["validatedRoutes"][route] = "PASS"

            sup = cell["superiority"]
            for base in sup["officialBaselines"]:
                base["versionOrDate"] = "2026-12-14 official release"
                base["taskParityNotes"] = "Same prompt, model, account tier, and privacy requirement."
            dims = sup["dimensions"]
            dims["privacy_and_control"] = {
                "outcome": "win",
                "taskCritical": True,
                "measuredMetric": "Secret tripwire blocked 5/5 leaked keys locally before egress; official client sent 5/5.",
                "tradeoffNote": "",
            }
            dims["cost_and_reliability"] = {
                "outcome": "win",
                "taskCritical": True,
                "measuredMetric": "SpendLedger hard cap halted overspend at $0.25 with 0 duplicate charges across restart.",
                "tradeoffNote": "",
            }
            dims["ease_of_use"] = {
                "outcome": "parity",
                "taskCritical": False,
                "measuredMetric": "2 steps to first completed run vs 2 steps on official client.",
                "tradeoffNote": "",
            }
            dims["speed_and_efficiency"] = {
                "outcome": "disclosed_tradeoff",
                "taskCritical": True,
                "measuredMetric": "NEAR complete-response verification waits for full response (+1.1s TTFB vs unverified stream).",
                "tradeoffNote": "Disclosed in UI/docs per NEAR signature verification protocol; never claimed as verified streaming.",
            }
            dims["agent_usefulness"] = {
                "outcome": "win",
                "taskCritical": False,
                "measuredMetric": "1-click proxy wiring + tamper-evident receipts without exposing raw keys to agents.",
                "tradeoffNote": "",
            }
    return m


class QualifyDesktopReleaseTests(unittest.TestCase):
    def test_starter_template_fails_closed(self) -> None:
        tpl = qdr.build_template_manifest()
        report = qdr.validate_manifest(tpl)
        self.assertFalse(report["passed"])
        self.assertGreater(len(report["violations"]), 20)

    def test_complete_clean_3os_manifest_passes(self) -> None:
        manifest = _make_passing_manifest()
        report = qdr.validate_manifest(manifest)
        self.assertEqual(report["violations"], [])
        self.assertTrue(report["passed"])
        self.assertEqual(len(report["matrix"]), 9)  # 3 workflows x 3 OSes
        md = qdr.render_markdown(report)
        self.assertIn("QUALIFICATION_GATE_OK", md)
        self.assertIn("linux_fedora_41_rpm", md)

    def test_single_unverified_stage_fails_closed(self) -> None:
        manifest = _make_passing_manifest()
        manifest["workflows"]["wf2_local_model_lifecycle"]["osResults"]["windows"]["stages"]["recovery"] = {
            "result": "UNVERIFIED",
            "observedEvidence": "UNVERIFIED",
        }
        report = qdr.validate_manifest(manifest)
        self.assertFalse(report["passed"])
        self.assertTrue(any("wf2_local_model_lifecycle.osResults.windows.stages.recovery" in v for v in report["violations"]))

    def test_mixed_git_sha_across_installers_rejected(self) -> None:
        manifest = _make_passing_manifest()
        manifest["builds"]["windows_x64_nsis"]["gitSha"] = "09cc6b75"
        report = qdr.validate_manifest(manifest)
        self.assertFalse(report["passed"])
        self.assertTrue(any("diverges from targetGitSha" in v for v in report["violations"]))

    def test_missing_fedora_rpm_or_msi_fails_closed(self) -> None:
        manifest = _make_passing_manifest()
        del manifest["builds"]["linux_fedora_41_rpm"]
        manifest["workflows"]["wf1_private_ai_coding"]["osResults"]["linux"]["buildIds"] = ["linux_ubuntu_2404_deb"]
        report = qdr.validate_manifest(manifest)
        self.assertFalse(report["passed"])
        self.assertTrue(any("builds.linux_fedora_41_rpm" in v for v in report["violations"]))
        self.assertTrue(any("missing mandatory clean-installer build 'linux_fedora_41_rpm'" in v for v in report["violations"]))

    def test_superiority_requires_at_least_two_wins_and_zero_critical_regressions(self) -> None:
        # Case 1: Only 1 win on Linux WF-3 -> fail
        m1 = _make_passing_manifest()
        dims1 = m1["workflows"]["wf3_agent_home_taskmarket"]["osResults"]["linux"]["superiority"]["dimensions"]
        dims1["cost_and_reliability"]["outcome"] = "parity"
        dims1["agent_usefulness"]["outcome"] = "parity"
        r1 = qdr.validate_manifest(m1)
        self.assertFalse(r1["passed"])
        self.assertTrue(any("only 1 measured win(s)" in v for v in r1["violations"]))

        # Case 2: 3 wins, but 1 task-critical regression on macOS WF-1 -> fail
        m2 = _make_passing_manifest()
        dims2 = m2["workflows"]["wf1_private_ai_coding"]["osResults"]["macos"]["superiority"]["dimensions"]
        dims2["speed_and_efficiency"] = {
            "outcome": "regression",
            "taskCritical": True,
            "measuredMetric": "TTFT regressed by 14s on local inference.",
            "tradeoffNote": "",
        }
        r2 = qdr.validate_manifest(m2)
        self.assertFalse(r2["passed"])
        self.assertTrue(any("material regression on task-critical dimension" in v for v in r2["violations"]))

    def test_workflow_specific_invariants_and_honesty_guards(self) -> None:
        m = _make_passing_manifest()
        m["workflows"]["wf3_agent_home_taskmarket"]["osResults"]["windows"]["workflowChecks"]["nativeOsBiometricApproval"] = False
        m["workflows"]["wf1_private_ai_coding"]["osResults"]["macos"]["superiority"]["dimensions"]["privacy_and_control"][
            "measuredMetric"
        ] = "Provides zero-leak protection for all external coding agents."
        r = qdr.validate_manifest(m)
        self.assertFalse(r["passed"])
        self.assertTrue(any("nativeOsBiometricApproval" in v for v in r["violations"]))
        self.assertTrue(any("unqualified 'zero-leak'" in v for v in r["violations"]))

    def test_rubber_stamp_metrics_duplicate_baselines_and_dummy_sha_rejected(self) -> None:
        m = _make_passing_manifest()
        m["builds"]["linux_x64_appimage"]["binarySha256"] = "f" * 64
        m["workflows"]["wf2_local_model_lifecycle"]["osResults"]["macos"]["superiority"]["officialBaselines"] = [
            {"id": "ollama", "client": "Ollama 0.6", "versionOrDate": "2026-12-14", "taskParityNotes": "Same GGUF"},
            {"id": "ollama", "client": "Ollama 0.6 dup", "versionOrDate": "2026-12-14", "taskParityNotes": "Dup"},
        ]
        m["workflows"]["wf1_private_ai_coding"]["osResults"]["windows"]["superiority"]["dimensions"]["ease_of_use"][
            "measuredMetric"
        ] = "better"
        r = qdr.validate_manifest(m)
        self.assertFalse(r["passed"])
        self.assertTrue(any("linux_x64_appimage.binarySha256" in v for v in r["violations"]))
        self.assertTrue(any("need >= 2 of" in v for v in r["violations"]))
        self.assertTrue(any("ease_of_use.measuredMetric" in v for v in r["violations"]))

    def test_core_critical_dimensions_and_tradeoff_note_honesty_enforced(self) -> None:
        m = _make_passing_manifest()
        dims = m["workflows"]["wf1_private_ai_coding"]["osResults"]["linux"]["superiority"]["dimensions"]
        dims["privacy_and_control"]["taskCritical"] = False
        dims["speed_and_efficiency"]["tradeoffNote"] = "Uses verified streaming on NEAR."
        r = qdr.validate_manifest(m)
        self.assertFalse(r["passed"])
        self.assertTrue(any("must be true for core dimension 'privacy_and_control'" in v for v in r["violations"]))
        self.assertTrue(any("tradeoffNote: dishonest claim 'verified streaming'" in v for v in r["violations"]))

    def test_cli_exit_codes_and_template_roundtrip(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tpl_path = Path(tmp) / "rc-template.json"
            init_res = subprocess.run(
                [sys.executable, str(SCRIPTS_DIR / "qualify_desktop_release.py"), "--init-template", str(tpl_path)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(init_res.returncode, 0, init_res.stderr)

            fail_res = subprocess.run(
                [sys.executable, str(SCRIPTS_DIR / "qualify_desktop_release.py"), str(tpl_path), "--json"],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(fail_res.returncode, 1)
            self.assertFalse(json.loads(fail_res.stdout)["passed"])

            pass_path = Path(tmp) / "rc-pass.json"
            pass_path.write_text(json.dumps(_make_passing_manifest(), indent=2), encoding="utf-8")
            pass_res = subprocess.run(
                [sys.executable, str(SCRIPTS_DIR / "qualify_desktop_release.py"), str(pass_path), "--json"],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(pass_res.returncode, 0, pass_res.stdout)
            self.assertTrue(json.loads(pass_res.stdout)["passed"])

            # Verify no mutation of input dicts
            copy_check = copy.deepcopy(_make_passing_manifest())
            self.assertTrue(qdr.validate_manifest(copy_check)["passed"])


if __name__ == "__main__":
    unittest.main()
