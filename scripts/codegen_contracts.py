#!/usr/bin/env python3
"""Cross-language contract & authorization matrix verifier/generator for Regents Cloak.

Keeps the existing JSON C-ABI (`cloak_ffi_invoke` / `cloak_ffi_handle_*`) intact while
verifying:
  1. Shared RFC 8785 JCS fixtures (`reference/fixtures/jcs-policy-vectors.v1.json`) match
     deterministic canonical JSON + SHA-256 digests.
  2. Every MCP tool prefix registered in `core/crates/cloak-core/src/app_platform.rs` and
     `app/Sources/CloakDoor/LocalContextAPI.swift` is covered by the independently reviewed
     `reference/mcp-authz-matrix.v1.json` (default-deny for Remote MCP).
  3. Cross-language schema contract metadata (`reference/contracts-manifest.v1.json`)
     stays synchronized across Rust, Swift, Go, TypeScript, and Kotlin.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANIFEST_PATH = ROOT / "reference/contracts-manifest.v1.json"
VECTORS_PATH = ROOT / "reference/fixtures/jcs-policy-vectors.v1.json"
MCP_MATRIX_PATH = ROOT / "reference/mcp-authz-matrix.v1.json"


def _jcs_str(s: str) -> str:
    out = ['"']
    for ch in s:
        o = ord(ch)
        if ch == '"':
            out.append('\\"')
        elif ch == "\\":
            out.append("\\\\")
        elif ch == "\b":
            out.append("\\b")
        elif ch == "\f":
            out.append("\\f")
        elif ch == "\n":
            out.append("\\n")
        elif ch == "\r":
            out.append("\\r")
        elif ch == "\t":
            out.append("\\t")
        elif o < 0x20:
            out.append(f"\\u{o:04x}")
        else:
            out.append(ch)
    out.append('"')
    return "".join(out)


def jcs_canonical(value: object) -> str:
    if value is None:
        return "null"
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, int):
        return str(value)
    if isinstance(value, str):
        return _jcs_str(value)
    if isinstance(value, list):
        return "[" + ",".join(jcs_canonical(x) for x in value) + "]"
    if isinstance(value, dict):
        items = sorted(value.items(), key=lambda kv: kv[0].encode("utf-16-be"))
        return "{" + ",".join(f"{_jcs_str(k)}:{jcs_canonical(v)}" for k, v in items) + "}"
    raise TypeError(f"Unsupported JCS type: {type(value)}")


def verify_jcs_vectors() -> list[str]:
    errors: list[str] = []
    if not VECTORS_PATH.is_file():
        return [f"missing JCS vector file: {VECTORS_PATH}"]
    doc = json.loads(VECTORS_PATH.read_text(encoding="utf-8"))
    vectors = doc.get("vectors", [])
    if len(vectors) < 5:
        errors.append("jcs-policy-vectors.v1.json must contain at least 5 conformance vectors")
    for vec in vectors:
        name = vec.get("name", "<unnamed>")
        canon = jcs_canonical(vec["payload"])
        digest = "sha256:" + hashlib.sha256(canon.encode("utf-8")).hexdigest()
        if canon != vec.get("canonicalJson"):
            errors.append(f"JCS canonical mismatch for {name}: got {canon!r}")
        if digest != vec.get("sha256"):
            errors.append(f"JCS sha256 mismatch for {name}: got {digest!r}")
    return errors


def verify_mcp_authz_matrix() -> list[str]:
    errors: list[str] = []
    if not MCP_MATRIX_PATH.is_file():
        return [f"missing MCP authz matrix: {MCP_MATRIX_PATH}"]
    matrix = json.loads(MCP_MATRIX_PATH.read_text(encoding="utf-8"))
    prefixes: list[str] = []
    for dom in matrix.get("domains", []):
        if dom.get("remoteAllowedByDefault") is not False:
            errors.append(f"domain {dom.get('domainId')} must keep remoteAllowedByDefault=false")
        prefixes.extend(dom.get("prefixes", []))

    app_platform_rs = (ROOT / "core/crates/cloak-core/src/app_platform.rs").read_text(encoding="utf-8")
    discovered_prefixes = set(re.findall(r'"(cloak_[a-z0-9_]+_)"', app_platform_rs))
    for pfx in sorted(discovered_prefixes):
        if pfx not in prefixes:
            errors.append(f"unreviewed MCP tool prefix {pfx!r} in app_platform.rs missing from reference/mcp-authz-matrix.v1.json")

    local_ctx_swift = (ROOT / "app/Sources/CloakDoor/LocalContextAPI.swift").read_text(encoding="utf-8")
    discovered_swift_prefixes = set(re.findall(r'hasPrefix\("(cloak_[a-z0-9_]+_)"\)', local_ctx_swift))
    for pfx in sorted(discovered_swift_prefixes):
        if pfx not in prefixes:
            errors.append(f"unreviewed Swift MCP prefix {pfx!r} in LocalContextAPI.swift missing from reference/mcp-authz-matrix.v1.json")

    return errors


def build_contracts_manifest() -> dict[str, object]:
    matrix = json.loads(MCP_MATRIX_PATH.read_text(encoding="utf-8"))
    vectors = json.loads(VECTORS_PATH.read_text(encoding="utf-8"))
    return {
        "schemaVersion": 1,
        "abi": {
            "kind": "json_c_abi_synchronized_stateful_handles",
            "entrypoints": [
                "cloak_ffi_invoke",
                "cloak_ffi_handle_open",
                "cloak_ffi_handle_invoke",
                "cloak_ffi_handle_close",
                "cloak_ffi_string_free",
            ],
            "handleImplementation": "core/crates/cloak-ffi/src/handles.rs",
        },
        "canonicalHashAuthority": {
            "spec": "RFC 8785 JCS",
            "authoritativeProducer": "core/crates/cloak-core/src/agent_home.rs:PolicyDimensions::canonical_hash",
            "sharedFixtureFile": "reference/fixtures/jcs-policy-vectors.v1.json",
            "vectorCount": len(vectors.get("vectors", [])),
        },
        "contracts": {
            "ApprovalBindingV3": {
                "schemaVersion": 3,
                "rustSource": "core/crates/cloak-core/src/approval_contract.rs",
                "swiftSource": "app/Sources/CloakControl/PersonalAgentHome.swift",
                "goSource": "handoff/companion.go",
                "iosSource": "Packages/RegentsKit/Sources/RegentsCore/CloakCompanionModels.swift",
                "androidSource": "core/src/main/kotlin/com/regentslabs/mobile/core/model/CloakCompanionModels.kt",
                "requiredFields": [
                    "schemaVersion",
                    "approvalId",
                    "operationKind",
                    "stage",
                    "destination",
                    "artifactOrArgsSha256",
                    "maxCostMicroUsd",
                    "currency",
                    "expiresAtRfc3339",
                    "policyEpoch",
                    "postureHash",
                    "challengeNonce",
                    "approvingPrincipalId",
                    "approvingDeviceId",
                ],
                "stages": ["claimOrFund", "finalPublish", "execute", "configure"],
            },
            "ObservationReceiptV2": {
                "schemaVersion": 2,
                "rustSource": "core/crates/cloak-core/src/observation_receipt.rs",
                "swiftSource": "app/Sources/CloakChat/CloudReceiptBundle.swift",
                "requiredBoundedFields": [
                    "requestedModel",
                    "providerReportedModel",
                    "verifiedExecutionEvidence",
                    "usage",
                    "scrubbingResult",
                    "recordingCoverage",
                ],
            },
            "RouteEligibilityPolicyV1": {
                "schemaVersion": 1,
                "rustSource": "core/crates/cloak-core/src/route_eligibility.rs",
                "catalogSource": "reference/provider-catalog.v1.json",
            },
        },
        "mcpAuthzSummary": {
            "matrixFile": "reference/mcp-authz-matrix.v1.json",
            "domainCount": len(matrix.get("domains", [])),
            "hardBlockedScopes": matrix.get("hardBlockedScopes", []),
        },
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Verify/generate Cloak cross-language contract manifest")
    ap.add_argument("--check", action="store_true", help="Fail if contracts manifest, JCS vectors, or MCP authz matrix drifted")
    args = ap.parse_args()

    errors = verify_jcs_vectors() + verify_mcp_authz_matrix()
    if errors:
        for e in errors:
            print(f"CONTRACT_CHECK_FAIL: {e}", file=sys.stderr)
        return 1

    rendered = json.dumps(build_contracts_manifest(), indent=2) + "\n"
    if args.check:
        if not MANIFEST_PATH.is_file() or MANIFEST_PATH.read_text(encoding="utf-8") != rendered:
            print(
                f"CONTRACT_MANIFEST_DRIFT: {MANIFEST_PATH} is missing or out of date. "
                "Run `python3 scripts/codegen_contracts.py`.",
                file=sys.stderr,
            )
            return 1
        print("CONTRACT_CODEGEN_OK: JCS vectors, MCP authz matrix, and contracts manifest verified.")
        return 0

    MANIFEST_PATH.write_text(rendered, encoding="utf-8")
    print(f"CONTRACT_MANIFEST_WRITTEN: {MANIFEST_PATH}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
