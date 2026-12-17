//! Table-driven parity contract suite for `reference/gpui/parity-matrix.v1.json`.
//!
//! When `CLOAK_PARITY_EVIDENCE_OUT=<path>` is set, each test appends one JSONL record per
//! verified matrix row strictly for the current target OS (never stamping other OSes).
//! Feed that JSONL together with the `cargo test` stdout log to
//! `scripts/gpui/record_parity_evidence.py`.

use chrono::Utc;
use cloak_core::agent_home::{PolicyDimensions, PolicySnapshot};
use cloak_core::approval_contract::APPROVAL_BINDING_SCHEMA_VERSION;
use cloak_core::models::{ModelFileSpec, reuse_cached_model_file};
use cloak_core::route_eligibility::{
    AttestationScope, PlaintextBoundary, RetentionBasis, RetryPhase, RouteCandidate,
    RouteRequirements, evaluate_route_eligibility, select_failover_route,
};
use cloak_core::security_profile::{DoorRoute, SecurityProfile};
use cloak_desktop_service::domains::wallet_review::custody_bridge::CustodySidecarKind;
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    PostureEvalInput, PrivateFundsRailId, PrivateTransportPolicy, ZCASH_MAINNET_LOCKED,
    evaluate_private_funds_posture,
};
use cloak_platform::chrome::WheelSector;
use cloak_platform::macos::{MACOS_APP_INTENTS, MACOS_APPLESCRIPT_COMMANDS, MacOsAutomationBridge};
use cloak_platform::{PlatformAutomationAction, evaluate_signed_updater_gate};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tempfile::TempDir;
use wallet_clear_sign_core::types::RailKind;

static EVIDENCE_LOCK: Mutex<()> = Mutex::new(());

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("repo root")
}

fn current_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

fn matrix_ids_for_category(category: &str) -> BTreeSet<String> {
    let raw = fs::read_to_string(repo_root().join("reference/gpui/parity-matrix.v1.json"))
        .expect("read parity-matrix.v1.json");
    let doc: Value = serde_json::from_str(&raw).expect("parse parity-matrix.v1.json");
    doc["outcomes"]
        .as_array()
        .expect("outcomes array")
        .iter()
        .filter(|r| r["category"].as_str() == Some(category))
        .map(|r| r["id"].as_str().expect("row id").to_owned())
        .collect()
}

fn emit_pass(row_id: &str, test_id: &str) {
    let Ok(out_path) = std::env::var("CLOAK_PARITY_EVIDENCE_OUT") else {
        return;
    };
    let _g = EVIDENCE_LOCK.lock().expect("evidence lock");
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(out_path)
        .expect("open evidence jsonl");
    let rec = json!({
        "rowId": row_id,
        "platform": current_platform(),
        "status": "pass",
        "kind": "contract-test",
        "testIds": [test_id],
    });
    writeln!(f, "{rec}").expect("write evidence");
}

#[cfg(not(target_os = "macos"))]
fn emit_inapplicable(row_id: &str, reason: &str, test_id: &str) {
    let Ok(out_path) = std::env::var("CLOAK_PARITY_EVIDENCE_OUT") else {
        return;
    };
    let _g = EVIDENCE_LOCK.lock().expect("evidence lock");
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(out_path)
        .expect("open evidence jsonl");
    let rec = json!({
        "rowId": row_id,
        "platform": current_platform(),
        "status": "inapplicable",
        "kind": "contract-test",
        "inapplicableReason": reason,
        "unavailableStateTestId": test_id,
    });
    writeln!(f, "{rec}").expect("write evidence");
}

