#!/usr/bin/env python3
"""Unit tests for scripts/verify_prod_exclusion.py (zero Cargo/Swift builds)."""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import verify_prod_exclusion as vpe  # noqa: E402


class VerifyProdExclusionTests(unittest.TestCase):
    def test_promoted_preview_rails_allowed_while_aztec_and_mainnet_locks_forbidden(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)

            # Promoted PQAI, SEAL (Sepolia), Tacit/STARFISH, and Zama (Sepolia) tokens pass scan.
            clean_bin = root / "clean-bin"
            clean_bin.write_bytes(
                b"PqaiEthereumView daisugi.fyi cloak_tacit_review starfish "
                b"cloak_seal_registry sealpool.app cloak_zama_status ZamaWalletEngine\n"
            )
            self.assertEqual(vpe.scan_bytes_for_preview_leaks(clean_bin, "clean-bin"), [])

            # Aztec, dev flags, helper binaries, and mainnet unlock flags MUST be rejected.
            for token in (
                b"cloak_dev_private_funds",
                b"dev-private-funds",
                b"cloak-aztec-helper",
                b"@aztec-labs",
                b"@aztec-foundation",
                b"barretenberg",
                b"aztec-pxe",
                b"AztecWalletView",
                b"AztecWalletEngine",
                b"cloak_aztec_mainnet_audited",
                b"cloak_seal_helper",
                b"cloak_seal_mainnet_audited",
                b"cloak_zama_mainnet_audited",
            ):
                bad_bin = root / f"bad-{token.decode('ascii', errors='ignore').replace('/', '_')}"
                bad_bin.write_bytes(b"prefix " + token + b" suffix\n")
                hits = vpe.scan_bytes_for_preview_leaks(bad_bin, bad_bin.name)
                self.assertTrue(hits, f"Expected forbidden token {token!r} to be rejected")

    def test_bundle_forbids_aztec_and_dev_helpers_while_allowing_promoted_logos(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            app = Path(td) / "Cloak.app"
            (app / "Contents/MacOS").mkdir(parents=True)
            (app / "Contents/Resources/Logos").mkdir(parents=True)
            (app / "Contents/Resources/Logos/seal.png").write_bytes(b"PNG")
            (app / "Contents/Resources/Logos/tacit.png").write_bytes(b"PNG")
            (app / "Contents/Resources/Logos/aztec.png").write_bytes(b"PNG")
            (app / "Contents/MacOS/cloak-aztec-helper").write_bytes(b"elf")
            (app / "Contents/MacOS/cloak-wallet-testchain").write_bytes(b"elf")

            # Use a real mach-o binary or check path violations directly (missing RegentsCloak/cloak is expected here).
            violations = vpe.audit_bundle(app)
            joined = "\n".join(violations)
            self.assertIn("aztec.png", joined)
            self.assertIn("cloak-aztec-helper", joined)
            self.assertIn("cloak-wallet-testchain", joined)
            self.assertNotIn("seal.png", joined)
            self.assertNotIn("tacit.png", joined)


if __name__ == "__main__":
    unittest.main()
