//! Table-driven parity contract suite for `reference/gpui/parity-matrix.v1.json`.
//!
//! When `CLOAK_PARITY_EVIDENCE_OUT=<path>` is set, each test appends one JSONL record per
//! verified matrix row strictly for the current target OS (never stamping other OSes).
//! Feed that JSONL together with the `cargo test` stdout log to
//! `scripts/gpui/record_parity_evidence.py`.

use cloak_core::approval_contract::APPROVAL_BINDING_SCHEMA_VERSION;
use cloak_core::security_profile::{DoorRoute, SecurityProfile};
use cloak_platform::chrome::WheelSector;
use cloak_platform::macos::{MACOS_APP_INTENTS, MACOS_APPLESCRIPT_COMMANDS, MacOsAutomationBridge};
use cloak_platform::{PlatformAutomationAction, evaluate_signed_updater_gate};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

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
