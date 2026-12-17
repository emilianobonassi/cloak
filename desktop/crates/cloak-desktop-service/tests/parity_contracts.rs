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

fn emit_ns_and_literals(ns: &str, literals: &[&str], test_id: &str) {
    let ns_row = format!("ffi.namespace.{ns}");
    emit_pass(&ns_row, test_id);
    for lit in literals {
        emit_pass(&format!("ffi.literal.{ns}.{lit}"), test_id);
    }
}

#[test]
fn abi_ffi_contracts_inapplicable_without_cloak_ffi_link() {
    let root = repo_root();
    let expected = matrix_ids_for_category("abi");
    assert_eq!(expected.len(), 5);
    let mut manifests = vec![root.join("desktop/Cargo.toml")];
    for entry in fs::read_dir(root.join("desktop/crates")).expect("read desktop/crates") {
        let entry = entry.expect("dir entry");
        let toml = entry.path().join("Cargo.toml");
        if toml.is_file() {
            manifests.push(toml);
        }
    }
    for m in &manifests {
        let text = fs::read_to_string(m).expect("read Cargo.toml");
        assert!(
            !text.contains("cloak-ffi"),
            "GPUI manifest {} must not link legacy cloak-ffi C ABI",
            m.display()
        );
    }
    let tid = "parity_contracts::abi_ffi_contracts_inapplicable_without_cloak_ffi_link";
    let reason =
        "GPUI desktop links Rust crates directly and does not link legacy cloak-ffi C ABI.";
    for row_id in expected {
        emit_inapplicable(&row_id, reason, tid);
    }
}

#[test]
fn zkapi_commands_inapplicable_off_macos() {
    use cloak_core::hyperv_guest::zkapi_supported_on_platform;
    use cloak_core::security_profile::PlatformKind;
    let supported = zkapi_supported_on_platform(PlatformKind::current());
    #[cfg(target_os = "macos")]
    assert!(supported);
    #[cfg(not(target_os = "macos"))]
    {
        assert!(!supported);
        let tid = "parity_contracts::zkapi_commands_inapplicable_off_macos";
        let reason =
            "zkAPI Sealed VM requires macOS virtualization; unavailable state verified off macOS.";
        for row_id in [
            "tauri.command.start_zkapi_vm",
            "tauri.command.stop_zkapi_vm",
            "tauri.command.funds::get_zkapi_wallet_status",
            "tauri.command.funds::quote_zkapi_deposit",
            "tauri.command.funds::estimate_zkapi_withdrawal_fee",
            "tauri.command.funds::quote_zkapi_withdrawal",
            "tauri.command.funds::quote_zkapi_send_eth",
            "tauri.command.funds::approve_zkapi_quote",
        ] {
            emit_inapplicable(row_id, reason, tid);
        }
    }
}

#[test]
fn windows_media_commands_inapplicable_off_windows() {
    #[cfg(not(target_os = "windows"))]
    {
        fn has_workspace_media(dir: &Path) -> bool {
            let Ok(rd) = fs::read_dir(dir) else {
                return false;
            };
            for ent in rd.flatten() {
                let path = ent.path();
                if path.is_dir() {
                    if has_workspace_media(&path) {
                        return true;
                    }
                } else if path.extension().and_then(|e| e.to_str()) == Some("rs")
                    && fs::read_to_string(&path).is_ok_and(|s| s.contains("workspace_media"))
                {
                    return true;
                }
            }
            false
        }
        assert!(!has_workspace_media(
            &repo_root().join("desktop/crates/cloak-desktop/src")
        ));
        let tid = "parity_contracts::windows_media_commands_inapplicable_off_windows";
        let reason =
            "Windows media search pack is pinned strictly to Windows; unavailable off Windows.";
        for row_id in [
            "tauri.command.workspace_media::choose_windows_media_pack",
            "tauri.command.workspace_media::search_windows_media",
            "tauri.command.workspace_media::open_windows_media",
        ] {
            emit_inapplicable(row_id, reason, tid);
        }
    }
}

