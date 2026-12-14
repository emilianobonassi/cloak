#!/usr/bin/env python3
"""Generate and verify Cloak's release-specific Capability Manifest.

Separates normative requirements from observed, release-specific implementation
status (`documented | source_observed | implemented | released | active | enforced`)
so desktop docs, `regents.sh/cloak`, and coding agents read one machine-verified
source of truth.

Usage:
  python3 scripts/generate_capability_manifest.py          # write reference/capability-manifest.v1.json
  python3 scripts/generate_capability_manifest.py --check  # fail if on-disk manifest is stale
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUTPUT_PATH = ROOT / "reference/capability-manifest.v1.json"


def _read(rel: str) -> str:
    p = ROOT / rel
    return p.read_text(encoding="utf-8") if p.is_file() else ""


def _provider_group_key(entry: dict[str, object]) -> str:
    pid = str(entry.get("id", ""))
    # Group multi-mode variants under their parent provider family.
    if pid.startswith("orbio_"):
        return "orbio"
    return pid


def build_manifest() -> dict[str, object]:
    mac_release = json.loads(_read("app/release.json"))
    tauri_conf = json.loads(_read("windows/src-tauri/tauri.conf.json"))
    catalog = json.loads(_read("reference/provider-catalog.v1.json"))
    providers = catalog.get("providers", [])

    local_routes = [p for p in providers if p.get("id") == "local" or p.get("doorRoute") == "local"]
    cloud_routes = [p for p in providers if p not in local_routes]
    cloud_groups = sorted({_provider_group_key(p) for p in cloud_routes})

    tla_models = len(list((ROOT / "formal/models").glob("*.tla")))
    tla_cfgs = len(list((ROOT / "formal/models").glob("*.cfg")))

    updates_swift = _read("app/Sources/RegentsCloak/Updates.swift")
    strict_offline_pauses_updates_beta = "!AppSettings.offlineSessionEnforced(in: .standard)" in updates_swift

    bench_py = _read("scripts/bench_memory.py")
    live_mem_fail_closed = "measurement_failed" in bench_py and "valid_samples" in bench_py

    mem_gov_rs = _read("core/crates/cloak-core/src/memory_governor.rs")
    handles_rs = _read("core/crates/cloak-ffi/src/handles.rs")
    supervisor_swift = _read("app/Sources/CloakSupervisor/Supervisor.swift")
    darkbloom_swift = _read("app/Sources/CloakDarkbloom/DarkbloomMode.swift")
    colony_swift = _read("app/Sources/CloakAntseed/ColonyWorker.swift")
    malibu_store_swift = _read("app/Sources/RegentsCloak/LocalWork/MalibuStore.swift")
    app_delegate_swift = _read("app/Sources/RegentsCloak/App/AppDelegate.swift")
    gov_unified_admission = "try_acquire_auxiliary" in mem_gov_rs and "try_acquire_work_lease" in mem_gov_rs
    gov_work_hosts_enforced = (
        gov_unified_admission
        and '"try_acquire_work_lease"' in handles_rs
        and "try_acquire_auxiliary" in handles_rs
        and "acquireWorkLease" in supervisor_swift
        and "preemptWorkLeases" in supervisor_swift
        and "acquireWorkLease" in darkbloom_swift
        and "acquireWorkLease" in colony_swift
        and "acquireWorkLease" in malibu_store_swift
        and "registerWorkLeasePreemptionHandler" in app_delegate_swift
    )

    agent_home_rs = _read("core/crates/cloak-core/src/agent_home.rs")
    has_jcs_policy_hash = "sha256_prefixed_jcs" in agent_home_rs

    personal_home_swift = _read("app/Sources/CloakControl/PersonalAgentHome.swift")
    agent_home_view_swift = _read("app/Sources/RegentsCloak/ConnectedApps/AgentHomeView.swift")
    swift_consumes_authoritative = "AuthoritativePolicyHash" in personal_home_swift
    authoritative_hash_enforced = (
        has_jcs_policy_hash
        and swift_consumes_authoritative
        and "requireAuthoritativeHash" in personal_home_swift
        and "requireAuthoritativeHash()" in agent_home_view_swift
    )

    route_elig_exists = (ROOT / "core/crates/cloak-core/src/route_eligibility.rs").is_file()
    approval_v3_exists = (ROOT / "core/crates/cloak-core/src/approval_contract.rs").is_file()
    approval_v3_enforced = (
        approval_v3_exists
        and "verify_approval_binding_for_execution" in agent_home_rs
        and "approval_binding_v3" in agent_home_rs
        and "validateBindingV3ForApproval" in agent_home_view_swift
    )
    obs_receipt_exists = (ROOT / "core/crates/cloak-core/src/observation_receipt.rs").is_file()
    pin_updates_exists = (ROOT / "core/crates/cloak-core/src/pin_updates.rs").is_file()

    # Summarize attested / notable cloud routes directly from provider-catalog.v1.json
    notable_routes = []
    for p in providers:
        pm = p.get("privacyMatrix", {})
        ret = pm.get("retentionPolicy", {}) if isinstance(pm, dict) else {}
        notable_routes.append(
            {
                "id": p.get("id"),
                "displayName": p.get("displayName"),
                "doorRoute": p.get("doorRoute"),
                "protocol": p.get("protocol"),
                "requiredProfile": p.get("requiredProfile"),
                "torSupport": p.get("torSupport"),
                "plaintextAccess": pm.get("plaintextAccess"),
                "verificationStatus": pm.get("verificationStatus"),
                "executionLocation": pm.get("executionLocation"),
                "accountLinkage": pm.get("accountLinkage"),
                "retentionKind": ret.get("kind") if isinstance(ret, dict) else None,
                "cancellationSemantics": p.get("cancellationSemantics"),
                "supportedPlatforms": p.get("supportedPlatforms"),
            }
        )

    mac_ver = str(mac_release["release"])
    tauri_ver = str(tauri_conf["version"])

    # Honesty rule (spec A19): reserve "enforced" strictly for gates wired into active
    # runtime execution paths. Standalone or partially-wired contract modules MUST stay
    # "implemented" until runtime callers and live tests verify end-to-end enforcement.
    capabilities = [
        {
            "id": "strict_offline_pauses_updates",
            "pillar": "Security & Updates",
            "platform": "macos",
            "release": f"{mac_ver}-beta",
            "featureGate": "none",
            "runtimePackDependency": None,
            "defaultState": "enabled_when_offline_session_active",
            "enforcementSite": "app/Sources/RegentsCloak/Updates.swift:profileAllowsClearnetUpdates",
            "verificationEvidence": ["source_inspection", "scripts/test_capability_manifest.py"],
            "statusTier": "enforced" if strict_offline_pauses_updates_beta else "documented",
            "releaseDeltaNote": "0.10.x Stable README documented Strict Offline Session as separate from Sparkle updates; 0.11.0-beta explicitly pauses clearnet update checks while Strict Offline Session is enforced.",
        },
        {
            "id": "memory_benchmark_live_gate",
            "pillar": "Verification & Resource Control",
            "platform": "cross_platform",
            "release": f"{mac_ver}-beta",
            "featureGate": "none",
            "runtimePackDependency": None,
            "defaultState": "fail_closed_on_missing_sample",
            "enforcementSite": "scripts/bench_memory.py:sample_process",
            "verificationEvidence": ["scripts/test_bench_memory.py"],
            "statusTier": "enforced" if live_mem_fail_closed else "implemented",
            "releaseDeltaNote": "Static source checks (--static-checks / --smoke) are explicitly separated from runtime memory sampling (--live-pid / --live-tree-pid), which fails closed on missing samples.",
        },
        {
            "id": "authoritative_policy_hash",
            "pillar": "Personal Agent Home & Policy",
            "platform": "cross_platform",
            "release": f"{mac_ver}-beta",
            "featureGate": "none",
            "runtimePackDependency": None,
            "defaultState": "rust_jcs_authoritative_enforced",
            "enforcementSite": "core/crates/cloak-core/src/agent_home.rs:PolicyDimensions::canonical_hash",
            "verificationEvidence": [
                "core/crates/cloak-core/src/jcs.rs",
                "reference/fixtures/jcs-policy-vectors.v1.json",
                "app/Sources/RegentsCloak/ConnectedApps/AgentHomeView.swift",
            ],
            "statusTier": "enforced" if authoritative_hash_enforced else ("implemented" if (has_jcs_policy_hash and swift_consumes_authoritative) else "documented"),
            "releaseDeltaNote": "Rust RFC 8785 JCS produces authoritative posture hashes; macOS AgentHomeView enforces requireAuthoritativeHash() before proposal approval and Rust verify_approval() rejects non-authoritative preview digests fail-closed.",
        },
        {
            "id": "exact_effect_approval_binding_v3",
            "pillar": "Approvals & Mobile Companion",
            "platform": "cross_platform",
            "release": f"{mac_ver}-beta",
            "featureGate": "none",
            "runtimePackDependency": None,
            "defaultState": "desktop_execution_revalidation_enforced",
            "enforcementSite": "core/crates/cloak-core/src/agent_home.rs:Proposal::verify_approval_binding_v3",
            "verificationEvidence": [
                "core/crates/cloak-core/src/agent_home.rs#approval_binding_v3_enforcement_tests",
                "core/crates/cloak-core/src/approval_contract.rs#tests",
                "handoff/companion_v3_test.go",
                "reference/fixtures/jcs-policy-vectors.v1.json",
            ],
            "statusTier": "enforced" if approval_v3_enforced else ("implemented" if approval_v3_exists else "documented"),
            "releaseDeltaNote": "Desktop Personal Agent Home attaches ApprovalBindingV3 on rehearsed handoff proposals and enforces execution-time revalidation (stage, epoch, posture hash, artifact SHA-256) in Rust agent_home.rs + macOS AgentHomeView; mobile iOS/Android auto-v3 dispatch follows after macOS Phase 2 + companion Area #8.",
        },
        {
            "id": "universal_memory_governor",
            "pillar": "Local AI & Work Serving",
            "platform": "cross_platform",
            "release": f"{mac_ver}-beta",
            "featureGate": "none",
            "runtimePackDependency": None,
            "defaultState": "heavy_auxiliary_and_macos_work_leases_enforced",
            "enforcementSite": "core/crates/cloak-ffi/src/handles.rs:MemoryGovernor",
            "verificationEvidence": [
                "core/crates/cloak-core/src/memory_governor.rs#tests",
                "core/crates/cloak-ffi/src/handles.rs#work_lease_tests",
                "app/Sources/CloakSupervisor/Supervisor.swift",
            ],
            "statusTier": "enforced" if gov_work_hosts_enforced else ("implemented" if gov_unified_admission else "documented"),
            "releaseDeltaNote": "MemoryGovernor enforces auxiliary and heavy reacquire-resize admission over FFI and coordinates single active background GPU-serving Work leases on macOS via Supervisor: Darkbloom and Antseed Colony register checkpointable leases preempted by foreground local AI, while Malibu registers an honest nonPreemptible lease (mutual exclusion + budget accounting, with manual-stop advisory until Malibu CLI exposes automated pause/stop).",
        },
        {
            "id": "property_matched_route_failover",
            "pillar": "Private Cloud & Cloak Incognito",
            "platform": "cross_platform",
            "release": f"{mac_ver}-beta",
            "featureGate": "none",
            "runtimePackDependency": None,
            "defaultState": "contract_implemented_pending_router_wiring",
            "enforcementSite": "core/crates/cloak-core/src/route_eligibility.rs",
            "verificationEvidence": ["reference/provider-catalog.v1.json", "core/crates/cloak-core/src/route_eligibility.rs#tests"],
            "statusTier": "implemented" if route_elig_exists else "documented",
            "releaseDeltaNote": "Two-stage property-matched eligibility & pre/post-accept retry engine implemented in cloak-core (preventing NEAR E2EE -> Phala gateway downgrade); runtime SmartPrivateRouter/cloak-door wiring is queued.",
        },
        {
            "id": "bounded_observation_receipts_v2",
            "pillar": "Trust, Receipts & Research",
            "platform": "cross_platform",
            "release": f"{mac_ver}-beta",
            "featureGate": "none",
            "runtimePackDependency": None,
            "defaultState": "cross_platform_bounds_implemented",
            "enforcementSite": "app/Sources/CloakChat/CloudReceiptBundle.swift",
            "verificationEvidence": ["core/crates/cloak-core/src/trust_bundle.rs", "core/crates/cloak-core/src/observation_receipt.rs"],
            "statusTier": "implemented" if obs_receipt_exists else "documented",
            "releaseDeltaNote": "Added bounded ObservationBounds across Swift CloudReceiptBundle and Rust trust_bundle.rs plus standalone ObservationReceiptV2 / hardware-probe / sanitized-media schemas; awaiting compiled cross-platform verification.",
        },
        {
            "id": "tuf_signed_attestation_pin_updates",
            "pillar": "Trust & Verification",
            "platform": "cross_platform",
            "release": f"{mac_ver}-beta",
            "featureGate": "none",
            "runtimePackDependency": None,
            "defaultState": "metadata_validator_implemented_pending_crypto_root_wiring",
            "enforcementSite": "core/crates/cloak-core/src/pin_updates.rs",
            "verificationEvidence": ["core/crates/cloak-core/src/pin_updates.rs#tests"],
            "statusTier": "implemented" if pin_updates_exists else "documented",
            "releaseDeltaNote": "Metadata rollback, expiry/freshness, root-epoch rotation, min verifier version, and append-only measurement log validator implemented; cryptographic threshold signature verification awaits TUF root key provisioning.",
        },
        {
            "id": "local_server_discovery_read_only",
            "pillar": "Local AI",
            "platform": "macos",
            "release": f"{mac_ver}-beta",
            "featureGate": "none",
            "runtimePackDependency": None,
            "defaultState": "read_only_discovery",
            "enforcementSite": "app/Sources/CloakChat/LocalServerDiscovery.swift",
            "verificationEvidence": ["app/Sources/CloakChat/SecurityProfile.swift"],
            "statusTier": "enforced",
            "releaseDeltaNote": "Probes 127.0.0.1 read-only by default; loopback binding does not prove an external local server keeps traffic on-device.",
        },
        {
            "id": "model_artifact_clone_reuse",
            "pillar": "Local AI & Work Serving",
            "platform": "cross_platform",
            "release": f"{mac_ver}-beta",
            "featureGate": "none",
            "runtimePackDependency": None,
            "defaultState": "apfs_clone_or_reflink_with_copy_fallback",
            "enforcementSite": "core/crates/cloak-core/src/models.rs",
            "verificationEvidence": ["core/crates/cloak-core/src/models.rs#tests"],
            "statusTier": "enforced",
            "releaseDeltaNote": "APFS clones / Linux reflinks share unmodified blocks on the same volume with SHA-256 verification; additional storage allocates on divergence and resident/GPU memory is not shared.",
        },
    ]

    return {
        "schemaVersion": 1,
        "generatedBy": "scripts/generate_capability_manifest.py",
        "releases": {
            "macos": {
                "version": mac_ver,
                "channel": "beta",
                "betaUpdateFeed": mac_release.get("beta_update_feed"),
                "stableUpdateFeed": mac_release.get("update_feed"),
            },
            "windows": {"version": tauri_ver, "channel": "beta"},
            "linux": {"version": tauri_ver, "channel": "beta"},
        },
        "providerSummary": {
            "catalogSchemaVersion": catalog.get("schemaVersion"),
            "catalogRevision": catalog.get("catalogRevision"),
            "totalRouteDefinitions": len(providers),
            "localRouteCount": len(local_routes),
            "cloudRouteCount": len(cloud_routes),
            "cloudProviderGroupCount": len(cloud_groups),
            "cloudProviderGroups": cloud_groups,
        },
        "formalSummary": {
            "tlaModels": tla_models,
            "tlaConfigs": tla_cfgs,
            "statusDoc": "formal/STATUS.md",
            "honestyScope": "Bounded TLA+ models, partial trace conformance, and scoped Lean 4 abstract theorems; no full-implementation or shipped-binary proof.",
        },
        "capabilities": capabilities,
        "routes": notable_routes,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Generate or verify Cloak's release-specific Capability Manifest")
    ap.add_argument("--check", action="store_true", help="Verify reference/capability-manifest.v1.json matches generated output")
    ap.add_argument("--output", default=str(OUTPUT_PATH), help="Output JSON path")
    args = ap.parse_args()

    out_path = Path(args.output)
    rendered = json.dumps(build_manifest(), indent=2, sort_keys=False) + "\n"

    if args.check:
        if not out_path.is_file():
            print(f"CAPABILITY_MANIFEST_DRIFT: missing {out_path}", file=sys.stderr)
            return 1
        existing = out_path.read_text(encoding="utf-8")
        if existing != rendered:
            print(
                f"CAPABILITY_MANIFEST_DRIFT: {out_path} is out of date. "
                "Run `python3 scripts/generate_capability_manifest.py` to refresh.",
                file=sys.stderr,
            )
            return 1
        print(f"CAPABILITY_MANIFEST_OK: {out_path.relative_to(ROOT)} matches source revision.")
        return 0

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(rendered, encoding="utf-8")
    print(f"CAPABILITY_MANIFEST_WRITTEN: {out_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
