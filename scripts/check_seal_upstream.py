#!/usr/bin/env python3
"""Deterministic upstream drift checker for Polylog-Labs/seal-mono-repo.

Compares Cloak's pinned upstream commit (`scripts/build_seal_dev_runtime.sh`) and
Sepolia deployment constants (`core/crates/cloak-core/src/seal.rs`) against a local
clone of `Polylog-Labs/seal-mono-repo` (optionally running `git fetch origin`).

Usage:
  python3 scripts/check_seal_upstream.py --repo /path/to/seal-mono-repo [--fetch]
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BUILD_SCRIPT = ROOT / "scripts" / "build_seal_dev_runtime.sh"
SEAL_RS = ROOT / "core" / "crates" / "cloak-core" / "src" / "seal.rs"


def read_pinned_commit() -> str:
    text = BUILD_SCRIPT.read_text(encoding="utf-8")
    m = re.search(r'^PINNED_COMMIT="([0-9a-f]{40})"$', text, re.MULTILINE)
    if not m:
        raise RuntimeError(f"Could not find PINNED_COMMIT in {BUILD_SCRIPT}")
    return m.group(1)


def read_cloak_sepolia_pins() -> dict[str, str]:
    text = SEAL_RS.read_text(encoding="utf-8")
    out: dict[str, str] = {}
    for name in ("SEPOLIA_POOL", "SEPOLIA_RFQ_ADAPTER"):
        m = re.search(rf'pub const {name}: &str = "(0x[0-9a-fA-F]{{40}})";', text)
        if m:
            out[name] = m.group(1).lower()
    m_blk = re.search(r"pub const SEPOLIA_DEPLOYMENT_BLOCK: u64 = ([0-9_]+);", text)
    if m_blk:
        out["SEPOLIA_DEPLOYMENT_BLOCK"] = m_blk.group(1).replace("_", "")
    return out


def check_upstream(repo: Path, do_fetch: bool) -> int:
    if do_fetch:
        subprocess.run(["git", "-C", str(repo), "fetch", "origin", "--prune"], check=True)
    pinned = read_pinned_commit()
    ref = "origin/main" if subprocess.run(
        ["git", "-C", str(repo), "rev-parse", "--verify", "origin/main"],
        capture_output=True,
    ).returncode == 0 else "HEAD"
    head = subprocess.check_output(["git", "-C", str(repo), "rev-parse", ref], text=True).strip()

    cfg_path = repo / "config" / "sepolia" / "testnet-config.json"
    cfg = json.loads(cfg_path.read_text(encoding="utf-8"))
    cloak_pins = read_cloak_sepolia_pins()
    pool_ok = cfg["sealPool"]["pool"].lower() == cloak_pins.get("SEPOLIA_POOL")
    rfq_ok = cfg["sealPool"]["rfqAdapter"].lower() == cloak_pins.get("SEPOLIA_RFQ_ADAPTER")
    blk_ok = str(cfg["sealPool"]["deploymentBlock"]) == cloak_pins.get("SEPOLIA_DEPLOYMENT_BLOCK")

    commits_behind: list[str] = []
    if head != pinned:
        out = subprocess.check_output(
            ["git", "-C", str(repo), "log", "--oneline", f"{pinned}..{head}"],
            text=True,
        ).strip()
        if out:
            commits_behind = out.splitlines()

    report = {
        "pinnedCommit": pinned,
        "upstreamHead": head,
        "upToDate": head == pinned,
        "commitsBehindCount": len(commits_behind),
        "commitsBehindSample": commits_behind[:10],
        "sepoliaPinsMatch": pool_ok and rfq_ok and blk_ok,
        "checks": {
            "pool": pool_ok,
            "rfqAdapter": rfq_ok,
            "deploymentBlock": blk_ok,
        },
    }
    print(json.dumps(report, indent=2))
    if not report["sepoliaPinsMatch"]:
        print("SEAL_UPSTREAM_PIN_DRIFT_DETECTED", file=sys.stderr)
        return 2
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Check Cloak SEAL pins against Polylog-Labs/seal-mono-repo.")
    parser.add_argument("--repo", type=Path, required=True, help="Local clone of Polylog-Labs/seal-mono-repo")
    parser.add_argument("--fetch", action="store_true", help="Run git fetch origin before comparing")
    args = parser.parse_args()
    return check_upstream(args.repo, args.fetch)


if __name__ == "__main__":
    raise SystemExit(main())