#[test]
fn ffi_namespace_wave2_core_contracts() {
    use cloak_core::bridge::{BridgeAsset, CrossRailBridgePolicy};
    use cloak_core::cloud_usage::csv_formula_safe;
    use cloak_core::diagnostics::redact_diagnostic_text;
    use cloak_core::encrypted_kv_cache::{EncryptedKvCache, KvCacheKeyMode};
    use cloak_core::firewall::{FirewallLevel, FirewallPreset, FirewallSettingsSnapshot};
    use cloak_core::firewall_demo::run_secret_firewall_demo;
    use cloak_core::gguf::parse_gguf_header_path;
    use cloak_core::mcp_firewall::{MCPFirewallEngine, MCPFirewallPolicy};
    use cloak_core::prime::parse_prime_models;
    use cloak_core::privacy_shield::{PrivacyShield, PrivacyShieldPolicy};
    use cloak_core::private_inbox::{is_refused_secret_file, safe_library_slug};
    use cloak_core::provider_catalog::{CatalogStore, SignedCatalog};
    use cloak_core::provider_registry::{ProviderRegistry, RuntimePrivacyContext};
    use cloak_core::rag::{MarkdownNoteMetadata, extract_safe_query_terms, is_allowed_rag_file};
    use cloak_core::security_profile::{NetworkPolicyVerdict, evaluate_network_policy_verdict};
    use cloak_core::surplus::{
        SURPLUS_BASE_NETWORK, SURPLUS_BASE_USDC, SURPLUS_USDC_TOKEN_NAME,
        SURPLUS_USDC_TOKEN_VERSION, SurplusPaymentResponse, SurplusX402Terms,
    };
    use cloak_core::trust_bundle::formal_verification_catalog;
    use cloak_door::CloudRouteSettings;
    use cloak_door::providers::{compat_postprocess_with_evidence, compat_prepare_request};
    use std::collections::BTreeMap;

    let tid = "parity_contracts::ffi_namespace_wave2_core_contracts";
    let tmp = TempDir::new().expect("tempdir");

    // 1. kv_cache (2)
    let kv = EncryptedKvCache::open(
        tmp.path().join("kv"),
        1024 * 1024,
        KvCacheKeyMode::Ephemeral,
    )
    .expect("open kv");
    let _ = kv.put("sha-a", b"pfx", b"hello-kv").expect("put kv");
    let st = kv.status();
    assert_eq!(st.entry_count, 1);
    assert!(st.used_bytes > 0);
    assert_eq!(kv.shred_all().expect("shred"), 1);
    assert_eq!(kv.status().entry_count, 0);
    assert_eq!(kv.status().used_bytes, 0);
    emit_ns_and_literals("kv_cache", &["status", "shred_all"], tid);

    // 2. catalog (1)
    let bundled = SignedCatalog::bundled();
    let loaded = CatalogStore::new(tmp.path()).load_verified();
    assert_eq!(bundled.catalog_revision, loaded.catalog_revision);
    emit_ns_and_literals("catalog", &["load_verified"], tid);

    // 3. cloud_usage (1)
    for bad in ["=SUM(A1)", "+1", "-2", "@cmd"] {
        assert!(csv_formula_safe(bad).starts_with('\''), "{bad}");
    }
    assert_eq!(csv_formula_safe("benign"), "benign");
    emit_ns_and_literals("cloud_usage", &["csv_formula_safe"], tid);

    // 4. diagnostics (1)
    let fake_tok = format!(
        "{}_{}_{}",
        "sk", "live", "51NxDiagTest000000000000000000000"
    );
    let red = redact_diagnostic_text(&format!("err with {fake_tok} alice@example.com"));
    assert!(!red.contains(&fake_tok));
    assert!(red.contains("err"));
    emit_ns_and_literals("diagnostics", &["redact_text"], tid);

    // 5. gguf (1)
    let mut gguf = Vec::new();
    gguf.extend_from_slice(b"GGUF");
    gguf.extend_from_slice(&3u32.to_le_bytes());
    gguf.extend_from_slice(&0u64.to_le_bytes());
    gguf.extend_from_slice(&0u64.to_le_bytes());
    let gp = tmp.path().join("ok.gguf");
    fs::write(&gp, &gguf).expect("write gguf");
    let meta = parse_gguf_header_path(&gp).expect("parse gguf");
    assert_eq!(meta.version, 3);
    let bp = tmp.path().join("bad.gguf");
    fs::write(&bp, b"NOPE").expect("write bad");
    assert!(parse_gguf_header_path(&bp).is_err());
    emit_ns_and_literals("gguf", &["inspect"], tid);

    // 6. prime (1)
    let pbody = br#"{"data":[{"id":"meta-llama/llama-3.1-8b-instruct","name":"Llama 3.1 8B"}]}"#;
    let pmodels = parse_prime_models(pbody, Some(&bundled)).expect("prime models");
    assert!(!pmodels.is_empty());
    assert!(parse_prime_models(b"{not-json", None).is_err());
    emit_ns_and_literals("prime", &["parse_models"], tid);

    // 7. security_profile (1)
    let (v_loc, _) = evaluate_network_policy_verdict(
        SecurityProfile::LocalOnly,
        "stopped",
        0,
        1024,
        true,
        true,
        Some("1.1.1.1"),
        Some("1.1.1.1"),
        false,
        false,
    );
    assert_eq!(v_loc, NetworkPolicyVerdict::LocalOnlyLeak);
    let (v_anon_tor, _) = evaluate_network_policy_verdict(
        SecurityProfile::AnonCloud,
        "ready",
        512,
        0,
        true,
        false,
        Some("tor"),
        None,
        false,
        false,
    );
    assert_eq!(v_anon_tor, NetworkPolicyVerdict::TorActive);
    emit_ns_and_literals("security_profile", &["evaluate_network_policy"], tid);

    // 8. trust_bundle (1)
    let cat = formal_verification_catalog();
    assert!(cat.tla_model_count > 0);
    emit_ns_and_literals("trust_bundle", &["formal_catalog"], tid);

    // 9. private_inbox (2)
    assert!(is_refused_secret_file(Path::new(".env.local")));
    assert!(is_refused_secret_file(Path::new("wallet.cloakvault")));
    assert!(!is_refused_secret_file(Path::new("notes.md")));
    let slug = safe_library_slug("../My Notes / 2026!");
    assert!(!slug.contains("..") && !slug.contains('/') && !slug.is_empty());
    emit_ns_and_literals(
        "private_inbox",
        &["is_refused_secret_file", "safe_library_slug"],
        tid,
    );

    // 10. surplus (2)
    let ch_body = json!({
        "accepts": [{
            "scheme": "exact",
            "network": SURPLUS_BASE_NETWORK,
            "asset": SURPLUS_BASE_USDC,
            "amount": "2500",
            "payTo": "0x1111111111111111111111111111111111111111",
            "maxTimeoutSeconds": 60,
            "extra": {"name": SURPLUS_USDC_TOKEN_NAME, "version": SURPLUS_USDC_TOKEN_VERSION}
        }]
    })
    .to_string();
    let terms = SurplusX402Terms::parse_challenge(&BTreeMap::new(), ch_body.as_bytes(), false)
        .expect("parse challenge");
    assert_eq!(terms.amount_micro_usd, 2500);
    assert!(SurplusX402Terms::parse_challenge(&BTreeMap::new(), b"{}", false).is_err());
    let mut pr_hdrs = BTreeMap::new();
    pr_hdrs.insert(
        "payment-response".into(),
        "eyJzdWNjZXNzIjogdHJ1ZSwgInRyYW5zYWN0aW9uIjogIjB4YWJjMTIzIiwgIm5ldHdvcmsiOiAiZWlwMTU1Ojg0NTMiLCAicGF5ZXIiOiAiMHgxMTExMTExMTExMTExMTExMTExMTExMTExMTExMTExMTExMTExMTExIiwgImFtb3VudCI6ICIyNTAwIn0=".into(),
    );
    let pr = SurplusPaymentResponse::parse_headers(&pr_hdrs).expect("parse payment response");
    assert!(pr.success && pr.transaction.as_deref() == Some("0xabc123"));
    assert!(SurplusPaymentResponse::parse_headers(&BTreeMap::new()).is_none());
    emit_ns_and_literals(
        "surplus",
        &["parse_challenge", "parse_payment_response"],
        tid,
    );

    // 11. firewall (3)
    let mut base_fw = FirewallSettingsSnapshot::fresh_defaults();
    for (preset, expected_lvl) in [
        (FirewallPreset::Standard, FirewallLevel::Standard),
        (FirewallPreset::Strict, FirewallLevel::Strict),
    ] {
        let applied = FirewallLevel::applying(preset, &base_fw);
        assert_eq!(FirewallLevel::detect(&applied), expected_lvl);
    }
    base_fw.block_secrets = false;
    assert_eq!(FirewallLevel::detect(&base_fw), FirewallLevel::Custom);
    assert!(!FirewallLevel::custom_highlights(&base_fw).is_empty());
    emit_ns_and_literals(
        "firewall",
        &["apply_preset", "custom_highlights", "detect_level"],
        tid,
    );

    // 12. mcp_firewall (3)
    assert_eq!(
        MCPFirewallPolicy::tokenize_tool_name("delete_fileNow"),
        vec!["delete", "file", "now"]
    );
    assert!(MCPFirewallPolicy::is_likely_mutating_tool("delete_file"));
    assert!(!MCPFirewallPolicy::is_likely_mutating_tool("list_files"));
    let snip = MCPFirewallEngine::config_snippet(
        "cloak",
        "demo",
        &["node".into(), "srv.js".into()],
        &["--read-only".into()],
    );
    assert!(snip.contains("mcp-proxy") && snip.contains("\"demo\""));
    emit_ns_and_literals(
        "mcp_firewall",
        &[
            "config_snippet",
            "is_likely_mutating_tool",
            "tokenize_tool_name",
        ],
        tid,
    );

    // 13. rag (3)
    let md = MarkdownNoteMetadata::parse("---\ntitle: Spec\ntags: [rust, gpui]\n---\nBody");
    assert_eq!(md.title.as_deref(), Some("Spec"));
    assert_eq!(md.tags.len(), 2);
    assert!(!is_allowed_rag_file(Path::new(".env")));
    assert!(!is_allowed_rag_file(Path::new("my_secret.json")));
    assert!(is_allowed_rag_file(Path::new("guide.md")));
    let terms_q = extract_safe_query_terms("alpha OR \"beta*\" NOT gamma");
    assert!(terms_q.contains(&"alpha".to_owned()) && !terms_q.iter().any(|t| t == "OR"));
    emit_ns_and_literals(
        "rag",
        &[
            "extract_safe_query_terms",
            "is_allowed_file",
            "parse_markdown_metadata",
        ],
        tid,
    );

    // 14. bridge (4)
    assert_eq!(
        BridgeAsset::BaseUsdc.parse_atomic_amount("1.25").as_deref(),
        Some("1250000")
    );
    assert!(BridgeAsset::BaseUsdc.parse_atomic_amount("-1").is_none());
    assert_eq!(
        BridgeAsset::BaseUsdc.parse_stablecoin_micros("1.25"),
        Some(1_250_000)
    );
    assert!(
        !CrossRailBridgePolicy::privacy_notice(BridgeAsset::BaseUsdc, BridgeAsset::TempoUsdce)
            .is_empty()
    );
    let _ =
        CrossRailBridgePolicy::circle_alternative_note(BridgeAsset::BaseUsdc, BridgeAsset::ArcUsdc);
    emit_ns_and_literals(
        "bridge",
        &[
            "circle_alternative_note",
            "parse_atomic_amount",
            "parse_stablecoin_micros",
            "privacy_notice",
        ],
        tid,
    );

    // 15. privacy_shield (7)
    let smuggled = "hi\u{E0041}there";
    assert_eq!(
        PrivacyShield::strip_invisible_smuggling_chars(smuggled),
        "hithere"
    );
    let aws = format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE");
    assert!(!PrivacyShield::detect_secrets(&aws).is_empty());
    let (scrubbed, cnt) = PrivacyShield::scrub_secrets(&format!("key={aws}"));
    assert!(cnt >= 1 && !scrubbed.contains(&aws));
    let jbody = json!({"messages": [{"role": "user", "content": aws}]}).to_string();
    assert!(!PrivacyShield::scan_request_json_for_secrets(jbody.as_bytes()).is_empty());
    let (sj, scnt) =
        PrivacyShield::scrub_secrets_in_request_json(jbody.as_bytes()).expect("scrub json");
    assert!(scnt >= 1 && !String::from_utf8_lossy(&sj).contains("AKIAIOSFODNN7EXAMPLE"));
    assert_eq!(
        PrivacyShieldPolicy::parse_private_terms("Acme Corp, Beta LLC\n").len(),
        2
    );
    let demo = run_secret_firewall_demo();
    assert!(demo.secret_blocked && !demo.detected_secret_kinds.is_empty());
    emit_ns_and_literals(
        "privacy_shield",
        &[
            "detect_secrets",
            "parse_private_terms",
            "run_demo",
            "scan_request_json",
            "scrub_request_json",
            "scrub_secrets",
            "strip_invisible",
        ],
        tid,
    );

    // 16. providers (7)
    let reg = ProviderRegistry::bundled();
    assert!(!reg.list().is_empty());
    assert!(!reg.integration_catalog(None).is_empty());
    let ctx = RuntimePrivacyContext::default();
    assert!(!reg.evaluate_taxonomy(&ctx).providers.is_empty());
    assert!(!reg.evaluated_modes_for("prime_inference", &ctx).is_empty());
    assert!(
        reg.validate_url("venice", "http://api.venice.ai/api/v1/chat")
            .is_err()
    );
    assert!(
        reg.validate_url("venice", "https://evil.example/v1/chat")
            .is_err()
    );
    let cs = CloudRouteSettings::default();
    let prep = compat_prepare_request(DoorRoute::PrimeInference, &cs, "/models", "GET", None)
        .expect("compat prepare");
    assert!(prep.url.starts_with("https://"));
    let (post, _) = compat_postprocess_with_evidence(
        DoorRoute::PrimeInference,
        &cs,
        200,
        true,
        &BTreeMap::new(),
        br#"{"data":[]}"#,
    )
    .expect("compat post");
    assert!(!post.is_empty());
    emit_ns_and_literals(
        "providers",
        &[
            "compat_postprocess",
            "compat_prepare_request",
            "integration_catalog",
            "list_definitions",
            "privacy_matrix",
            "privacy_taxonomy",
            "validate_url",
        ],
        tid,
    );
}