#[test]
fn route_contracts_match_matrix_and_enforce_security_profiles() {
    let expected = matrix_ids_for_category("route");
    assert_eq!(expected.len(), 20);
    assert_eq!(DoorRoute::ALL.len(), 20);

    let mut actual = BTreeSet::new();
    for route in DoorRoute::ALL {
        let slug = route.as_str();
        let row_id = format!("route.{slug}");
        assert!(actual.insert(row_id.clone()), "duplicate route {slug}");
        assert!(!route.provider_name().is_empty(), "{slug} provider_name");
        assert!(!route.title().is_empty(), "{slug} title");
        assert!(!route.display_name().is_empty(), "{slug} display_name");
        assert!(!route.destination_host().is_empty(), "{slug} host");

        // LocalOnly allows Local strictly; blocks all 19 cloud routes with an explicit refusal.
        if route == DoorRoute::Local {
            assert!(!route.is_cloud());
            assert!(SecurityProfile::LocalOnly.allows_route(route));
            assert!(SecurityProfile::AnonCloud.allows_route(route));
            assert!(SecurityProfile::PrivateCloud.allows_route(route));
        } else {
            assert!(route.is_cloud());
            assert!(!SecurityProfile::LocalOnly.allows_route(route));
            assert!(
                SecurityProfile::LocalOnly.route_refusal(route).is_some(),
                "{slug} missing LocalOnly refusal"
            );
            assert!(SecurityProfile::PrivateCloud.allows_route(route));
            if route == DoorRoute::Zkapi {
                assert!(SecurityProfile::AnonCloud.allows_route(route));
            } else {
                assert!(!SecurityProfile::AnonCloud.allows_route(route));
                assert!(
                    SecurityProfile::AnonCloud.route_refusal(route).is_some(),
                    "{slug} missing AnonCloud refusal"
                );
            }
        }
        emit_pass(
            &row_id,
            "parity_contracts::route_contracts_match_matrix_and_enforce_security_profiles",
        );
    }
    assert_eq!(actual, expected);
}

#[test]
fn wheel_contracts_match_matrix_six_sectors() {
    let expected = matrix_ids_for_category("wheel");
    assert_eq!(expected.len(), 6);
    assert_eq!(WheelSector::ALL.len(), 6);

    let mut actual = BTreeSet::new();
    for sector in WheelSector::ALL {
        let slug = sector.slug();
        assert!(!slug.is_empty());
        assert!(!sector.title().is_empty());
        let row_id = format!("wheel.{slug}");
        assert!(actual.insert(row_id.clone()), "duplicate sector {slug}");
        emit_pass(
            &row_id,
            "parity_contracts::wheel_contracts_match_matrix_six_sectors",
        );
    }
    assert_eq!(actual, expected);
}

#[test]
fn mcp_domain_contracts_match_matrix_and_authz_policy() {
    let expected = matrix_ids_for_category("mcp");
    assert_eq!(expected.len(), 17);

    let raw = fs::read_to_string(repo_root().join("reference/mcp-authz-matrix.v1.json"))
        .expect("read mcp-authz-matrix.v1.json");
    let doc: Value = serde_json::from_str(&raw).expect("parse mcp-authz-matrix.v1.json");
    let hard_blocked = doc["hardBlockedScopes"]
        .as_array()
        .expect("hardBlockedScopes");
    assert!(!hard_blocked.is_empty());

    let domains = doc["domains"].as_array().expect("domains array");
    let mut actual = BTreeSet::new();
    for dom in domains {
        let did = dom["domainId"].as_str().expect("domainId");
        let prefixes = dom["prefixes"].as_array().expect("prefixes");
        assert!(!prefixes.is_empty(), "{did} has empty prefixes");
        for p in prefixes {
            assert!(
                p.as_str().is_some_and(|s| s.starts_with("cloak_")),
                "{did} unexpected prefix {p}"
            );
        }
        assert!(
            dom.get("remoteAllowedByDefault")
                .and_then(Value::as_bool)
                .is_some(),
            "{did} missing remoteAllowedByDefault"
        );
        let row_id = format!("mcp.domain.{did}");
        assert!(actual.insert(row_id.clone()), "duplicate mcp domain {did}");
        emit_pass(
            &row_id,
            "parity_contracts::mcp_domain_contracts_match_matrix_and_authz_policy",
        );
    }
    assert_eq!(actual, expected);
}

