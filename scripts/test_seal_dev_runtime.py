#!/usr/bin/env python3
"""Unit tests for scripts/build_seal_dev_runtime.sh (zero Cargo/Swift builds)."""

from __future__ import annotations

import hashlib
import json
import os
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "build_seal_dev_runtime.sh"


class BuildSealDevRuntimeTests(unittest.TestCase):
    def test_verify_only_accepts_valid_pin_and_writes_0600_manifest(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            d = Path(td)
            bin_path = d / "mock-seal"
            payload = b"#!/bin/sh\necho ok\n"
            bin_path.write_bytes(payload)
            os.chmod(bin_path, 0o700)
            sha = hashlib.sha256(payload).hexdigest()
            manifest = d / "manifest.json"

            res = subprocess.run(
                ["bash", str(SCRIPT), "--verify-only", str(bin_path), sha, "--manifest", str(manifest)],
                capture_output=True,
                text=True,
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertIn(f"SEAL_BINARY_VERIFIED sha256={sha}", res.stdout)
            mode = stat.S_IMODE(os.stat(manifest).st_mode)
            self.assertEqual(mode, 0o600)
            doc = json.loads(manifest.read_text(encoding="utf-8"))
            self.assertEqual(doc["chainId"], 11155111)
            self.assertTrue(doc["devOnly"])
            self.assertEqual(doc["binarySha256"], sha)

    def test_verify_only_rejects_mismatch_symlink_and_non_executable(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            d = Path(td)
            bin_path = d / "mock-seal"
            payload = b"#!/bin/sh\necho ok\n"
            bin_path.write_bytes(payload)
            os.chmod(bin_path, 0o700)
            sha = hashlib.sha256(payload).hexdigest()

            bad_sha = subprocess.run(
                ["bash", str(SCRIPT), "--verify-only", str(bin_path), "0" * 64],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(bad_sha.returncode, 0)
            self.assertIn("SHA-256 mismatch", bad_sha.stderr)

            link_path = d / "link-seal"
            os.symlink(bin_path, link_path)
            sym = subprocess.run(
                ["bash", str(SCRIPT), "--verify-only", str(link_path), sha],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(sym.returncode, 0)
            self.assertIn("symbolic link", sym.stderr)

            noexec = d / "noexec-seal"
            noexec.write_bytes(payload)
            os.chmod(noexec, 0o600)
            ne = subprocess.run(
                ["bash", str(SCRIPT), "--verify-only", str(noexec), sha],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(ne.returncode, 0)

            world = d / "world-seal"
            world.write_bytes(payload)
            os.chmod(world, 0o777)
            ww = subprocess.run(
                ["bash", str(SCRIPT), "--verify-only", str(world), sha],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(ww.returncode, 0)
            self.assertIn("world-writable", ww.stderr)

    def test_build_mode_rejects_unpinned_upstream_commit(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            d = Path(td)
            repo = d / "repo"
            (repo / "seal-cli").mkdir(parents=True)
            (repo / "seal-cli" / "Cargo.toml").write_text('[package]\nname = "seal-cli"\n', encoding="utf-8")
            out_dir = d / "out"
            res = subprocess.run(
                ["bash", str(SCRIPT), "--repo", str(repo), "--out-dir", str(out_dir)],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("pinned commit", res.stderr)


if __name__ == "__main__":
    unittest.main()