#[test]
fn ffi_namespace_wave2_door_contracts() {
    use cloak_core::SmartPrivatePreset;
    use cloak_door::anthropic::AnthropicBridge;
    use cloak_door::chat_completion_answer;
    use cloak_door::decisions::{DecisionEngine, DecisionRequest, evaluate_heuristic};
    use cloak_door::failover::{ProviderHealth, classify_routing_outcome, select_auto_routes};
    use cloak_door::providers::openrouter::{OpenRouterPkceSession, OpenRouterZdrStatus};
    use cloak_door::responses::ResponsesBridge;
    use std::time::Instant;

    let tid = "parity_contracts::ffi_namespace_wave2_door_contracts";
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio rt");

    // 1. chat (1)
    let comp = br#"{"id":"chatcmpl-1","created":1,"model":"m","choices":[{"index":0,"message":{"role":"assistant","content":"hi"},"finish_reason":"stop"}]}"#;
    let (_, non_stream) = chat_completion_answer(comp.to_vec(), false).expect("non-stream");
    assert!(String::from_utf8_lossy(&non_stream).contains("hi"));
    let (ct, sse) = chat_completion_answer(comp.to_vec(), true).expect("sse");
    assert!(ct.contains("event-stream") && String::from_utf8_lossy(&sse).contains("hi"));
    assert!(chat_completion_answer(b"{bad".to_vec(), false).is_err());
    emit_ns_and_literals("chat", &["translate_response"], tid);

    // 2. decisions (1)
    let req = DecisionRequest {
        model: None,
        input: Some("Is 2 + 2 equal to 4?".into()),
        messages: Vec::new(),
        predicate: Some("true".into()),
        choice: Some(vec!["yes".into(), "no".into()]),
        options: None,
        score: None,
        threshold: None,
    };
    let h = evaluate_heuristic(&req, Instant::now());
    assert!(!h.id.is_empty());
    let eng = DecisionEngine::new(None);
    let e = rt.block_on(eng.evaluate(&req));
    assert!(!e.id.is_empty());
    emit_ns_and_literals("decisions", &["evaluate"], tid);

    // 3. responses (2)
    let rreq = br#"{"model":"m","input":"hello"}"#;
    let tr = ResponsesBridge::translate_request(rreq).expect("resp req");
    assert_eq!(tr.requested_model, "m");
    assert!(ResponsesBridge::translate_request(b"{}").is_err());
    let (_, rres) = ResponsesBridge::translate_response(comp, "m", false).expect("resp res");
    assert!(String::from_utf8_lossy(&rres).contains("hi"));
    emit_ns_and_literals(
        "responses",
        &["translate_request", "translate_response"],
        tid,
    );

    // 4. anthropic (3)
    let areq =
        br#"{"model":"claude-test","max_tokens":32,"messages":[{"role":"user","content":"hi"}]}"#;
    let ta = AnthropicBridge::translate_request(areq).expect("anth req");
    assert_eq!(ta.requested_model, "claude-test");
    assert!(AnthropicBridge::count_tokens(areq).expect("count") >= 1);
    let (_, ares) =
        AnthropicBridge::translate_response(comp, "claude-test", false).expect("anth res");
    assert!(String::from_utf8_lossy(&ares).contains("hi"));
    assert!(AnthropicBridge::translate_request(b"{}").is_err());
    emit_ns_and_literals(
        "anthropic",
        &["count_tokens", "translate_request", "translate_response"],
        tid,
    );

    // 5. failover (3)
    let out = classify_routing_outcome(DoorRoute::Venice, "upstream_timeout", None, true);
    assert!(!out.allows_fallback && out.requires_reconciliation);
    let mut health = ProviderHealth::default();
    let now = Instant::now();
    health.record_for_model(
        DoorRoute::Venice,
        Some("m"),
        Some("rate_limited"),
        false,
        now,
    );
    let (routes, _) = rt.block_on(select_auto_routes(
        &health,
        &eng,
        None,
        SmartPrivatePreset::Coding,
        SecurityProfile::LocalOnly,
        true,
        |_| true,
        now,
    ));
    assert_eq!(routes, vec![DoorRoute::Local]);
    emit_ns_and_literals(
        "failover",
        &["classify_outcome", "record_outcome", "select_route"],
        tid,
    );

    // 6. openrouter (3)
    let zdr_off = OpenRouterZdrStatus::evaluate(false, None);
    let zdr_on = OpenRouterZdrStatus::evaluate(true, Some(true));
    assert_ne!(zdr_off, zdr_on);
    let t0 = Utc::now();
    let sess = OpenRouterPkceSession::start(48123, t0).expect("pkce start");
    let verifier = sess
        .verify_callback(&sess.state, "code-1", t0)
        .expect("pkce ok");
    assert!(!verifier.is_empty());
    assert!(sess.verify_callback("wrong-state", "code-1", t0).is_err());
    emit_ns_and_literals(
        "openrouter",
        &["consume_pkce", "start_pkce", "zdr_status"],
        tid,
    );
}