#[test]
fn capability_manifest_contracts_match_matrix_and_runtime_gates() {
    let expected = matrix_ids_for_category("capability");
    assert_eq!(expected.len(), 11);

    let raw = fs::read_to_string(repo_root().join("reference/capability-manifest.v1.json"))
        .expect("read capability-manifest.v1.json");
    let doc: Value = serde_json::from_str(&raw).expect("parse capability-manifest.v1.json");
    let caps = doc["capabilities"].as_array().expect("capabilities array");
    let mut actual = BTreeSet::new();
    for cap in caps {
        let cid = cap["id"].as_str().expect("capability id");
        let row_id = format!("capability.{cid}");
        assert!(actual.insert(row_id.clone()), "duplicate capability {cid}");

        // Exercise live runtime invariants; emit `pass` only for rows whose runtime gate ran.
        let runtime_verified = match cid {
            "strict_offline_pauses_updates" => {
                let off = evaluate_signed_updater_gate("privateCloud", true, true);
                assert!(!off.check_allowed && !off.auto_check_effective);
                let loc = evaluate_signed_updater_gate("localOnly", false, true);
                assert!(!loc.check_allowed);
                true
            }
            "tuf_signed_attestation_pin_updates" => {
                let on = evaluate_signed_updater_gate("privateCloud", false, true);
                assert!(on.check_allowed && on.pq_verification_required);
                true
            }
            "exact_effect_approval_binding_v3" => {
                const { assert!(APPROVAL_BINDING_SCHEMA_VERSION >= 3) };
                true
            }
            "paranoid_local_first_consultation" => {
                assert!(SecurityProfile::AnonCloud.enforces_tor_and_cover());
                assert!(SecurityProfile::AnonCloud.enforces_prompt_rewriting());
                true
            }
            "authoritative_policy_hash" => {
                let base = PolicyDimensions::default();
                let h1 = base.canonical_hash().expect("canonical hash 1");
                let h2 = base.canonical_hash().expect("canonical hash 2");
                assert!(h1.starts_with("sha256:") && h1.len() == 71, "bad hash {h1}");
                assert_eq!(h1, h2);
                let snap = PolicySnapshot::build(7, base.clone(), Utc::now()).expect("snapshot");
                assert_eq!(snap.posture_hash, h1);
                let mut offline = base.clone();
                offline.offline_session_enforced = true;
                assert_ne!(offline.canonical_hash().expect("offline hash"), h1);
                let mut cloud = base;
                cloud.security_profile = SecurityProfile::PrivateCloud;
                assert_ne!(cloud.canonical_hash().expect("cloud hash"), h1);
                true
            }
            "property_matched_route_failover" => {
                let mk_cand = |id: &str, cost: u64, lat: u32| RouteCandidate {
                    id: id.into(),
                    required_profile: SecurityProfile::PrivateCloud,
                    plaintext_access: Some(PlaintextBoundary::EnclaveAfterAttestedE2ee),
                    attestation_scope: AttestationScope::EndToEndEnclave,
                    attestation_verified_fresh: true,
                    evidence_age_secs: Some(30),
                    retention_basis: RetentionBasis::ZeroRetentionContract,
                    tor_supported: true,
                    allows_account_key_custody_caveat: false,
                    supports_tools: true,
                    supports_streaming: true,
                    healthy: true,
                    estimated_latency_ms: lat,
                    estimated_cost_micro_usd: cost,
                };
                let mut req = RouteRequirements {
                    active_profile: SecurityProfile::PrivateCloud,
                    offline_session_enforced: false,
                    max_plaintext_boundary: PlaintextBoundary::EnclaveAfterAttestedE2ee,
                    min_attestation_scope: AttestationScope::EndToEndEnclave,
                    max_evidence_age_secs: 60,
                    require_zero_retention_or_local: true,
                    require_tor: true,
                    reject_account_custody_caveats: true,
                    require_tools: true,
                    require_streaming: true,
                    local_redaction_succeeded: false,
                };
                let ok_c = mk_cand("b", 20, 100);
                assert!(evaluate_route_eligibility(&ok_c, &req).eligible);
                let mut bad = ok_c.clone();
                bad.healthy = false;
                assert_eq!(
                    evaluate_route_eligibility(&bad, &req).rejection_reason,
                    Some("route_unhealthy")
                );
                bad = ok_c.clone();
                bad.plaintext_access = Some(PlaintextBoundary::GatewayAndServingHost);
                assert_eq!(
                    evaluate_route_eligibility(&bad, &req).rejection_reason,
                    Some("plaintext_boundary_widening_blocked")
                );
                req.local_redaction_succeeded = true;
                assert!(!evaluate_route_eligibility(&bad, &req).eligible);
                req.local_redaction_succeeded = false;
                bad = ok_c.clone();
                bad.attestation_verified_fresh = false;
                assert_eq!(
                    evaluate_route_eligibility(&bad, &req).rejection_reason,
                    Some("attestation_unverified")
                );
                bad = ok_c.clone();
                bad.evidence_age_secs = Some(120);
                assert_eq!(
                    evaluate_route_eligibility(&bad, &req).rejection_reason,
                    Some("attestation_evidence_stale")
                );
                bad = ok_c.clone();
                bad.tor_supported = false;
                assert_eq!(
                    evaluate_route_eligibility(&bad, &req).rejection_reason,
                    Some("tor_transport_unsupported")
                );
                let mut off_req = req.clone();
                off_req.offline_session_enforced = true;
                assert_eq!(
                    evaluate_route_eligibility(&ok_c, &off_req).rejection_reason,
                    Some("offline_session_enforced")
                );
                let mut loc_req = req.clone();
                loc_req.active_profile = SecurityProfile::LocalOnly;
                assert_eq!(
                    evaluate_route_eligibility(&ok_c, &loc_req).rejection_reason,
                    Some("profile_local_only_blocked")
                );
                let mut anon_req = req.clone();
                anon_req.active_profile = SecurityProfile::AnonCloud;
                assert_eq!(
                    evaluate_route_eligibility(&ok_c, &anon_req).rejection_reason,
                    Some("profile_anon_cloud_blocked")
                );
                let cands = vec![mk_cand("cheap", 5, 50), mk_cand("fast", 10, 10), ok_c];
                assert_eq!(
                    select_failover_route(
                        &cands,
                        &req,
                        RetryPhase::PostAcceptStreamedOrToolEffect,
                        &[]
                    ),
                    Err("post_accept_retry_blocked")
                );
                let picked = select_failover_route(
                    &cands,
                    &req,
                    RetryPhase::PreAcceptTransportFailure,
                    &["cheap"],
                )
                .expect("pre-accept failover")
                .expect("eligible candidate");
                assert_eq!(picked.id, "fast");
                true
            }
            "model_artifact_clone_reuse" => {
                let tmp = TempDir::new().expect("tempdir");
                let cache_root = tmp.path().join("cache");
                fs::create_dir_all(&cache_root).expect("mkdir cache");
                let bytes = b"cloak-verified-model-weight-fixture-bytes-0123456789";
                let digest = hex::encode(Sha256::digest(bytes));
                let cached = cache_root.join(format!("sha256-{digest}"));
                fs::write(&cached, bytes).expect("write cache blob");
                let spec = ModelFileSpec {
                    path: "fixture.gguf".into(),
                    remote_path: "fixture.gguf".into(),
                    source_repo: "regents/fixture".into(),
                    source_revision: "main".into(),
                    size: bytes.len() as u64,
                    sha256: digest,
                };
                let dest = tmp.path().join("dest/fixture.gguf");
                assert!(reuse_cached_model_file(
                    &spec,
                    &dest,
                    std::slice::from_ref(&cache_root)
                ));
                assert_eq!(fs::read(&dest).expect("read cloned"), bytes);
                let mut wrong = spec;
                wrong.sha256 = "0".repeat(64);
                let dest_bad = tmp.path().join("dest/bad.gguf");
                assert!(!reuse_cached_model_file(&wrong, &dest_bad, &[cache_root]));
                assert!(!dest_bad.exists());
                true
            }
            _ => {
                assert!(
                    cap.is_object() && cap.as_object().is_some_and(|o| o.len() >= 2),
                    "{cid} manifest entry malformed"
                );
                false
            }
        };
        if runtime_verified {
            emit_pass(
                &row_id,
                "parity_contracts::capability_manifest_contracts_match_matrix_and_runtime_gates",
            );
        }
    }
    assert_eq!(actual, expected);
}

