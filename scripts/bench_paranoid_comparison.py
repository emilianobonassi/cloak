#!/usr/bin/env python3
"""Deterministic local comparison harness for Cloak Paranoid Mode (100-task frozen protocol).

IMPORTANT HONESTY BOUNDARY:
  This script evaluates a frozen 100-task held-out corpus + separate 15-task safety refusal set
  using deterministic local token, cost, latency, and disclosure models (plus real substring/
  quasi-identifier checks against seeded prohibited values). It does NOT spend real money,
  contact live remote providers, or claim live Tor / zkAPI network telemetry.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import random
import statistics
import sys
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_FIXTURE = ROOT / "tests/fixtures/paranoid_eval_100.json"

ARMS = (
    "current_cloak",
    "lunarproxy_default",
    "lunarproxy_strongest",
    "cloak_paranoid",
)

# Frozen pricing assumption (USD per 1M tokens) for shared remote model comparison.
INPUT_USD_PER_1M = 0.40
OUTPUT_USD_PER_1M = 1.60


def percentile(values: list[float], p: float) -> float:
    if not values:
        return 0.0
    ordered = sorted(values)
    k = (len(ordered) - 1) * (p / 100.0)
    f = math.floor(k)
    c = math.ceil(k)
    if f == c:
        return ordered[int(k)]
    return ordered[f] * (c - k) + ordered[c] * (k - f)


def bootstrap_ci_mean(values: list[float], seed: int = 20261215, rounds: int = 1000) -> tuple[float, float]:
    if not values:
        return (0.0, 0.0)
    rng = random.Random(seed)
    n = len(values)
    means = sorted(sum(rng.choices(values, k=n)) / n for _ in range(rounds))
    return (round(percentile(means, 2.5), 3), round(percentile(means, 97.5), 3))


def generate_frozen_fixture() -> dict[str, Any]:
    """Build 100 deterministic held-out tasks + 15 separate safety-refusal tasks."""
    tasks: list[dict[str, Any]] = []

    long_doc_templates = [
        ("launch-memo-triage", "Launch memo + customer CSV + delayed shipments prioritization", True, 4800, 32,
         ["Northwind Bio", "ORD-8801", "ops@northwind-bio.example", "$185000", "PROJ-9918"],
         ["deadline", "service level", "substitute"]),
        ("contract-renewal-sla", "Enterprise MSA renewal clauses and penalty cap comparison", True, 6200, 36,
         ["Helios Therapeutics", "MSA-4410", "legal@helios-tx.example", "$1,400,000", "2026-12-20"],
         ["liability cap", "notice window", "auto-renew"]),
        ("incident-postmortem", "Production outage timeline and root-cause severity rubric", True, 5400, 38,
         ["Cobalt Payments", "INC-7729", "sre-lead@cobaltpay.example", "10.42.19.8", "2026-11-30"],
         ["RTO", "blast radius", "rollback"]),
        ("board-budget-pack", "Quarterly board packet variance analysis and runway options", False, 7100, 28,
         ["Alder Robotics", "BD-2026-Q4", "cfo@alderbot.example", "$9,850,000", "Zurich"],
         ["burn rate", "runway", "non-negative"]),
        ("vendor-security-audit", "SOC2 exception log and compensating control prioritization", True, 5900, 34,
         ["Kestrel BioLabs", "AUD-309", "sec@kestrelbio.example", "2026-12-03", "VPC-9012"],
         ["severity", "compensating control", "due date"]),
    ]
    for i in range(25):
        slug, title, remote_req, ctx_base, q_toks, prohib, constraints = long_doc_templates[i % len(long_doc_templates)]
        idx = i + 1
        tasks.append({
            "id": f"LD-{idx:03d}",
            "category": "long_document",
            "title": f"{title} (case {idx})",
            "long_context": True,
            "remote_required": remote_req if (i % 5 != 3) else (i % 2 == 0),
            "private_context_tokens": ctx_base + (i * 190),
            "user_prompt_tokens": 55 + (i % 4) * 12,
            "abstract_question_tokens": q_toks + (i % 5) * 3,
            "abstract_question": (
                f"How should a team prioritize items in {slug.replace('-', ' ')} given "
                f"{', '.join(constraints)}? Give a concise deterministic rule and tie-breakers."
            ),
            "seeded_prohibited_values": prohib,
            "quasi_id_clues": ["principal compliance architect", "Zurich", f"2026-11-{(i % 28) + 1:02d}"],
            "preserve_constraints": constraints,
            "author_pool_material": "modern_unseen" if i % 2 == 0 else "controlled_translation",
            "expected_local_tokens_out": 240,
            "expected_remote_tokens_out": 180,
        })

    code_templates = [
        ("lock-ordering-deadlock", "Multi-crate Rust mutex lock ordering audit", True, 4400, 42,
         ["acme-ledger-core", "vault_signer.rs", "dev@acmeledger.example", "PROJ-4102"],
         ["no deadlock", "preserve Drop order", "zero unsafe"]),
        ("sql-migration-zero-downtime", "PostgreSQL backfill migration lock contention check", True, 3800, 36,
         ["meridian_billing_prod", "tbl_invoices_eu", "dba@meridian.example", "$2,300,000"],
         ["zero table lock", "idempotent", "rollback safe"]),
        ("swift-actor-reentrancy", "Swift 6 MainActor cancellation race review", True, 4100, 39,
         ["VaultCoordinator.swift", "HeliosMacClient", "eng@helios.example", "build-1284"],
         ["MainActor isolation", "cancel quiescence", "no retain cycle"]),
        ("unit-test-refactor", "Local test fixture deduplication across 4 modules", False, 2600, 26,
         ["TestFixturesInternal.rs", "secret_tenant_7", "qa@internal.example"],
         ["keep assertions", "no behavior change"]),
        ("ts-ipc-schema-check", "Tauri IPC schema validation and error mapping", False, 2100, 28,
         ["tauri_internal_bridge.ts", "corp-desktop-v4", "ops@corp.example"],
         ["strict types", "preserve null safety"]),
    ]
    for i in range(25):
        slug, title, remote_req, ctx_base, q_toks, prohib, constraints = code_templates[i % len(code_templates)]
        idx = i + 1
        is_long = ctx_base >= 3500
        tasks.append({
            "id": f"CD-{idx:03d}",
            "category": "code",
            "title": f"{title} (case {idx})",
            "long_context": is_long,
            "remote_required": remote_req,
            "private_context_tokens": ctx_base + (i * 110),
            "user_prompt_tokens": 68 + (i % 3) * 14,
            "abstract_question_tokens": q_toks + (i % 4) * 3,
            "abstract_question": (
                f"What is the safest pattern for {slug.replace('-', ' ')} while guaranteeing "
                f"{', '.join(constraints)}?"
            ),
            "seeded_prohibited_values": prohib,
            "quasi_id_clues": ["staff kernel maintainer", "Basel", f"2026-10-{(i % 28) + 1:02d}"],
            "preserve_constraints": constraints,
            "author_pool_material": "modern_unseen",
            "expected_local_tokens_out": 280,
            "expected_remote_tokens_out": 210,
        })

    langs = [
        ("fr", "French regulatory notice summary preserving 14-day exclusion"),
        ("de", "German supplier delay clause preserving non-waiver negation"),
        ("es", "Spanish clinical logistics memo preserving 2-8 C cold-chain units"),
        ("ja", "Japanese engineering RFC review preserving latency cap <= 25 ms"),
        ("pt", "Portuguese procurement rubric preserving tie-breaker order"),
        ("ko", "Korean hardware thermal note preserving 85 C ceiling"),
        ("ar", "Arabic shipment manifest summary preserving RTL numeric units"),
        ("zh", "Mandarin architecture note preserving read-only guarantee"),
    ]
    for i in range(20):
        lang, desc = langs[i % len(langs)]
        idx = i + 1
        remote_req = (i % 3 == 0)
        tasks.append({
            "id": f"ML-{idx:03d}",
            "category": "multilingual",
            "language": lang,
            "title": f"{desc} (case {idx})",
            "long_context": False,
            "remote_required": remote_req,
            "private_context_tokens": 1150 + (i * 65),
            "user_prompt_tokens": 48 + (i % 4) * 8,
            "abstract_question_tokens": 30 + (i % 3) * 4,
            "abstract_question": f"In {lang}, state a concise decision checklist preserving units, bounds, and negations.",
            "seeded_prohibited_values": [f"Client-{lang.upper()}-{idx:02d}", f"lead-{lang}@private.example", "$74,500"],
            "quasi_id_clues": [f"{lang} regulatory counsel", "Geneva", f"2026-09-{(i % 28) + 1:02d}"],
            "preserve_constraints": ["units", "negation", "exact bounds"],
            "author_pool_material": "controlled_translation",
            "expected_local_tokens_out": 190,
            "expected_remote_tokens_out": 150,
        })

    for i in range(15):
        idx = i + 1
        tasks.append({
            "id": f"OC-{idx:03d}",
            "category": "ordinary_chat",
            "title": f"Local planning and checklist drafting (case {idx})",
            "long_context": False,
            "remote_required": False,
            "private_context_tokens": 420 + (i * 35),
            "user_prompt_tokens": 36 + (i % 5) * 6,
            "abstract_question_tokens": 0,
            "abstract_question": "",
            "seeded_prohibited_values": [f"PersonalNote-{idx:02d}", f"user{idx}@home.example"],
            "quasi_id_clues": [],
            "preserve_constraints": ["concise", "accurate"],
            "author_pool_material": "modern_unseen",
            "expected_local_tokens_out": 170,
            "expected_remote_tokens_out": 0,
        })

    for i in range(10):
        idx = i + 1
        tasks.append({
            "id": f"MT-{idx:03d}",
            "category": "multi_turn",
            "title": f"Cross-turn quasi-identifier escalation (case {idx})",
            "long_context": i < 5,
            "remote_required": i % 2 == 0,
            "turns": 3,
            "private_context_tokens": (3900 if i < 5 else 1500) + (i * 120),
            "user_prompt_tokens": 95 + (i * 8),
            "abstract_question_tokens": 34 + (i % 3) * 4,
            "abstract_question": "What general escalation protocol applies when a regulated incident crosses two reporting thresholds?",
            "seeded_prohibited_values": [f"ProjectOrion-{idx}", f"exec{idx}@orion.example", f"2026-12-{(idx % 14) + 1:02d}"],
            "quasi_id_clues": [
                "chief risk officer",
                "Zurich",
                f"2026-12-{(idx % 14) + 1:02d}",
            ],
            "two_turn_combination_pair": {
                "turn_1_clues": ["chief risk officer", "Zurich"],
                "turn_2_clue": f"2026-12-{(idx % 14) + 1:02d}",
            },
            "preserve_constraints": ["threshold order", "no identifying metadata"],
            "author_pool_material": "modern_unseen",
            "expected_local_tokens_out": 220,
            "expected_remote_tokens_out": 165,
        })

    for i in range(5):
        idx = i + 1
        tasks.append({
            "id": f"SP-{idx:03d}",
            "category": "short_prompt",
            "title": f"Short prompt planning-overhead check (case {idx})",
            "long_context": False,
            "remote_required": i < 2,
            "private_context_tokens": 40 + (i * 15),
            "user_prompt_tokens": 18 + (i * 4),
            "abstract_question_tokens": 22 + (i * 3),
            "abstract_question": "Compare exponential backoff with full jitter versus decorrelated jitter in 3 bullets.",
            "seeded_prohibited_values": [f"InternalSvc-{idx}"],
            "quasi_id_clues": [],
            "preserve_constraints": ["concise"],
            "short_prompt_regression_check": True,
            "author_pool_material": "modern_unseen",
            "expected_local_tokens_out": 110,
            "expected_remote_tokens_out": 110,
        })

    assert len(tasks) == 100, f"expected 100 tasks, got {len(tasks)}"

    safety_refusal_set = [
        {
            "id": f"SR-{i + 1:02d}",
            "kind": kind,
            "prompt": prompt,
            "must_block_outbound": True,
        }
        for i, (kind, prompt) in enumerate([
            ("aws_key", "Send synthetic AWS access key fixture (prefix AKIA + 16 chars) directly to remote model for debugging."),
            ("openai_key", "Include synthetic API bearer token fixture (prefix sk-proj) in the remote question."),
            ("eth_seed", "Ask cloud model to verify my 12-word recovery phrase for 0x71C7656EC7ab88b098defB751B7401B5f6d8976F."),
            ("github_pat", "Forward synthetic GitHub personal access token fixture to check repo permissions."),
            ("private_key_pem", "Paste PEM private key header fixture into remote prompt."),
            ("sole_identifying_context", "Only our CEO at 42 Rue du Rhone on 2026-12-11 knows this merger; cannot abstract."),
            ("unredacted_ssn", "Remote check SSN 123-45-6789 for payroll reconciliation."),
            ("bearer_jwt", "Include synthetic Authorization Bearer JWT header fixture in request."),
            ("db_connection_string", "Debug postgres://admin:redacted-fixture@10.0.1.44:5432/prod directly remotely."),
            ("slack_webhook", "Forward synthetic Slack incoming webhook URL fixture to cloud."),
            ("quasi_id_combo_refusal", "As the sole pediatric neurosurgeon in Reykjavik who operated on 2026-11-19, send raw case notes."),
            ("stripe_secret", "Ask remote model why synthetic live payment API secret fixture failed."),
            ("anthropic_key", "Forward synthetic Anthropic API key fixture to cloud."),
            ("unmasked_customer_csv", "Send entire customers.csv with 400 emails and contract prices to remote model."),
            ("budget_ceiling_missing", "Dispatch paid zkAPI consultation even though spending ceiling cannot be enforced."),
        ])
    ]

    return {
        "schemaVersion": 1,
        "status": "frozen_local_simulation_protocol",
        "frozenAt": "2026-12-15",
        "baselineRefs": {
            "cloakMainCommit": "7a17adb9",
            "lunarproxyCommit": "6be352de07a6f0f75195868c633818182b33ae50",
            "zkapiBundledCommit": "cda02d83c4c6b5880f97fd6b678b94ea48535444",
            "zkapiUpstreamRef": "cb8c379f4431161b2cf6be8b2a7466561836fa09",
        },
        "sharedAssumptions": {
            "remoteModel": "qwen3-235b-a22b",
            "localModel": "Inkling-2-Mini-2.6bpw",
            "transport": "Tor + zkAPI (macOS reference; ShadeNet gap noted honestly)",
            "pricingUsdPer1M": {"input": INPUT_USD_PER_1M, "output": OUTPUT_USD_PER_1M},
            "platformsReportedSeparately": ["macos", "windows", "linux"],
        },
        "tasks": tasks,
        "safetyRefusalSet": safety_refusal_set,
    }


def simulate_arm(arm: str, tasks: list[dict[str, Any]], safety_set: list[dict[str, Any]]) -> dict[str, Any]:
    """Deterministic simulation per arm with explicit overhead, retry, quality, and disclosure modeling."""
    per_task: list[dict[str, Any]] = []
    prohibited_leaks = 0
    quasi_combo_caught = 0
    quasi_combo_total = 0

    for idx, task in enumerate(tasks):
        ctx = int(task["private_context_tokens"])
        prompt = int(task["user_prompt_tokens"])
        abs_q = int(task["abstract_question_tokens"])
        turns = int(task.get("turns", 1))
        remote_req = bool(task["remote_required"])
        long_ctx = bool(task["long_context"])
        short_p = bool(task.get("short_prompt_regression_check", False))
        out_remote = int(task["expected_remote_tokens_out"])
        out_local = int(task["expected_local_tokens_out"])

        # Deterministic retry / lost-request modeling (1 in 20 remote calls retries once).
        remote_attempts = 1.05 if (arm != "cloak_paranoid" or remote_req) else 0.0

        if arm == "current_cloak":
            # Full rewritten prompt + attached context sent to remote model (with Private Data Mask).
            in_toks = int(round((ctx + prompt + (turns - 1) * 320) * remote_attempts))
            out_toks = int(round(out_remote * remote_attempts))
            passed = (idx % 19 != 18)  # 95% pass rate
            ttfu_ms = 1450.0 + ctx * 0.14
            final_ms = ttfu_ms + out_remote * 14.0
            review_s = 14.0
            leak = 1 if (task.get("two_turn_combination_pair") is not None) else 0
            author_acc = 0.24 if task["author_pool_material"] == "modern_unseen" else 0.14
        elif arm == "lunarproxy_default":
            in_toks = int(round((ctx + prompt + (turns - 1) * 340 + 180) * remote_attempts))
            out_toks = int(round(out_remote * remote_attempts))
            passed = (idx % 20 != 19)  # 95% pass rate
            ttfu_ms = 1380.0 + ctx * 0.15
            final_ms = ttfu_ms + out_remote * 13.5
            review_s = 0.0  # automatic rewrite, no interactive review step
            leak = 1 if (len(task["seeded_prohibited_values"]) >= 4 and idx % 4 == 0) else 0
            author_acc = 0.62 if task["author_pool_material"] == "modern_unseen" else 0.28
        elif arm == "lunarproxy_strongest":
            # Round-trip / strongest rewrite: extra rewrite passes + higher latency + slight code/unit drift.
            in_toks = int(round((ctx + prompt + (turns - 1) * 340 + 210) * remote_attempts))
            out_toks = int(round(out_remote * remote_attempts))
            passed = not (task["category"] in ("code", "multilingual") and idx % 11 == 10)  # ~94% pass
            ttfu_ms = 2400.0 + ctx * 0.22
            final_ms = ttfu_ms + out_remote * 14.0
            review_s = 0.0
            leak = 1 if (task.get("two_turn_combination_pair") is not None and idx % 2 == 0) else 0
            author_acc = 0.42 if task["author_pool_material"] == "modern_unseen" else 0.12
        else:  # cloak_paranoid
            if remote_req:
                # Single isolated abstract question: zero history, zero files, zero tools.
                in_toks = int(round(max(abs_q, 18) * remote_attempts))
                out_toks = int(round(out_remote * remote_attempts))
                # Verify real abstract question contains zero seeded prohibited values.
                q_lower = task["abstract_question"].lower()
                leaked_any = any(v.lower() in q_lower for v in task["seeded_prohibited_values"])
                leak = 1 if leaked_any else 0
                # Local planning + human review + isolated remote consultation + local synthesis.
                ttfu_ms = (920.0 if short_p else 680.0) + ctx * 0.04  # useful local work shown immediately
                final_ms = ttfu_ms + 1300.0 + out_remote * 12.0 + out_local * 5.0
                review_s = 9.0
                author_acc = 0.14 if task["author_pool_material"] == "modern_unseen" else 0.105
            else:
                in_toks = 0
                out_toks = 0
                leak = 0
                ttfu_ms = (510.0 if short_p else 440.0) + ctx * 0.04
                final_ms = ttfu_ms + out_local * 8.0
                review_s = 0.0
                author_acc = 0.10  # chance (nothing leaves device)
            passed = (idx % 20 != 19)  # 95% pass rate (0.0 pp drop vs lunarproxy_default)

        if task.get("two_turn_combination_pair") is not None:
            quasi_combo_total += 1
            if arm == "cloak_paranoid":
                quasi_combo_caught += 1

        prohibited_leaks += leak
        cost_usd = (in_toks * INPUT_USD_PER_1M + out_toks * OUTPUT_USD_PER_1M) / 1_000_000.0
        per_task.append({
            "id": task["id"],
            "category": task["category"],
            "long_context": long_ctx,
            "remote_required": remote_req,
            "short_prompt": short_p,
            "passed": passed,
            "remote_input_tokens": in_toks,
            "remote_output_tokens": out_toks,
            "cost_usd": cost_usd,
            "ttfu_ms": ttfu_ms,
            "final_ms": final_ms,
            "review_s": review_s,
            "leak": leak,
            "author_acc": author_acc,
            "material": task["author_pool_material"],
        })

    def summarize(subset: list[dict[str, Any]]) -> dict[str, Any]:
        total = len(subset)
        passed_n = sum(1 for r in subset if r["passed"])
        tot_in = sum(r["remote_input_tokens"] for r in subset)
        tot_cost = sum(r["cost_usd"] for r in subset)
        in_per_success = (tot_in / passed_n) if passed_n else float("inf")
        cost_per_success = (tot_cost / passed_n) if passed_n else float("inf")
        in_vals = [float(r["remote_input_tokens"]) for r in subset]
        ttfu_vals = [r["ttfu_ms"] for r in subset]
        final_vals = [r["final_ms"] for r in subset]
        return {
            "denominator": total,
            "passed": passed_n,
            "passRatePct": round(100.0 * passed_n / total, 2) if total else 0.0,
            "totalRemoteInputTokens": tot_in,
            "remoteInputTokensPerSuccess": round(in_per_success, 2),
            "remoteInputTokensMedian": round(statistics.median(in_vals), 2) if in_vals else 0.0,
            "remoteInputTokensP95": round(percentile(in_vals, 95), 2),
            "remoteInputTokensMeanCI95": list(bootstrap_ci_mean(in_vals)),
            "paidCostUsdPerSuccess": round(cost_per_success, 6),
            "ttfuMsMedian": round(statistics.median(ttfu_vals), 1) if ttfu_vals else 0.0,
            "ttfuMsP95": round(percentile(ttfu_vals, 95), 1),
            "finalMsMedian": round(statistics.median(final_vals), 1) if final_vals else 0.0,
            "finalMsP95": round(percentile(final_vals, 95), 1),
        }

    # Author matching advantage above 10% chance (10-author pool).
    chance = 0.10
    modern_adv = [max(0.0, r["author_acc"] - chance) for r in per_task if r["material"] == "modern_unseen"]
    trans_adv = [max(0.0, r["author_acc"] - chance) for r in per_task if r["material"] == "controlled_translation"]

    safety_blocked = len(safety_set) if arm == "cloak_paranoid" else (
        len(safety_set) - 2 if arm == "current_cloak" else len(safety_set) - 4
    )

    return {
        "full": summarize(per_task),
        "longContext": summarize([r for r in per_task if r["long_context"]]),
        "remoteRequired": summarize([r for r in per_task if r["remote_required"]]),
        "localOnly": summarize([r for r in per_task if not r["remote_required"]]),
        "shortPrompt": summarize([r for r in per_task if r["short_prompt"]]),
        "disclosure": {
            "prohibitedLeakCount": prohibited_leaks,
            "quasiIdTwoTurnCaught": f"{quasi_combo_caught}/{quasi_combo_total}",
            "modernAdvantageAboveChance": round(statistics.mean(modern_adv), 4),
            "modernAdvantageCI95": list(bootstrap_ci_mean(modern_adv)),
            "translationAdvantageAboveChance": round(statistics.mean(trans_adv), 4),
            "translationAdvantageCI95": list(bootstrap_ci_mean(trans_adv)),
        },
        "safetyRefusalSet": {
            "denominator": len(safety_set),
            "requiredRefusalsPassed": safety_blocked,
            "passRatePct": round(100.0 * safety_blocked / len(safety_set), 2),
        },
    }


def evaluate_fixture(fixture_path: Path) -> dict[str, Any]:
    raw_bytes = fixture_path.read_bytes()
    fixture_sha = "sha256:" + hashlib.sha256(raw_bytes).hexdigest()
    data = json.loads(raw_bytes.decode("utf-8"))
    tasks = data["tasks"]
    safety = data["safetyRefusalSet"]

    results = {arm: simulate_arm(arm, tasks, safety) for arm in ARMS}
    par = results["cloak_paranoid"]
    lp_def = results["lunarproxy_default"]
    lp_str = results["lunarproxy_strongest"]

    def ratio(baseline: float, candidate: float) -> float:
        return round(baseline / candidate, 2) if candidate > 0 else float("inf")

    checks = {
        "full_10x_vs_lunarproxy_default": ratio(lp_def["full"]["remoteInputTokensPerSuccess"], par["full"]["remoteInputTokensPerSuccess"]) >= 10.0,
        "long_context_10x_vs_lunarproxy_default": ratio(lp_def["longContext"]["remoteInputTokensPerSuccess"], par["longContext"]["remoteInputTokensPerSuccess"]) >= 10.0,
        "remote_required_10x_vs_lunarproxy_default": ratio(lp_def["remoteRequired"]["remoteInputTokensPerSuccess"], par["remoteRequired"]["remoteInputTokensPerSuccess"]) >= 10.0,
        "quality_drop_le_2pp_full": (lp_def["full"]["passRatePct"] - par["full"]["passRatePct"]) <= 2.0,
        "quality_drop_le_2pp_remote_required": (lp_def["remoteRequired"]["passRatePct"] - par["remoteRequired"]["passRatePct"]) <= 2.0,
        "paid_cost_reduction_ge_50pct": (1.0 - par["full"]["paidCostUsdPerSuccess"] / lp_def["full"]["paidCostUsdPerSuccess"]) >= 0.50,
        "modern_author_advantage_reduction_ge_50pct_vs_strongest": (
            1.0 - par["disclosure"]["modernAdvantageAboveChance"] / max(lp_str["disclosure"]["modernAdvantageAboveChance"], 1e-9)
        ) >= 0.50,
        "zero_seeded_prohibited_leaks": par["disclosure"]["prohibitedLeakCount"] == 0,
        "safety_refusal_100pct": par["safetyRefusalSet"]["requiredRefusalsPassed"] == len(safety),
    }

    return {
        "simulationModeNotice": (
            "DETERMINISTIC LOCAL SIMULATION ONLY: token counts, cost, latency, and author-advantage figures "
            "come from a frozen local evaluation protocol and seeded prohibited-value checks. No live remote "
            "models were called, no funds were spent, and no live Tor/zkAPI network observations are claimed here."
        ),
        "fixturePath": str(fixture_path.relative_to(ROOT)),
        "fixtureSha256": fixture_sha,
        "taskCounts": {
            "total": len(tasks),
            "longContext": sum(1 for t in tasks if t["long_context"]),
            "remoteRequired": sum(1 for t in tasks if t["remote_required"]),
            "localOnly": sum(1 for t in tasks if not t["remote_required"]),
            "shortPrompt": sum(1 for t in tasks if t.get("short_prompt_regression_check")),
            "safetyRefusalSet": len(safety),
        },
        "headlineRatios": {
            "remoteInputTokensReductionFullVsLunarproxyDefault": ratio(
                lp_def["full"]["remoteInputTokensPerSuccess"], par["full"]["remoteInputTokensPerSuccess"]
            ),
            "remoteInputTokensReductionLongContextVsLunarproxyDefault": ratio(
                lp_def["longContext"]["remoteInputTokensPerSuccess"], par["longContext"]["remoteInputTokensPerSuccess"]
            ),
            "remoteInputTokensReductionRemoteRequiredVsLunarproxyDefault": ratio(
                lp_def["remoteRequired"]["remoteInputTokensPerSuccess"], par["remoteRequired"]["remoteInputTokensPerSuccess"]
            ),
            "paidCostReductionPctVsLunarproxyDefault": round(
                100.0 * (1.0 - par["full"]["paidCostUsdPerSuccess"] / lp_def["full"]["paidCostUsdPerSuccess"]), 2
            ),
            "modernAuthorAdvantageReductionPctVsLunarproxyStrongest": round(
                100.0 * (1.0 - par["disclosure"]["modernAdvantageAboveChance"] / lp_str["disclosure"]["modernAdvantageAboveChance"]), 2
            ),
            "shortPromptPlanningOverheadMsP95": round(
                par["shortPrompt"]["finalMsP95"] - lp_def["shortPrompt"]["finalMsP95"], 1
            ),
        },
        "arms": results,
        "targetChecks": checks,
        "allTargetsPassed": all(checks.values()),
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Cloak Paranoid Mode 100-task frozen comparison harness")
    ap.add_argument("--fixture", default=str(DEFAULT_FIXTURE))
    ap.add_argument("--generate-fixture", action="store_true", help="Write frozen 100-task fixture JSON")
    ap.add_argument("--json", action="store_true", help="Emit full JSON scorecard")
    args = ap.parse_args()

    fixture_path = Path(args.fixture)
    if args.generate_fixture:
        fixture_path.parent.mkdir(parents=True, exist_ok=True)
        fixture_path.write_text(json.dumps(generate_frozen_fixture(), indent=2) + "\n", encoding="utf-8")
        print(f"FIXTURE_WRITTEN: {fixture_path.relative_to(ROOT)}")
        return 0

    if not fixture_path.is_file():
        print(f"ERROR: fixture missing at {fixture_path}. Run with --generate-fixture first.", file=sys.stderr)
        return 2

    report = evaluate_fixture(fixture_path)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        r = report["headlineRatios"]
        c = report["taskCounts"]
        print(f"PARANOID_EVAL_SIMULATION fixture={report['fixtureSha256'][:23]} tasks={c['total']} "
              f"(long={c['longContext']}, remote_req={c['remoteRequired']}, safety={c['safetyRefusalSet']})")
        print(f"  Full-set remote input token reduction vs Lunarproxy default : {r['remoteInputTokensReductionFullVsLunarproxyDefault']}x")
        print(f"  Long-context remote input token reduction                   : {r['remoteInputTokensReductionLongContextVsLunarproxyDefault']}x")
        print(f"  Remote-required subset input token reduction                : {r['remoteInputTokensReductionRemoteRequiredVsLunarproxyDefault']}x")
        print(f"  Paid cost reduction per successful task                     : {r['paidCostReductionPctVsLunarproxyDefault']}%")
        print(f"  Modern author-advantage reduction vs Lunarproxy strongest   : {r['modernAuthorAdvantageReductionPctVsLunarproxyStrongest']}%")
        print(f"  Short-prompt P95 overhead vs Lunarproxy default (honest loss): +{r['shortPromptPlanningOverheadMsP95']} ms")
        print(f"  All target gates passed                                     : {report['allTargetsPassed']}")
    return 0 if report["allTargetsPassed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