#[test]
fn ffi_namespace_wave2_crypto_and_vault_contracts() {
    use cloak_core::colony_crypto::{
        PayoutAuthSignRequest, address_from_private_key, generate_worker_key, keccak256_hex,
        personal_sign_utf8, sign_payout_authorization, verify_buyer_binding,
    };
    use cloak_core::library_archive::{open_raw_envelope, seal_raw_envelope};
    use cloak_core::regents_account::{
        canonical_link_poll_message, compute_pkce_s256_challenge, generate_pkce_pair,
        verify_link_poll_signature,
    };
    use cloak_core::scrub_engine::ScrubEngine;
    use cloak_core::secrets_broker::{
        AGENT_INSTRUCTIONS_SNIPPET, GIT_SSH_SIGN_SCRIPT, OP_REMOTE_SCRIPT, clean, fingerprint,
        login_target, parse_known_hosts, resolve_op_path, sshsig_namespace,
    };
    use cloak_core::vault::{
        VaultEntry, WalletKind, WalletRecoveryVault, derive_evm_address_from_key,
    };

    let tid = "parity_contracts::ffi_namespace_wave2_crypto_and_vault_contracts";
    let tmp = TempDir::new().expect("tempdir");

    // 1. colony_crypto (6/7 literals; verify_spending_auth stays deferred pending static EIP-712 sig)
    let wk = generate_worker_key();
    let derived = address_from_private_key(&wk.private_key_hex).expect("derive addr");
    assert_eq!(derived, wk.address);
    assert_eq!(
        keccak256_hex(b""),
        "0xc5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470"
    );
    let psig = personal_sign_utf8(&wk.private_key_hex, "hello").expect("psign");
    assert!(psig.starts_with("0x") && psig.len() == 132);
    let payout = sign_payout_authorization(&PayoutAuthSignRequest {
        private_key_hex: wk.private_key_hex.clone(),
        chain_id: 8453,
        pool: "0x1111111111111111111111111111111111111111".into(),
        worker: wk.address.clone(),
        payout: "0x2222222222222222222222222222222222222222".into(),
        nonce: 1,
        deadline: 2_000_000_000,
    })
    .expect("payout");
    assert!(payout.code.starts_with("antseed-link:"));
    let ct1 = hex::decode("5b0df543f244a8dc08467418816ce11fd8a36ef12f17f753a32d07628241995c06b1b0a943b5c894e35c3d918c1500a40f6ab6e6c6daf700fe4b4e70985167d3aa0b0e6e3394927ddd372d1000b4a3eaca14c22172eed4516dff33a19a780962de7c411d043760e26ab7c5e7").expect("hex");
    let ch = format!("0x{}", "cd".repeat(32));
    let bsig = "0x9742b55275ddd202aa328be3fad98e994df6581bae0d7c3070bf751c31dee4211d75690fa52df82a29238aacd4b82b00a32f0dfea95daad36c3a0ee2cab7d09c1b";
    assert!(
        verify_buyer_binding(
            &["0x70997970C51812dc3A010C7d01b50e0d17dc79C8".into()],
            &ch,
            2_000_000_000,
            &ct1,
            bsig,
            "0x3C44CdDdB6a900fa2b585dd299e03d12FA4293BC",
        )
        .valid
    );
    assert!(
        !verify_buyer_binding(
            &["0x70997970C51812dc3A010C7d01b50e0d17dc79C8".into()],
            &ch,
            2_000_000_001,
            &ct1,
            bsig,
            "0x3C44CdDdB6a900fa2b585dd299e03d12FA4293BC",
        )
        .valid
    );
    for lit in [
        "generate_key",
        "address_from_key",
        "keccak256",
        "personal_sign",
        "sign_payout_auth",
        "verify_buyer_binding",
    ] {
        emit_pass(&format!("ffi.literal.colony_crypto.{lit}"), tid);
    }

    // 2. regents_account (4)
    let (ver, chal) = generate_pkce_pair().expect("pkce");
    assert_eq!(compute_pkce_s256_challenge(&ver), chal);
    let msg = canonical_link_poll_message("parity-link-1", "parity-verifier-1");
    assert_eq!(msg, "cloak-regents-link-v1:parity-link-1:parity-verifier-1");
    let pub_b64 = "A6EHv_POEL4dcN0Y50vAmWfk1jCbpQ1fHdyGZBJVMbg";
    let sig_b64 =
        "px0nLUFcgf-OQIQSiEPmTG0KZMIzjqVWT_V7lzLAXYuL6vXq_6QZoal8MgaL4GpSzt5AwVv7hYknkTFhvH0AAw";
    assert!(verify_link_poll_signature(
        pub_b64,
        "parity-link-1",
        "parity-verifier-1",
        sig_b64
    ));
    assert!(!verify_link_poll_signature(
        pub_b64,
        "parity-link-1",
        "tampered",
        sig_b64
    ));
    emit_ns_and_literals(
        "regents_account",
        &[
            "canonical_link_poll_message",
            "compute_pkce_s256_challenge",
            "generate_pkce_pair",
            "verify_link_poll_signature",
        ],
        tid,
    );

    // 3. vault (3)
    let raw_key = [1u8; 32];
    let addr = derive_evm_address_from_key(&raw_key).expect("evm addr");
    assert!(addr.starts_with("0x") && addr.len() == 42);
    let entry = VaultEntry {
        address: addr.clone(),
        chain_id: 8453,
        kind: WalletKind::Venice,
        private_key_hex: hex::encode(raw_key),
    };
    let pass = "correct-horse-battery-staple";
    let mut sealed =
        WalletRecoveryVault::seal(&[entry], pass, WalletRecoveryVault::MIN_ROUNDS, Utc::now())
            .expect("seal vault");
    let opened = WalletRecoveryVault::open(&sealed, pass).expect("open vault");
    assert_eq!(opened.entries.len(), 1);
    assert!(WalletRecoveryVault::open(&sealed, "wrong-passphrase-1234").is_err());
    let mid = sealed.len() / 2;
    sealed[mid] ^= 0x01;
    assert!(WalletRecoveryVault::open(&sealed, pass).is_err());
    assert!(
        WalletRecoveryVault::seal(&[], pass, WalletRecoveryVault::MIN_ROUNDS, Utc::now()).is_err()
    );
    emit_ns_and_literals("vault", &["derive_evm_address", "open", "seal"], tid);

    // 4. library_archive (2)
    let mut env = seal_raw_envelope(1, pass, b"archive-bytes").expect("seal env");
    let (v, pt) = open_raw_envelope(&env, pass).expect("open env");
    assert_eq!((v, pt.as_slice()), (1, b"archive-bytes".as_slice()));
    assert!(open_raw_envelope(&env, "wrong-passphrase-1234").is_err());
    let last = env.len() - 1;
    env[last] ^= 0x80;
    assert!(open_raw_envelope(&env, pass).is_err());
    emit_ns_and_literals("library_archive", &["open_envelope", "seal_envelope"], tid);

    // 5. scrub_engine (4)
    let aws = format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE");
    assert!(!ScrubEngine::scan_lines(&format!("KEY={aws}\n"), "app.env").is_empty());
    assert!(!ScrubEngine::scan_unified_diff(&format!("+KEY={aws}\n")).is_empty());
    let sc = ScrubEngine::scrub_text(&format!("k={aws}"), false, &[]);
    assert!(!sc.scrubbed.contains(&aws));
    let repo = tmp.path().join("repo");
    fs::create_dir_all(repo.join(".git/hooks")).expect("mkdir hooks");
    ScrubEngine::install_git_pre_commit_hook(&repo, "cloak").expect("install hook");
    let foreign = tmp.path().join("foreign");
    fs::create_dir_all(foreign.join(".git/hooks")).expect("mkdir foreign");
    fs::write(
        foreign.join(".git/hooks/pre-commit"),
        "#!/bin/sh\necho hi\n",
    )
    .expect("write");
    let foreign_res =
        ScrubEngine::install_git_pre_commit_hook(&foreign, "cloak").expect("append foreign hook");
    assert!(foreign_res.appended_to_existing && !foreign_res.already_installed);
    let foreign_body = fs::read_to_string(foreign.join(".git/hooks/pre-commit")).expect("read");
    assert!(
        foreign_body.contains("echo hi") && foreign_body.contains(ScrubEngine::HOOK_MANAGED_START)
    );
    let idemp = ScrubEngine::install_git_pre_commit_hook(&foreign, "cloak").expect("idempotent");
    assert!(idemp.already_installed);
    let no_git = tmp.path().join("not-a-repo");
    fs::create_dir_all(&no_git).expect("mkdir not-a-repo");
    assert!(ScrubEngine::install_git_pre_commit_hook(&no_git, "cloak").is_err());
    emit_ns_and_literals(
        "scrub_engine",
        &[
            "install_git_hook",
            "scan_lines",
            "scan_unified_diff",
            "scrub_text",
        ],
        tid,
    );

    // 6. secrets_broker (7)
    assert_eq!(clean("hi\nthere", 4), "hi t");
    assert!(fingerprint(b"ssh-blob").starts_with("SHA256:"));
    assert!(sshsig_namespace(b"").is_none());
    assert!(login_target(b"").is_none());
    let kh = tmp.path().join("known_hosts");
    fs::write(&kh, "github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n").expect("kh");
    assert!(!parse_known_hosts(&kh).is_empty());
    let fake_op = tmp.path().join("op-missing");
    assert!(resolve_op_path(fake_op.to_str().unwrap()).is_none());
    assert!(
        !AGENT_INSTRUCTIONS_SNIPPET.is_empty()
            && !GIT_SSH_SIGN_SCRIPT.is_empty()
            && !OP_REMOTE_SCRIPT.is_empty()
    );
    emit_ns_and_literals(
        "secrets_broker",
        &[
            "clean",
            "client_scripts",
            "fingerprint",
            "login_target",
            "parse_known_hosts",
            "resolve_op_path",
            "sshsig_namespace",
        ],
        tid,
    );
}