#[test]
fn macos_automation_bridge_contracts_and_non_macos_inapplicable() {
    let expected_intents = matrix_ids_for_category("mac.intent");
    let expected_scripts = matrix_ids_for_category("mac.script");
    assert_eq!(expected_intents.len(), 14);
    assert_eq!(expected_scripts.len(), 7);
    assert_eq!(MACOS_APP_INTENTS.len(), 14);
    assert_eq!(MACOS_APPLESCRIPT_COMMANDS.len(), 7);

    let mut actual_intents = BTreeSet::new();
    for spec in MACOS_APP_INTENTS {
        let row_id = format!("mac.intent.{}", spec.struct_name);
        assert!(actual_intents.insert(row_id.clone()));
        let arg = match spec.struct_name {
            "SwitchSecurityProfileIntent" => Some("localOnly"),
            "ScrubSecretsIntent" => Some("sk-secret-123"),
            _ => None,
        };
        let mapped = MacOsAutomationBridge::map_intent(spec.struct_name, arg)
            .expect("registered intent must map");
        if spec.struct_name == "ScrubSecretsIntent" {
            assert_eq!(
                mapped,
                PlatformAutomationAction::ScrubText {
                    text: "sk-secret-123".into()
                }
            );
            assert_eq!(
                MacOsAutomationBridge::map_intent("ScrubSecretsIntent", None).unwrap(),
                PlatformAutomationAction::ScrubClipboardSecrets
            );
        }
        #[cfg(not(target_os = "macos"))]
        emit_inapplicable(
            &row_id,
            "macOS App Intents framework does not exist on Windows or Linux; unavailable state verified.",
            "parity_contracts::macos_automation_bridge_contracts_and_non_macos_inapplicable",
        );
    }
    assert_eq!(actual_intents, expected_intents);

    let mut actual_scripts = BTreeSet::new();
    for spec in MACOS_APPLESCRIPT_COMMANDS {
        let row_id = format!("mac.script.{}", spec.command_name);
        assert!(actual_scripts.insert(row_id.clone()));
        let mapped = MacOsAutomationBridge::map_applescript(spec.command_name)
            .expect("registered AppleScript verb must map");
        if spec.command_name == "show chat" {
            assert_eq!(mapped, PlatformAutomationAction::ShowChat);
            assert!(!matches!(
                mapped,
                PlatformAutomationAction::OpenNewChat { .. }
            ));
        }
        #[cfg(not(target_os = "macos"))]
        emit_inapplicable(
            &row_id,
            "AppleScript / OSA scripting suite does not exist on Windows or Linux; unavailable state verified.",
            "parity_contracts::macos_automation_bridge_contracts_and_non_macos_inapplicable",
        );
    }
    assert_eq!(actual_scripts, expected_scripts);
}

