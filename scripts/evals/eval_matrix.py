#!/usr/bin/env python3
"""Structured evaluation gate tracker for Cloak's 7 deliberately unresolved decisions.

Ensures no decision is marked decided without explicit, reproducible empirical artifacts.
Usage:
  python3 scripts/evals/eval_matrix.py --list
  python3 scripts/evals/eval_matrix.py --decision q8 --json
"""
from __future__ import annotations

import argparse
import json
import sys

DECISIONS: dict[str, dict[str, object]] = {
    "q8": {
        "title": "fx vs. Pi guest runner",
        "status": "unresolved_pending_evidence",
        "required_metrics": [
            "equivalent_end_to_end_task_pass_rate",
            "extension_compatibility_matrix",
            "mid_run_cancellation_latency_ms",
            "crash_recovery_parity",
            "isolation_parity_verified",
            "sustained_multi_phase_memory_mib_via_bench_memory_live_tree",
        ],
    },
    "q15": {
        "title": "Keep nano-worker?",
        "status": "unresolved_pending_evidence",
        "required_metrics": [
            "supported_hardware_quality_scores",
            "sustained_tokens_per_sec",
            "ttft_ms",
            "peak_and_steady_memory_mib",
            "energy_and_thermal_impact",
            "vision_and_tool_parity",
            "maintenance_cost_assessment",
        ],
    },
    "q16": {
        "title": "Smaller local prompt rewriter?",
        "status": "unresolved_pending_evidence",
        "required_metrics": [
            "heldout_stylometric_privacy_gain",
            "code_and_identifier_exact_preservation_rate",
            "structured_json_yaml_preservation_rate",
            "latency_and_memory_delta_mib",
        ],
    },
    "q20": {
        "title": "Paid P2P seeding",
        "status": "unresolved_pending_evidence",
        "required_metrics": [
            "distribution_demand_evidence",
            "metering_and_settlement_cost_ratio",
            "sybil_and_fraud_resistance_model",
            "tor_non_torrent_boundary_preserved",
        ],
    },
    "q27_q42": {
        "title": "Native prover/sidecar migrations (note: rapidsnark is C++/assembly, not pure Rust)",
        "status": "unresolved_pending_evidence",
        "required_metrics": [
            "protocol_conformance_suite",
            "upstream_change_burden",
            "measured_memory_size_latency_gains",
            "cross_platform_packaging_parity",
        ],
    },
    "q48": {
        "title": "Wallet prototype graduation order",
        "status": "unresolved_pending_evidence",
        "required_metrics": [
            "clean_device_backup_restore_verified",
            "clear_signing_and_tx_construction_verified",
            "interrupted_tx_and_restart_reconciliation",
            "chain_reorg_handling_verified",
            "runtime_pack_integrity_and_external_review",
        ],
    },
    "q57": {
        "title": "Apple App Attest partnership",
        "status": "unresolved_pending_evidence",
        "required_metrics": [
            "explicit_upstream_verifier_support",
            "platform_eligibility_terms",
            "validated_end_to_end_attestation_integration",
        ],
    },
}


def main() -> int:
    ap = argparse.ArgumentParser(description="Inspect evaluation gates for Cloak's 7 unresolved decisions")
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--decision", choices=sorted(DECISIONS.keys()))
    ap.add_argument("--json", action="store_true")
    args = ap.parse_args()

    payload = DECISIONS[args.decision] if args.decision else DECISIONS
    if args.json:
        print(json.dumps(payload, indent=2))
    elif args.decision:
        d = DECISIONS[args.decision]
        print(f"{args.decision}: {d['title']} [{d['status']}]")
        for m in d["required_metrics"]:  # type: ignore[union-attr]
            print(f"  - {m}")
    else:
        for k, d in DECISIONS.items():
            print(f"{k:8s} [{d['status']}] {d['title']} ({len(d['required_metrics'])} required gates)")  # type: ignore[arg-type]
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