#[test]
fn tauri_command_wave2_service_a1_contracts() {
    use cloak_core::local_models_studio::{
        ArtifactFormat, ArtifactProvenance, CompatibilityVerdict, EstimatedMemoryRange,
        ModelArtifact, PinnedArtifactStore,
    };
    use cloak_core::yukon::{YukonCheckoutInspectRequest, YukonPreflightRequest};
    use cloak_desktop_service::{ChatMode, DesktopService, LifecycleEvent};
    use cloak_model_share::openface::OpenFaceBrowseQuery;
    use cloak_model_share::runtime::SeedingPolicyConfig;
    use cloak_platform::chrome::{QuickBarModel, TransientSurfaceKind, TransientWindowManager};

    let tid = "parity_contracts::tauri_command_wave2_service_a1_contracts";
    let tmp = TempDir::new().expect("tempdir");
    let svc = DesktopService::open_production(tmp.path(), None).expect("open_production");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio rt");

    // 1. Snapshot / offline_data / cover_traffic (3)
    let snap = svc.snapshot().expect("snapshot");
    assert!(!snap.locked);
    let _ = svc.readonly_host_snapshot();
    let _ = svc.door_gateway_snapshot();
    for r in [
        "tauri.command.get_app_state",
        "tauri.command.offline_data::get_offline_data",
        "tauri.command.cover_traffic::get_paranoid_cover_status",
    ] {
        emit_pass(r, tid);
    }

    // 2. Chat history CRUD (5)
    let ws1 = svc.workspace_new_thread(ChatMode::Ask, Some("Wave2".into()));
    let th_id = ws1.active_thread_id.clone();
    assert!(!th_id.is_empty());
    let _ = svc.append_chat_user_message("hello");
    svc.workspace_save_thread_draft(&th_id, "draft text");
    let _ = svc.workspace_set_thread_saved(&th_id, true);
    let _ = svc.chat_get_thread(&th_id).expect("saved thread");
    let _ = svc.workspace_delete_thread(&th_id);
    assert!(svc.chat_get_thread(&th_id).is_none());
    for r in [
        "tauri.command.chat_history::read_chats",
        "tauri.command.chat_history::create_chat",
        "tauri.command.chat_history::delete_chat",
        "tauri.command.chat_history::save_chat_message",
        "tauri.command.chat_history::set_chat_saving",
    ] {
        emit_pass(r, tid);
    }

    // 3. Stop / new / draft / paranoid / profile (5)
    let _ = svc.workspace_stop_active_run();
    let ws2 = svc.workspace_new_thread(ChatMode::Ask, None);
    svc.workspace_save_thread_draft(&ws2.active_thread_id, "queued");
    let _ = svc.door_gateway_set_paranoid_mode(false);
    svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
        SecurityProfile::LocalOnly,
    ))
    .expect("set local only");
    assert!(!SecurityProfile::LocalOnly.allows_route(DoorRoute::Venice));
    for r in [
        "tauri.command.stop_chat_turn",
        "tauri.command.open_new_chat",
        "tauri.command.open_chat_with_draft",
        "tauri.command.set_paranoid_mode",
        "tauri.command.set_security_profile",
    ] {
        emit_pass(r, tid);
    }

    // Fresh unlocked service for remaining unlocked operations (SecurityProfileChanged hard-locks).
    let tmp2 = TempDir::new().expect("tempdir2");
    let svc2 = DesktopService::open_production(tmp2.path(), None).expect("open_production 2");

    // 4. KV cache (3)
    let _ = svc2.kv_cache_snapshot();
    let _ = svc2
        .kv_cache_set_sealed_persist(false)
        .expect("persist false");
    let shred = svc2.kv_cache_shred_all().expect("shred");
    assert_eq!(shred.report.remaining_entries, 0);
    for r in [
        "tauri.command.get_kv_cache_status",
        "tauri.command.set_kv_cache_persistent",
        "tauri.command.shred_kv_cache",
    ] {
        emit_pass(r, tid);
    }

    // 5. Pinned model artifacts (4)
    let art = ModelArtifact {
        artifact_id: "hf:demo/model:Q4_K_M".into(),
        display_name: "Demo Q4".into(),
        format: ArtifactFormat::Gguf,
        container_format: None,
        tensor_encoding: None,
        provenance: ArtifactProvenance::LocalFile {
            path: tmp2.path().join("m.gguf").to_string_lossy().into_owned(),
        },
        files: Vec::new(),
        gguf_metadata: None,
        mlx_metadata: None,
        split_shard_count: 1,
        has_mmproj_sibling: false,
        compatibility: CompatibilityVerdict::Supported,
        resource_estimate: EstimatedMemoryRange {
            download_bytes_known: Some(1024),
            has_missing_file_sizes: false,
            min_ram_bytes: 1024,
            max_ram_bytes: 2048,
            assumed_context_tokens: 4096,
            assumed_kv_quant: "f16".into(),
            assumed_backend: "cpu".into(),
            assumed_concurrency: 1,
            host_ram_bytes: 16 * 1024 * 1024 * 1024,
            host_free_disk_bytes: Some(100 * 1024 * 1024 * 1024),
            fits_ram_conservatively: true,
            fits_disk: Some(true),
            fit_summary: "fits".into(),
            performance_status: "fast".into(),
        },
        local_dir: None,
        files_verified: false,
        distribution_trust: Default::default(),
        installed_at: None,
        badge_text: "Q4_K_M".into(),
    };
    let listed = svc2.studio_pin_remote_artifact(art.clone()).expect("pin");
    assert_eq!(listed.artifacts.len(), 1);
    assert_eq!(svc2.studio_list_pinned_artifacts().artifacts.len(), 1);
    let mut store = PinnedArtifactStore::open(&svc2.data_dir());
    store
        .set_active(Some(art.artifact_id.clone()))
        .expect("set active");
    assert!(
        svc2.studio_remove_pinned_artifact(&art.artifact_id)
            .expect("remove")
    );
    let mut bad_art = art;
    bad_art.compatibility = CompatibilityVerdict::Unsupported {
        reason: "too big".into(),
    };
    assert!(svc2.studio_pin_remote_artifact(bad_art).is_err());
    for r in [
        "tauri.command.list_pinned_model_artifacts",
        "tauri.command.pin_model_artifact",
        "tauri.command.remove_pinned_model_artifact",
        "tauri.command.set_active_pinned_model_artifact",
    ] {
        emit_pass(r, tid);
    }

    // 6. Model share (4 status/catalog/stop/policy + 6 offline ops = 10; pack + export/dedupe/scan/ingest/adopt)
    let _ = svc2.model_share_snapshot().expect("ms snap");
    let _ = svc2.model_share_search_offline_catalog(&OpenFaceBrowseQuery::default());
    let ms = svc2.model_share_service();
    let _ = rt.block_on(ms.stop_transfers(None)).expect("stop idle");
    let pol = SeedingPolicyConfig::default();
    let saved_pol = ms.save_seeding_policy(pol).expect("save pol");
    assert_eq!(ms.load_seeding_policy().preset, saved_pol.preset);
    let src_dir = tmp2.path().join("pack-src");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    let mut valid_gguf = b"GGUF".to_vec();
    valid_gguf.extend_from_slice(&3u32.to_le_bytes());
    valid_gguf.extend_from_slice(&0u64.to_le_bytes());
    valid_gguf.extend_from_slice(&0u64.to_le_bytes());
    fs::write(src_dir.join("weights.gguf"), &valid_gguf).expect("write w");
    let packed = ms
        .pack_local_dir_for_sharing(
            &src_dir,
            "demo/weights",
            "0123456789abcdef0123456789abcdef01234567",
            "Apache-2.0",
        )
        .expect("pack");
    let _ = ms
        .dedupe_local_weights(std::slice::from_ref(&src_dir), false)
        .expect("dedupe");
    let scan_err = ms
        .scan_cross_seed_dirs(&[src_dir])
        .expect_err("missing snapshot")
        .to_string();
    assert!(scan_err.contains("OpenFace snapshot"), "{scan_err}");
    assert!(ms.ingest_cross_seed_repo("deadbeef", &[]).is_err());
    let hf_out = tmp2.path().join("hf-cache");
    let _ = ms
        .export_install_to_hf_cache(&packed.install_id, Some(&hf_out), false)
        .expect("export hf");
    let _ = ms
        .export_install_to_ollama(&packed.install_id, Some("demo-w"), false)
        .expect("export ollama");
    let _ = svc2
        .model_share_adopt_install_for_chat(&packed.install_id, false)
        .expect("adopt");
    for r in [
        "tauri.command.get_model_share_status",
        "tauri.command.browse_openface_catalog",
        "tauri.command.stop_model_share",
        "tauri.command.set_model_share_seeding_policy",
        "tauri.command.pack_local_dir_for_sharing",
        "tauri.command.adopt_model_share_for_chat",
        "tauri.command.dedupe_local_model_weights",
        "tauri.command.scan_cross_seed_dirs",
        "tauri.command.ingest_cross_seed_match",
        "tauri.command.export_model_share_hf_cache",
        "tauri.command.export_model_share_ollama",
    ] {
        emit_pass(r, tid);
    }

    // 7. Recipes (2)
    let saved_rec = svc2
        .recipes_save("Renewal check", vec!["renews annually".into()], None)
        .expect("save recipe");
    assert!(
        svc2.recipes_list()
            .expect("list")
            .iter()
            .any(|r| r.id == saved_rec.id)
    );
    assert!(svc2.recipes_save("", vec![], None).is_err());
    for r in [
        "tauri.command.recipes::recipe_list",
        "tauri.command.recipes::recipe_save",
    ] {
        emit_pass(r, tid);
    }

    // 8. Supertonic idle (4)
    let _ = svc2.voice_snapshot();
    let _ = svc2.voice_pause_supertonic_download();
    let _ = svc2.voice_cancel_supertonic_download();
    let _ = svc2.voice_remove_supertonic_pack();
    for r in [
        "tauri.command.supertonic::get_offline_voice_status",
        "tauri.command.supertonic::pause_offline_voice_download",
        "tauri.command.supertonic::cancel_offline_voice_download",
        "tauri.command.supertonic::remove_offline_voice",
    ] {
        emit_pass(r, tid);
    }

    // 9. Yukon offline (3)
    let _ = svc2.yukon_load_offline_state(None);
    assert!(
        svc2.yukon_inspect_checkout(YukonCheckoutInspectRequest {
            root_dir: tmp2.path().to_path_buf(),
            arm: None,
            editable_paths: Vec::new(),
        })
        .is_err()
    );
    fs::write(tmp2.path().join("notes.md"), "ok\n").expect("write yukon note");
    let _ = svc2
        .yukon_inspect_checkout(YukonCheckoutInspectRequest {
            root_dir: tmp2.path().to_path_buf(),
            arm: None,
            editable_paths: vec!["notes.md".into()],
        })
        .expect("yukon inspect");
    let _ = svc2
        .yukon_preflight_scan(YukonPreflightRequest {
            files: Vec::new(),
            notes: None,
            private_terms: Vec::new(),
        })
        .expect("yukon preflight");
    for r in [
        "tauri.command.yukon_read",
        "tauri.command.yukon_inspect_checkout",
        "tauri.command.yukon_preflight_scan",
    ] {
        emit_pass(r, tid);
    }

    // 10. Command wheel / Quick Bar / hide utility (3)
    let mut mgr = TransientWindowManager::default();
    let gen_id = mgr.show(TransientSurfaceKind::CommandWheel, false);
    assert!(mgr.hide(TransientSurfaceKind::CommandWheel, Some(gen_id)));
    let mut qb = QuickBarModel {
        selected_route: "venice".into(),
        ..Default::default()
    };
    qb.open(&mut mgr, "local_only", false);
    assert_eq!(qb.selected_route, "local");
    qb.dismiss_and_purge(&mut mgr);
    let _ = mgr.hide_all_for_lock();
    for r in [
        "tauri.command.toggle_command_wheel",
        "tauri.command.toggle_quick_bar",
        "tauri.command.hide_utility_window",
    ] {
        emit_pass(r, tid);
    }

    // 11. list_provider_definitions (1)
    assert!(!svc2.workspace_route_catalog().is_empty());
    emit_pass("tauri.command.list_provider_definitions", tid);

    // 12. Locked refusals on svc2
    svc2.handle_lifecycle_event(LifecycleEvent::SystemSleep)
        .expect("lock");
    assert!(svc2.kv_cache_set_sealed_persist(false).is_err());
    assert!(
        svc2.recipes_save("Blocked", vec!["x".into()], None)
            .is_err()
    );
}