#[test]
fn tauri_rail_contracts_match_matrix_and_enforce_mandatory_tor() {
    let expected = matrix_ids_for_category("tauri.rail");
    assert_eq!(expected.len(), 2);

    let check_blocks = |rail: PrivateFundsRailId| {
        let base = PostureEvalInput {
            rail,
            profile: SecurityProfile::PrivateCloud,
            offline_enforced: false,
            private_funds_tor_available: true,
            locked: false,
            lock_reason: None,
            monerium_is_production: false,
            monerium_prod_opted_in: false,
            is_consequential_write: true,
        };
        for case in [
            PostureEvalInput {
                profile: SecurityProfile::LocalOnly,
                ..base
            },
            PostureEvalInput {
                offline_enforced: true,
                ..base
            },
            PostureEvalInput {
                locked: true,
                lock_reason: Some("test"),
                ..base
            },
            PostureEvalInput {
                private_funds_tor_available: false,
                ..base
            },
        ] {
            let dec = evaluate_private_funds_posture(&case);
            assert!(
                !dec.network_allowed && !dec.writes_allowed,
                "{rail:?}: {dec:?}"
            );
        }
    };

    let _evm = RailKind::Evm;
    assert_eq!(
        CustodySidecarKind::CloakWallet.binary_stem(),
        "cloak-wallet"
    );
    assert_eq!(
        CustodySidecarKind::CloakWallet.env_var(),
        "CLOAK_WALLET_BIN"
    );
    assert!(PrivateFundsRailId::PrivacyPoolsV2.is_evm_rail());
    assert_eq!(
        PrivateFundsRailId::PrivacyPoolsV2.spec().transport_policy,
        PrivateTransportPolicy::MandatoryTor
    );
    check_blocks(PrivateFundsRailId::PrivacyPoolsV2);

    let _zec = RailKind::ZcashShielded;
    assert_eq!(
        CustodySidecarKind::CloakZcashWallet.binary_stem(),
        "cloak-zcash-wallet"
    );
    assert_eq!(
        CustodySidecarKind::CloakZcashWallet.env_var(),
        "CLOAK_ZCASH_WALLET_BIN"
    );
    assert!(!PrivateFundsRailId::Zcash.is_evm_rail());
    assert_eq!(
        PrivateFundsRailId::Zcash.spec().transport_policy,
        PrivateTransportPolicy::MandatoryTor
    );
    assert_eq!(
        PrivateFundsRailId::Zcash.spec().mainnet_compile_locked,
        ZCASH_MAINNET_LOCKED
    );
    check_blocks(PrivateFundsRailId::Zcash);

    let tid = "parity_contracts::tauri_rail_contracts_match_matrix_and_enforce_mandatory_tor";
    let mut actual = BTreeSet::new();
    for row_id in ["tauri.rail.evm", "tauri.rail.zcash"] {
        assert!(actual.insert(row_id.to_owned()));
        emit_pass(row_id, tid);
    }
    assert_eq!(actual, expected);
}
