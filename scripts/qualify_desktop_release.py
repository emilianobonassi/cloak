#!/usr/bin/env python3
"""Regents Cloak Common Desktop Release Contract & Workflow Superiority Gate.

Deterministic, fail-closed validator for observed clean-installer qualification
evidence across macOS, Windows 11, and Linux (Ubuntu 24.04 DEB, Fedora 41 RPM,
and x64 AppImage) covering Focus Workflows 1-3:

  - WF-1: Private AI for Coding
  - WF-2: Find, Download & Run Local Model
  - WF-3: Personal Agent Home + Daydreams Taskmarket

Enforces:
  1. All 6 required clean-installer build artifacts carry valid SHA-256 digests,
     matching release git SHA, OS-appropriate native auth, and PASS install/uninstall.
  2. Every (Workflow x OS) cell passes all 7 mandatory user-outcome stages
     (install, dependency_runtime_download, authentication, task_completion,
     cancellation, persistence, recovery) with non-placeholder observed evidence.
  3. Workflow-specific truthfulness & security invariants (NEAR full-response
     verify disclosure, external-agent trust boundary, Chutes E2EE honesty,
     confined cloak-share-worker, streaming smoke-v2, PolicyEpoch/ApprovalBindingV3,
     and native OS biometric approval).
  4. Superiority Gate: >= 2 measured wins across the 5 canonical dimensions with
     0 material regressions in any task-critical dimension on all 3 OSes, baselined
     against actual official clients.

Usage:
  python3 scripts/qualify_desktop_release.py path/to/qualification.json
  python3 scripts/qualify_desktop_release.py path/to/qualification.json --markdown
  python3 scripts/qualify_desktop_release.py path/to/qualification.json --json
  python3 scripts/qualify_desktop_release.py --init-template rc-manifest.json
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Any

SCHEMA_VERSION = "cloak.desktop.qualification.v1"

REQUIRED_OSES: tuple[str, ...] = ("macos", "windows", "linux")

REQUIRED_BUILDS: dict[str, dict[str, str]] = {
    "macos_arm64_dmg": {
        "os": "macos",
        "arch": "arm64",
        "packageFormat": "dmg",
        "authMechanism": "touch_id",
        "distroHint": "macOS 15+ (Apple Silicon)",
    },
    "windows_x64_nsis": {
        "os": "windows",
        "arch": "x86_64",
        "packageFormat": "nsis",
        "authMechanism": "windows_hello",
        "distroHint": "Windows 11 x64 (NSIS)",
    },
    "windows_x64_msi": {
        "os": "windows",
        "arch": "x86_64",
        "packageFormat": "msi",
        "authMechanism": "windows_hello",
        "distroHint": "Windows 11 x64 (MSI)",
    },
    "linux_ubuntu_2404_deb": {
        "os": "linux",
        "arch": "x86_64",
        "packageFormat": "deb",
        "authMechanism": "polkit",
        "distroHint": "Ubuntu 24.04 LTS (.deb)",
    },
    "linux_fedora_41_rpm": {
        "os": "linux",
        "arch": "x86_64",
        "packageFormat": "rpm",
        "authMechanism": "polkit",
        "distroHint": "Fedora 41+ (.rpm)",
    },
    "linux_x64_appimage": {
        "os": "linux",
        "arch": "x86_64",
        "packageFormat": "appimage",
        "authMechanism": "polkit",
        "distroHint": "Linux x64 (.AppImage)",
    },
}

REQUIRED_CELL_BUILDS_BY_OS: dict[str, tuple[str, ...]] = {
    "macos": ("macos_arm64_dmg",),
    "windows": ("windows_x64_nsis",),
    "linux": ("linux_ubuntu_2404_deb", "linux_fedora_41_rpm"),
}

REQUIRED_STAGES: tuple[str, ...] = (
    "install",
    "dependency_runtime_download",
    "authentication",
    "task_completion",
    "cancellation",
    "persistence",
    "recovery",
)

SUPERIORITY_DIMENSIONS: tuple[str, ...] = (
    "ease_of_use",
    "privacy_and_control",
    "speed_and_efficiency",
    "cost_and_reliability",
    "agent_usefulness",
)
ALWAYS_TASK_CRITICAL_DIMENSIONS: tuple[str, ...] = (
    "privacy_and_control",
    "cost_and_reliability",
)

VALID_STAGE_RESULTS = {"PASS", "FAIL", "PARTIAL", "UNVERIFIED"}
VALID_DIMENSION_OUTCOMES = {"win", "parity", "disclosed_tradeoff", "regression"}

SHA256_RE = re.compile(r"^[0-9a-fA-F]{64}$")
GIT_SHA_RE = re.compile(r"^[0-9a-fA-F]{7,40}$")
PLACEHOLDER_RE = re.compile(
    r"^(?:todo|tbd|n/?a|none|pending|unverified|not yet measured|placeholder|pass|ok|yes|good|better|faster|\.+|-+)$",
    re.IGNORECASE,
)

WORKFLOW_SPECS: dict[str, dict[str, Any]] = {
    "wf1_private_ai_coding": {
        "title": "WF-1: Private AI for Coding",
        "requiredRoutes": ("local", "near", "phala", "venice", "surplus", "opengradient"),
        "requiredBaselineIds": ("venice", "near"),
        "minOfficialBaselines": 2,
        "requiredChecks": (
            "nearFullResponseVerifyDisclosed",
            "externalAgentBoundaryDisclosed",
            "chutesE2eeHonest",
        ),
        "defaultSentence": (
            "For a developer running a local coding agent, Cloak improves privacy & control "
            "(local Secret Tripwire, reversible Private Data Mask, fail-closed Security Profiles, optional Tor), "
            "cost & reliability (SpendLedger caps and multi-rail switching without exposing raw provider keys), "
            "and agent usefulness (1-click wiring across 14 tools with tamper-evident receipts) compared with "
            "official provider web/API clients."
        ),
        "defaultBaselines": [
            {
                "id": "venice",
                "client": "Venice Web / API (official client with documented local storage/TEE/E2EE)",
                "versionOrDate": "UNVERIFIED",
                "taskParityNotes": "UNVERIFIED",
            },
            {
                "id": "near",
                "client": "NEAR AI Cloud official API / web client (complete-response signature verify)",
                "versionOrDate": "UNVERIFIED",
                "taskParityNotes": "UNVERIFIED",
            },
        ],
    },
    "wf2_local_model_lifecycle": {
        "title": "WF-2: Find, Download & Run Local Model",
        "requiredRoutes": (),
        "allowedBaselineIds": ("huggingface_cli", "ollama", "lm_studio"),
        "requiredBaselineIds": (),
        "minOfficialBaselines": 2,
        "requiredChecks": (
            "confinedShareWorkerVerified",
            "streamingSmokeV2Passed",
            "localOnlyModeGateVerified",
        ),
        "defaultSentence": (
            "For a user setting up private offline AI, Cloak improves ease of use (hardware-fit guidance, "
            "clear disk checks, 1-click start/stop/cancel and coding-agent wiring), privacy & control "
            "(strict Local only zero external egress with inline download mode toggle and SHA-256/Ed25519 verification), "
            "and reliability (confined P2P worker on all 3 OSes and streaming smoke-v2 verification) compared with "
            "manual Hugging Face CLI, Ollama, or LM Studio workflows."
        ),
        "defaultBaselines": [
            {
                "id": "ollama",
                "client": "Ollama official CLI / desktop",
                "versionOrDate": "UNVERIFIED",
                "taskParityNotes": "UNVERIFIED",
            },
            {
                "id": "lm_studio",
                "client": "LM Studio official desktop",
                "versionOrDate": "UNVERIFIED",
                "taskParityNotes": "UNVERIFIED",
            },
            {
                "id": "huggingface_cli",
                "client": "Hugging Face CLI (hf / huggingface-cli) + manual runtime",
                "versionOrDate": "UNVERIFIED",
                "taskParityNotes": "UNVERIFIED",
            },
        ],
    },
    "wf3_agent_home_taskmarket": {
        "title": "WF-3: Personal Agent Home + Daydreams Taskmarket",
        "requiredRoutes": (),
        "requiredBaselineIds": ("taskmarket_web_cli",),
        "minOfficialBaselines": 1,
        "requiredChecks": (
            "policyEpochBound",
            "approvalBindingV3Verified",
            "nativeOsBiometricApproval",
            "crashRecoveryReconciled",
        ),
        "defaultSentence": (
            "For a human supervising an AI agent performing paid external work, Cloak improves privacy & control "
            "(Two-Way Disclosure Airlock, Clean-Room Abstraction, Private Local Holdouts, human-only OS biometric "
            "approval bound to PolicyEpoch and ApprovalBindingV3), cost & reliability (Margin Guard, local-first "
            "cloak-auto-economy, crash-safe 4-track recovery journal), and agent usefulness (shared Rust policy "
            "across GUI, 19 MCP tools, and 18 CLI commands) compared with the official Taskmarket web/CLI client."
        ),
        "defaultBaselines": [
            {
                "id": "taskmarket_web_cli",
                "client": "Official Daydreams Taskmarket web / CLI client",
                "versionOrDate": "UNVERIFIED",
                "taskParityNotes": "UNVERIFIED",
            },
        ],
    },
}


def _non_empty_real_text(val: Any) -> bool:
    if not isinstance(val, str):
        return False
    stripped = val.strip()
    if not stripped or PLACEHOLDER_RE.match(stripped):
        return False
    return True


def _check_honest_claims(text: str, location: str, violations: list[str]) -> None:
    lower = text.lower()
    if "verified streaming" in lower and not re.search(r"\b(?:not|never|no|without)\b", lower):
        violations.append(
            f"{location}: dishonest claim 'verified streaming' detected (NEAR requires complete-response verification)."
        )
    if "zero-leak" in lower or "zero leak" in lower:
        if "outside cloak" not in lower and "inference proxy" not in lower and not re.search(r"\b(?:not|never|no)\b", lower):
            violations.append(
                f"{location}: unqualified 'zero-leak' claim detected without external-agent trust boundary disclosure."
            )


def build_template_manifest(release_version: str = "0.11.0-rc.1", git_sha: str = "0000000") -> dict[str, Any]:
    """Generate a fail-closed UNVERIFIED template manifest for clean-machine QA."""
    builds: dict[str, Any] = {}
    for build_id, spec in REQUIRED_BUILDS.items():
        builds[build_id] = {
            "os": spec["os"],
            "arch": spec["arch"],
            "osVersion": spec["distroHint"],
            "packageFormat": spec["packageFormat"],
            "version": release_version,
            "gitSha": git_sha,
            "binarySha256": "0" * 64,
            "cleanMachine": False,
            "installResult": "UNVERIFIED",
            "uninstallResult": "UNVERIFIED",
            "authMechanism": spec["authMechanism"],
            "evidenceRef": "UNVERIFIED",
        }

    workflows: dict[str, Any] = {}
    for wf_id, spec in WORKFLOW_SPECS.items():
        os_cells: dict[str, Any] = {}
        for os_name in REQUIRED_OSES:
            os_cells[os_name] = {
                "overallResult": "UNVERIFIED",
                "buildIds": list(REQUIRED_CELL_BUILDS_BY_OS[os_name]),
                "stages": {
                    stage: {"result": "UNVERIFIED", "observedEvidence": "UNVERIFIED"}
                    for stage in REQUIRED_STAGES
                },
                "workflowChecks": {chk: False for chk in spec["requiredChecks"]},
                **(
                    {"validatedRoutes": {r: "UNVERIFIED" for r in spec["requiredRoutes"]}}
                    if spec["requiredRoutes"]
                    else {}
                ),
                "superiority": {
                    "officialBaselines": [dict(b) for b in spec["defaultBaselines"]],
                    "dimensions": {
                        dim: {
                            "outcome": "parity",
                            "taskCritical": dim in ("privacy_and_control", "cost_and_reliability"),
                            "measuredMetric": "UNVERIFIED",
                            "tradeoffNote": "",
                        }
                        for dim in SUPERIORITY_DIMENSIONS
                    },
                },
            }
        workflows[wf_id] = {
            "title": spec["title"],
            "superioritySentence": spec["defaultSentence"],
            "osResults": os_cells,
        }

    return {
        "schemaVersion": SCHEMA_VERSION,
        "releaseVersion": release_version,
        "targetGitSha": git_sha,
        "builds": builds,
        "workflows": workflows,
    }


def validate_manifest(data: Any) -> dict[str, Any]:
    """Validate a desktop qualification manifest and return a structured report."""
    violations: list[str] = []
    if not isinstance(data, dict):
        return {
            "passed": False,
            "releaseVersion": None,
            "targetGitSha": None,
            "matrix": [],
            "superioritySummary": [],
            "violations": ["Manifest root must be a JSON object."],
        }

    if data.get("schemaVersion") != SCHEMA_VERSION:
        violations.append(
            f"schemaVersion must be '{SCHEMA_VERSION}' (got {data.get('schemaVersion')!r})."
        )

    release_version = data.get("releaseVersion")
    if not _non_empty_real_text(release_version):
        violations.append("releaseVersion must be a non-empty version string.")

    target_git_sha = data.get("targetGitSha")
    if not isinstance(target_git_sha, str) or not GIT_SHA_RE.match(target_git_sha) or set(target_git_sha) == {"0"}:
        violations.append("targetGitSha must be a real 7-40 char hex commit SHA (not all zeros).")

    builds = data.get("builds")
    valid_builds: dict[str, dict[str, Any]] = {}
    if not isinstance(builds, dict):
        violations.append("builds must be an object mapping required clean-installer build IDs.")
    else:
        for build_id, spec in REQUIRED_BUILDS.items():
            rec = builds.get(build_id)
            if not isinstance(rec, dict):
                violations.append(f"builds.{build_id}: missing required clean-installer build record.")
                continue
            for field in ("os", "arch", "packageFormat", "authMechanism"):
                if rec.get(field) != spec[field]:
                    violations.append(
                        f"builds.{build_id}.{field}: expected '{spec[field]}', got {rec.get(field)!r}."
                    )
            if not _non_empty_real_text(rec.get("osVersion")):
                violations.append(f"builds.{build_id}.osVersion: missing observed OS/distro version.")
            if not _non_empty_real_text(rec.get("version")):
                violations.append(f"builds.{build_id}.version: missing observed build version.")
            elif _non_empty_real_text(release_version) and rec.get("version") != release_version:
                violations.append(
                    f"builds.{build_id}.version '{rec.get('version')}' does not match releaseVersion '{release_version}'."
                )
            b_sha = rec.get("gitSha")
            if not isinstance(b_sha, str) or not GIT_SHA_RE.match(b_sha) or set(b_sha) == {"0"}:
                violations.append(f"builds.{build_id}.gitSha: must be a real 7-40 char hex commit SHA.")
            elif isinstance(target_git_sha, str) and GIT_SHA_RE.match(target_git_sha):
                if not (b_sha.lower().startswith(target_git_sha.lower()) or target_git_sha.lower().startswith(b_sha.lower())):
                    violations.append(
                        f"builds.{build_id}.gitSha '{b_sha}' diverges from targetGitSha '{target_git_sha}'."
                    )
            digest = rec.get("binarySha256")
            if not isinstance(digest, str) or not SHA256_RE.match(digest) or len(set(digest.lower())) < 2:
                violations.append(f"builds.{build_id}.binarySha256: must be a real 64-hex SHA-256 digest.")
            if rec.get("cleanMachine") is not True:
                violations.append(f"builds.{build_id}.cleanMachine: must be true (clean installed binary required).")
            if rec.get("installResult") != "PASS":
                violations.append(f"builds.{build_id}.installResult: expected 'PASS', got {rec.get('installResult')!r}.")
            if rec.get("uninstallResult") != "PASS":
                violations.append(
                    f"builds.{build_id}.uninstallResult: expected 'PASS', got {rec.get('uninstallResult')!r}."
                )
            if not _non_empty_real_text(rec.get("evidenceRef")):
                violations.append(f"builds.{build_id}.evidenceRef: missing observed install/smoke evidence reference.")
            valid_builds[build_id] = rec

    workflows = data.get("workflows")
    matrix_rows: list[dict[str, Any]] = []
    superiority_summary: list[dict[str, Any]] = []

    if not isinstance(workflows, dict):
        violations.append("workflows must be an object containing WF-1, WF-2, and WF-3.")
    else:
        for wf_id, spec in WORKFLOW_SPECS.items():
            wf = workflows.get(wf_id)
            if not isinstance(wf, dict):
                violations.append(f"workflows.{wf_id}: missing required focus workflow.")
                continue

            sentence = wf.get("superioritySentence")
            if not _non_empty_real_text(sentence) or len(sentence.strip()) < 30:
                violations.append(f"workflows.{wf_id}.superioritySentence: missing clear 1-sentence superiority claim.")
            else:
                _check_honest_claims(sentence, f"workflows.{wf_id}.superioritySentence", violations)

            os_results = wf.get("osResults")
            if not isinstance(os_results, dict):
                violations.append(f"workflows.{wf_id}.osResults: must map macos, windows, and linux.")
                continue

            for os_name in REQUIRED_OSES:
                cell_prefix = f"workflows.{wf_id}.osResults.{os_name}"
                cell = os_results.get(os_name)
                if not isinstance(cell, dict):
                    violations.append(f"{cell_prefix}: missing OS qualification cell.")
                    matrix_rows.append(
                        {
                            "workflow": wf_id,
                            "workflowTitle": spec["title"],
                            "os": os_name,
                            "builds": [],
                            "observedResult": "UNVERIFIED",
                            "stagesPassed": 0,
                            "stagesTotal": len(REQUIRED_STAGES),
                            "wins": 0,
                            "criticalRegressions": 0,
                        }
                    )
                    continue

                overall = cell.get("overallResult")
                if overall not in VALID_STAGE_RESULTS or overall != "PASS":
                    violations.append(f"{cell_prefix}.overallResult: expected 'PASS', got {overall!r}.")

                cell_build_ids = cell.get("buildIds")
                checked_build_ids: list[str] = []
                if not isinstance(cell_build_ids, list) or not cell_build_ids:
                    violations.append(f"{cell_prefix}.buildIds: must list observed clean-installer build ID(s).")
                else:
                    for bid in cell_build_ids:
                        if not isinstance(bid, str) or bid not in REQUIRED_BUILDS:
                            violations.append(f"{cell_prefix}.buildIds: unknown build ID {bid!r}.")
                        elif REQUIRED_BUILDS[bid]["os"] != os_name:
                            violations.append(
                                f"{cell_prefix}.buildIds: build '{bid}' belongs to '{REQUIRED_BUILDS[bid]['os']}', not '{os_name}'."
                            )
                        else:
                            checked_build_ids.append(bid)
                    for req_bid in REQUIRED_CELL_BUILDS_BY_OS[os_name]:
                        if req_bid not in checked_build_ids:
                            violations.append(
                                f"{cell_prefix}.buildIds: missing mandatory clean-installer build '{req_bid}'."
                            )

                stages = cell.get("stages")
                stages_passed = 0
                if not isinstance(stages, dict):
                    violations.append(f"{cell_prefix}.stages: missing mandatory 7-stage outcome map.")
                else:
                    for stage in REQUIRED_STAGES:
                        st = stages.get(stage)
                        if not isinstance(st, dict):
                            violations.append(f"{cell_prefix}.stages.{stage}: missing stage record.")
                            continue
                        res = st.get("result")
                        ev = st.get("observedEvidence")
                        if res != "PASS":
                            violations.append(f"{cell_prefix}.stages.{stage}.result: expected 'PASS', got {res!r}.")
                        if not _non_empty_real_text(ev):
                            violations.append(
                                f"{cell_prefix}.stages.{stage}.observedEvidence: missing observed evidence."
                            )
                        else:
                            _check_honest_claims(ev, f"{cell_prefix}.stages.{stage}.observedEvidence", violations)
                        if res == "PASS" and _non_empty_real_text(ev):
                            stages_passed += 1

                wf_checks = cell.get("workflowChecks")
                if not isinstance(wf_checks, dict):
                    violations.append(f"{cell_prefix}.workflowChecks: missing workflow-specific invariant checks.")
                else:
                    for chk in spec["requiredChecks"]:
                        if wf_checks.get(chk) is not True:
                            violations.append(f"{cell_prefix}.workflowChecks.{chk}: must be true.")

                if spec["requiredRoutes"]:
                    routes = cell.get("validatedRoutes")
                    if not isinstance(routes, dict):
                        violations.append(f"{cell_prefix}.validatedRoutes: missing 3-OS validated route results.")
                    else:
                        for route_id in spec["requiredRoutes"]:
                            if routes.get(route_id) != "PASS":
                                violations.append(
                                    f"{cell_prefix}.validatedRoutes.{route_id}: expected 'PASS', got {routes.get(route_id)!r}."
                                )

                # Superiority Gate enforcement
                sup = cell.get("superiority")
                wins = 0
                critical_regressions = 0
                disclosed_tradeoffs = 0
                if not isinstance(sup, dict):
                    violations.append(f"{cell_prefix}.superiority: missing 5-dimension superiority evidence.")
                else:
                    baselines = sup.get("officialBaselines")
                    seen_baselines: set[str] = set()
                    if not isinstance(baselines, list) or len(baselines) < spec["minOfficialBaselines"]:
                        violations.append(
                            f"{cell_prefix}.superiority.officialBaselines: need >= {spec['minOfficialBaselines']} official client baseline(s)."
                        )
                    else:
                        for idx, b in enumerate(baselines):
                            if not isinstance(b, dict):
                                violations.append(f"{cell_prefix}.superiority.officialBaselines[{idx}]: must be an object.")
                                continue
                            bid = b.get("id")
                            if isinstance(bid, str) and bid.strip():
                                seen_baselines.add(bid.strip())
                            if not _non_empty_real_text(b.get("client")):
                                violations.append(
                                    f"{cell_prefix}.superiority.officialBaselines[{idx}].client: missing client name."
                                )
                            if not _non_empty_real_text(b.get("versionOrDate")):
                                violations.append(
                                    f"{cell_prefix}.superiority.officialBaselines[{idx}].versionOrDate: missing observed baseline version/date."
                                )
                            if not _non_empty_real_text(b.get("taskParityNotes")):
                                violations.append(
                                    f"{cell_prefix}.superiority.officialBaselines[{idx}].taskParityNotes: missing same-task/model parity notes."
                                )
                        for req_base in spec["requiredBaselineIds"]:
                            if req_base not in seen_baselines:
                                violations.append(
                                    f"{cell_prefix}.superiority.officialBaselines: missing required baseline '{req_base}'."
                                )
                        allowed_bases = spec.get("allowedBaselineIds")
                        if allowed_bases:
                            matched_allowed = seen_baselines.intersection(allowed_bases)
                            if len(matched_allowed) < spec["minOfficialBaselines"]:
                                violations.append(
                                    f"{cell_prefix}.superiority.officialBaselines: need >= {spec['minOfficialBaselines']} of {list(allowed_bases)}."
                                )

                    dims = sup.get("dimensions")
                    if not isinstance(dims, dict):
                        violations.append(f"{cell_prefix}.superiority.dimensions: missing 5-dimension measurements.")
                    else:
                        for dim in SUPERIORITY_DIMENSIONS:
                            entry = dims.get(dim)
                            if not isinstance(entry, dict):
                                violations.append(f"{cell_prefix}.superiority.dimensions.{dim}: missing dimension entry.")
                                continue
                            outcome = entry.get("outcome")
                            critical = entry.get("taskCritical")
                            metric = entry.get("measuredMetric")
                            note = entry.get("tradeoffNote", "")
                            if outcome not in VALID_DIMENSION_OUTCOMES:
                                violations.append(
                                    f"{cell_prefix}.superiority.dimensions.{dim}.outcome: invalid value {outcome!r}."
                                )
                            if not isinstance(critical, bool):
                                violations.append(
                                    f"{cell_prefix}.superiority.dimensions.{dim}.taskCritical: must be boolean."
                                )
                            elif dim in ALWAYS_TASK_CRITICAL_DIMENSIONS and critical is not True:
                                violations.append(
                                    f"{cell_prefix}.superiority.dimensions.{dim}.taskCritical: must be true for core dimension '{dim}'."
                                )
                            if not _non_empty_real_text(metric):
                                violations.append(
                                    f"{cell_prefix}.superiority.dimensions.{dim}.measuredMetric: missing measured comparison evidence."
                                )
                            else:
                                _check_honest_claims(
                                    metric, f"{cell_prefix}.superiority.dimensions.{dim}.measuredMetric", violations
                                )
                            if isinstance(note, str) and note.strip():
                                _check_honest_claims(
                                    note, f"{cell_prefix}.superiority.dimensions.{dim}.tradeoffNote", violations
                                )
                            if outcome == "win":
                                wins += 1
                            elif outcome == "disclosed_tradeoff":
                                disclosed_tradeoffs += 1
                                if not _non_empty_real_text(note):
                                    violations.append(
                                        f"{cell_prefix}.superiority.dimensions.{dim}.tradeoffNote: required for disclosed_tradeoff."
                                    )
                            elif outcome == "regression":
                                if critical is True:
                                    critical_regressions += 1
                                    violations.append(
                                        f"{cell_prefix}.superiority.dimensions.{dim}: material regression on task-critical dimension."
                                    )
                                elif not _non_empty_real_text(note):
                                    violations.append(
                                        f"{cell_prefix}.superiority.dimensions.{dim}.tradeoffNote: required to document non-critical regression."
                                    )
                        if wins < 2:
                            violations.append(
                                f"{cell_prefix}.superiority: only {wins} measured win(s) across 5 dimensions (need >= 2)."
                            )

                matrix_rows.append(
                    {
                        "workflow": wf_id,
                        "workflowTitle": spec["title"],
                        "os": os_name,
                        "builds": checked_build_ids,
                        "observedResult": overall if isinstance(overall, str) else "UNVERIFIED",
                        "stagesPassed": stages_passed,
                        "stagesTotal": len(REQUIRED_STAGES),
                        "wins": wins,
                        "criticalRegressions": critical_regressions,
                    }
                )
                superiority_summary.append(
                    {
                        "workflow": wf_id,
                        "os": os_name,
                        "wins": wins,
                        "disclosedTradeoffs": disclosed_tradeoffs,
                        "criticalRegressions": critical_regressions,
                        "gatePassed": wins >= 2 and critical_regressions == 0,
                    }
                )

    return {
        "passed": len(violations) == 0,
        "schemaVersion": SCHEMA_VERSION,
        "releaseVersion": release_version,
        "targetGitSha": target_git_sha,
        "buildsChecked": len(valid_builds),
        "buildsRequired": len(REQUIRED_BUILDS),
        "matrix": matrix_rows,
        "superioritySummary": superiority_summary,
        "violations": violations,
    }


def render_markdown(report: dict[str, Any]) -> str:
    lines = [
        f"## Desktop 3-OS Qualification Matrix (`{report.get('releaseVersion')}` @ `{report.get('targetGitSha')}`)",
        "",
        "| Workflow | OS | Verified Clean Build(s) | Stages | Superiority (Wins / Crit Reg) | Observed Result |",
        "|---|---|---|---|---|---|",
    ]
    for row in report["matrix"]:
        builds_str = ", ".join(f"`{b}`" for b in row["builds"]) or "`NONE`"
        lines.append(
            f"| {row['workflowTitle']} | `{row['os']}` | {builds_str} | "
            f"{row['stagesPassed']}/{row['stagesTotal']} | "
            f"{row['wins']} wins / {row['criticalRegressions']} reg | **{row['observedResult']}** |"
        )
    lines.append("")
    if report["passed"]:
        lines.append("**QUALIFICATION_GATE_OK:** All 3 Focus Workflows passed clean-installer 3-OS qualification and the 5-dimension Superiority Gate.")
    else:
        lines.append(f"**QUALIFICATION_GATE_FAILED ({len(report['violations'])} blocking violation(s)):**")
        for v in report["violations"]:
            lines.append(f"- {v}")
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(
        description="Validate Regents Cloak 3-OS clean-installer qualification & 5-dimension superiority evidence."
    )
    ap.add_argument("manifest", nargs="?", help="Path to qualification manifest JSON.")
    ap.add_argument("--json", action="store_true", help="Emit machine-readable JSON verdict.")
    ap.add_argument("--markdown", action="store_true", help="Emit Markdown qualification table.")
    ap.add_argument(
        "--init-template",
        metavar="PATH",
        help="Write an UNVERIFIED starter manifest JSON to PATH (or '-' for stdout) and exit 0.",
    )
    ap.add_argument("--version", default="0.11.0-rc.1", help="Release version for --init-template.")
    ap.add_argument("--git-sha", default="0000000", help="Target git SHA for --init-template.")
    args = ap.parse_args(argv)

    if args.init_template:
        tpl = build_template_manifest(release_version=args.version, git_sha=args.git_sha)
        rendered = json.dumps(tpl, indent=2) + "\n"
        if args.init_template == "-":
            sys.stdout.write(rendered)
        else:
            out = Path(args.init_template)
            out.parent.mkdir(parents=True, exist_ok=True)
            out.write_text(rendered, encoding="utf-8")
            print(f"Wrote starter qualification manifest template to {out}")
        return 0

    if not args.manifest:
        ap.error("manifest path is required unless --init-template is provided.")

    try:
        raw = json.loads(Path(args.manifest).read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        print(f"ERROR: could not read manifest '{args.manifest}': {exc}", file=sys.stderr)
        return 2

    report = validate_manifest(raw)
    if args.json:
        print(json.dumps(report, indent=2))
    elif args.markdown:
        print(render_markdown(report))
    else:
        print(render_markdown(report))
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
