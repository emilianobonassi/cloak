#!/usr/bin/env python3
"""Unit tests for scripts/bench_memory.py fail-closed live measurement & reporting."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bench_memory as bm  # noqa: E402


class BenchMemoryTests(unittest.TestCase):
    def test_invalid_pid_fails_explicitly_without_zero_fallback(self) -> None:
        s = bm.sample_process(0)
        self.assertFalse(s.ok)
        self.assertIsNone(s.primary_mib)
        self.assertIsNotNone(s.error)

    def test_linux_missing_proc_entry_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            s = bm.sample_process(123456, sys_name="Linux", proc_root=Path(tmp))
            self.assertFalse(s.ok)
            self.assertIsNone(s.primary_mib)
            self.assertIn("does not exist", s.error or "")

    def test_linux_empty_smaps_rollup_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            pid_dir = Path(tmp) / "4242"
            pid_dir.mkdir()
            (pid_dir / "comm").write_text("cloak-worker\n", encoding="utf-8")
            (pid_dir / "smaps_rollup").write_text("0000-0000 ---p\n", encoding="utf-8")
            s = bm.sample_process(4242, sys_name="Linux", proc_root=Path(tmp))
            self.assertFalse(s.ok)
            self.assertIsNone(s.primary_mib)
            self.assertEqual(s.name, "cloak-worker")

    def test_linux_valid_smaps_rollup_reports_pss_and_name(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            pid_dir = Path(tmp) / "4242"
            pid_dir.mkdir()
            (pid_dir / "comm").write_text("cloak-door\n", encoding="utf-8")
            (pid_dir / "smaps_rollup").write_text("Rss:  20480 kB\nPss:  10240 kB\n", encoding="utf-8")
            s = bm.sample_process(4242, sys_name="Linux", proc_root=Path(tmp))
            self.assertTrue(s.ok)
            self.assertEqual(s.name, "cloak-door")
            self.assertEqual(s.metric, "pss")
            self.assertEqual(s.primary_mib, 10.0)
            self.assertEqual(s.rss_mib, 20.0)

    def test_darwin_ps_failure_fails_closed(self) -> None:
        fake = subprocess.CompletedProcess(["ps"], returncode=1, stdout="", stderr="no such pid")
        with mock.patch.object(bm.subprocess, "run", return_value=fake):
            s = bm.sample_process(99999999, sys_name="Darwin")
        self.assertFalse(s.ok)
        self.assertIsNone(s.primary_mib)

    def test_windows_powershell_error_fails_closed(self) -> None:
        fake = subprocess.CompletedProcess(["powershell"], returncode=1, stdout="", stderr="Cannot find process")
        with mock.patch.object(bm.subprocess, "run", return_value=fake):
            s = bm.sample_process(99999999, sys_name="Windows")
        self.assertFalse(s.ok)
        self.assertIsNone(s.primary_mib)

    def test_tree_rollup_sums_parent_and_children(self) -> None:
        root = bm.ProcessSample(
            ok=True,
            pid=100,
            name="RegentsCloak",
            metric="ri_phys_footprint",
            primary_mib=80.5,
            children=[
                bm.ProcessSample(ok=True, pid=101, name="tor", metric="ri_phys_footprint", primary_mib=12.25),
                bm.ProcessSample(ok=True, pid=102, name="cloak-worker-vmlx", metric="ri_phys_footprint", primary_mib=200.0),
            ],
        )
        self.assertEqual(root.total_primary_mib(), 292.75)

    def test_summarize_series_computes_percentiles_and_peak(self) -> None:
        summary = bm.summarize_series([100.0, 120.0, 110.0, 250.0, 115.0])
        self.assertEqual(summary["min_mib"], 100.0)
        self.assertEqual(summary["steady_state_p50_mib"], 115.0)
        self.assertEqual(summary["peak_mib"], 250.0)

    def test_cli_nonexistent_live_pid_exits_nonzero(self) -> None:
        proc = subprocess.run(
            [sys.executable, str(Path(__file__).resolve().parent / "bench_memory.py"), "--live-pid", "99999999", "--json"],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertNotEqual(proc.returncode, 0)
        data = json.loads(proc.stdout)
        self.assertFalse(data["live"]["valid"])
        self.assertFalse(data["live"]["within_budget"])
        self.assertIsNone(data["live"]["primary_mib"])

    def test_cli_current_process_samples_cleanly(self) -> None:
        proc = subprocess.run(
            [
                sys.executable,
                str(Path(__file__).resolve().parent / "bench_memory.py"),
                "--live-pid",
                str(os.getpid()),
                "--regime",
                "local",
                "--json",
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        data = json.loads(proc.stdout)
        self.assertTrue(data["live"]["valid"])
        self.assertGreater(data["live"]["primary_mib"], 0.0)
        self.assertIsNotNone(data["live"]["metric"])


if __name__ == "__main__":
    unittest.main()
