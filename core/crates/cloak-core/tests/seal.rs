#![cfg(feature = "dev-private-funds")]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::time::Instant;

use cloak_core::memory_governor::{HeavyModelKind, MemoryGovernor};
use cloak_core::seal::{
    BACKUP_WARNING, MAX_CLI_OUTPUT_BYTES, PROVER_MIN_HEADROOM_BYTES, SEAL_ADDRESS_LEN,
    SEAL_MAINNET_AUDITED, SEPOLIA_CHAIN_ID, SEPOLIA_DEFAULT_RPC_URL, SEPOLIA_DEPLOYMENT_BLOCK,
    SEPOLIA_POOL, SEPOLIA_RFQ_ADAPTER, SealAction, build_cli_invocation, build_seatbelt_profile,
    check_prover_memory, enforce_network_policy, parse_balance_envelope, parse_cli_envelope,
    redact_seal_secrets, registry_snapshot, reject_http_redirect_status,
    validate_deployment_config, validate_endpoint_url, validate_seal_address,
    write_encrypted_backup_atomic,
};
use cloak_core::security_profile::SecurityProfile;
use serde_json::json;

// Official upstream SPEC §4.13 valid test vector ("abandon ... art" synthetic test account, zero funds).
const VALID_SEAL_ADDRESS: &str = "SEAL_AMMrbCLypqOBCipoVJeNLbPaNDTGnuCjbLDtVoXFXEebLFUOYDGxellJGVbtUewSCxeCCHDPhPtqoBwoIPYcdkRcmuSTgnqrpomURUoIAwVBqtONXayzkMvLKgVPDqiGITFNyhCIQNfCPyHIIZvgBaOWbmDyFwZgAtEASfxNgnRnmLfnvuUGJmtBsnbvGZEkTJHNxSXdDFTSkBtjObVMKqSXzAVhJljiaXsXOrMmHypmvfGzWwFvgLMyHyMMfwGGnYNhMfhgpiibLOZflhpQyTtFXmGAPJwgRyZJHOcqOlTuKfSBeqntEOHhQKvKFyRmPIlVWhRqRYKArNYyuPLSHvMXDsRQivYXqAdTRwALTfUpjMvQcDMAgSSrYvmrUvvgIGEmRwDscTMhfQZDPBynpmmJkcBhgCHbhRWpRmrWgroWrzOutrgWnKWnVmbovujGrfDCokrWnFLCMfRfxzvffeAXNXXqzDefVlIoMFwTUWIGAeuHRUieGtCXBgWgaHIwwGNCayaxHKWXIntiWYQDIUGnefrnSOyBPCpBnnAFGDrUmMjLXOGQpdvrrwKkbcxboaiuSPZqCXWdSkImvVwfvwJVCxMgBkPDNHCWufstPFhiHePMQNRNVAMelbLlpIiPKsigLbcxkJEddFjMExukZeHROvXCFBZgdRyRLRUZNvtsfIMWWxBoCgHaTXJvWYlhwunCZFRhTMzFKviUFzuuWAWVcOCmusaqvAsiURknDsMOhaTkbvgpwMUmVjZZPaRkDUOeytFYoeiQSuiuZhkhSmEzJEEpWUsvYdixVUtuZlLxyhpWhsYOAgJyFZUuZIPLTEtvXHqkAtcoQnscuhVbjCCbbwIFOmBWntgoCLTzQTsrwhGNTYXJRxEDzINYGxEtVvNoAebSYDUQurHelZUoVDtHNsdSATwLsMBJzcplLXewWEGQSPEJwLBIOlKnRBXwNSDSAnZFjMFdaOmlCtlfKuJwciqYNLZAPNjQbNksXMsRaIUiPiKyRoFvyquxITEppqdmciPtipFmAOYTFlEMJfVOjjHWcFsiBZbXNOzZIKhMZbFjzTFNYaTGElRjpoNnKtFxrCeYruelZNohPqKyxNTzplLDwVoTSYXbIcjAFVKynnFyVRbxUoNdWzMtHGJvjCoKhrkkVnGvKGrGRaKibCKbNNEsDyRSveppOuWbYSbQcyGkOzyBlUQcVcDYzJbKbMbaEQzfRbNDAKNMmYOeHUYQLtxuyYIuZWVRNFMVqWFNGnIQMynFWPBuKsWVfLDqZiNOxzjnPDFDhJvMDgDtKiShAceusIKOiBmQWkVrOFZYZRJTsVZrWfrTNvIlGEktylgjHUIrZCbrlTxSNmCgBSWcTEMlKbCOnkYODrZFXuHTPFDEJcEKQTGHSyBtfZdUpXRsrLcTWQPIRjIduJYadvGTfWTjkzcNDDgVFHEPVDZgqudugHGNIENJpYsCUXXefSXeSOXqUNYKnJzYkXXWgWkGyDcxFoRtwIVXDYAvfMjyLXyjHqBhVVgFwePmelzStnsvZoygDrZtHjNrTkPNJhpxYBzLAgumNXRkNrdjedhoFRxEmzYESDZdWLjcPNKsZOylusEyxkClYGNShVnPXebRLSoMOnHZBMtedawUUeAcvniVUbHVIvRJzzSBMGqDfzHviXKvRmGCNzwiGiUjWCfPEhFODfYIwEwCMxLvVFMNOENcFlfXKncePWhkICskhbJBiUsRbnJUMbkXlJnidmCDy";

// Upstream rejected vector: low-order X25519 key (passes prefix, length, alphabet, Luhn, block, suite, checksum, field, ML-KEM).
const REJECTED_LOW_ORDER_X25519: &str = "SEAL_AMMrbCLypqOBCipoVJeNLbPaNDTGnuCjbLDtVoXFXEebLFUOYDGxellJGVbtUewSCxeCCHDPhPtqoBwoIPYcdkRcmuSTgnqrpomURUoIAwVBqtONXayzkMvLKgVPDqiGITFNyhCIQNfCPyHIIZvgBaOWbmDyFwZgAtEASfxNgnRnmLfnvuUGJmtBsnbvGZEkTJHNxSXdDFTSkBtjObVMKqSXzAVhJljiaXsXOrMmHypmvfGzWwFvgLMyHyMMfwGGnYNhMfhgpiibLOZflhpQyTtFXmGAPJwgRyZJHOcqOlTuKfSBeqntEOHhQKvKFyRmPIlVWhRqRYKArNYyuPLSHvMXDsRQivYXqAdTRwALTfUpjMvQcDMAgSSrYvmrUvvgIGEmRwDscTMhfQZDPBynpmmJkcBhgCHbhRWpRmrWgroWrzOutrgWnKWnVmbovujGrfDCokrWnFLCMfRfxzvffeAXNXXqzDefVlIoMFwTUWIGAeuHRUieGtCXBgWgaHIwwGNCayaxHKWXIntiWYQDIUGnefrnSOyBPCpBnnAFGDrUmMjLXOGQpdvrrwKkbcxboaiuSPZqCXWdSkImvVwfvwJVCxMgBkPDNHCWufstPFhiHePMQNRNVAMelbLlpIiPKsigLbcxkJEddFjMExukZeHROvXCFBZgdRyRLRUZNvtsfIMWWxBoCgHaTXJvWYlhwunCZFRhTMzFKviUFzuuWAWVcOCmusaqvAsiURknDsMOhaTkbvgpwMUmVjZZPaRkDUOeytFYoeiQSuiuZhkhSmEzJEEpWUsvYdixVUtuZlLxyhpWhsYOAgJyFZUuZIPLTEtvXHqkAtcoQnscuhVbjCCbbwIFOmBWntgoCLTzQTsrwhGNTYXJRxEDzINYGxEtVvNoAebSYDUQurHelZUoVDtHNsdSATwLsMBJzcplLXewWEGQSPEJwLBIOlKnRBXwNSDSAnZFjMFdaOmlCtlfKuJwciqYNLZAPNjQbNksXMsRaIUiPiKyRoFvyquxITEppqdmciPtipFmAOYTFlEMJfVOjjHWcFsiBZbXNOzZIKhMZbFjzTFNYaTGElRjpoNnKtFxrCeYruelZNohPqKyxNTzplLDwVoTSYXbIcjAFVKynnFyVRbxUoNdWzMtHGJvjCoKhrkkVnGvKGrGRaKibCKbNNEsDyRSveppOuWbYSbQcyGkOzyBlUQcVcDYzJbKbMbaEQzfRbNDAKNMmYOeHUYQLtxuyYIuZWVRNFMVqWFNGnIQMynFWPBuKsWVfLDqZiNOxzjnPDFDhJvMDgDtKiShAceusIKOiBmQWkVrOFZYZRJTsVZrWfrTNvIlGEktylgjHUIrZCbrlTxSNmCgBSWcTEMlKbCOnkYODrZFXuHTPFDEJcEKQTGHSyBtfZdUpXRsrLcTWQPIRjIduJYadvGTfWTjkzcNDDgVFHEPVDZgqudugHGNIENJpYsCUXXefSXeSOXqUNYKnJzYkXXWgWkGyDcxFoRtwIVXDYAvfMjyLXyjHqBhVVgFwePmelzStnsvZoygDrZtHjNrTkPNJhpxYBzLAgumNXRkNrdjedhoFRxEmzYESDZdWLjcPNKsZOylusEyxkClYGNShVnPXebRLSoMOnHZBMtedawUUeAcvniVUbHVIvRJzzSBMGqDfzHviXKvRmGCNzwiGiUjWCfPEhFODfYIwEwCAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABndLQCHO";

// Upstream rejected vector: pk limb equal to KoalaBear p (0x7f000001).
const REJECTED_PK_FIELD: &str = "SEAL_ANHUzVIyZqOBCipoVJeNLbPaNDTGnuCjbLDtVoXFXEebLFUOYDGxellJGVbtUewSCxeCCHDPhPtqoBwoIPYcdkRcmuSTgnqrpomURUoIAwVBqtONXayzkMvLKgVPDqiGITFNyhCIQNfCPyHIIZvgBaOWbmDyFwZgAtEASfxNgnRnmLfnvuUGJmtBsnbvGZEkTJHNxSXdDFTSkBtjObVMKqSXzAVhJljiaXsXOrMmHypmvfGzWwFvgLMyHyMMfwGGnYNhMfhgpiibLOZflhpQyTtFXmGAPJwgRyZJHOcqOlTuKfSBeqntEOHhQKvKFyRmPIlVWhRqRYKArNYyuPLSHvMXDsRQivYXqAdTRwALTfUpjMvQcDMAgSSrYvmrUvvgIGEmRwDscTMhfQZDPBynpmmJkcBhgCHbhRWpRmrWgroWrzOutrgWnKWnVmbovujGrfDCokrWnFLCMfRfxzvffeAXNXXqzDefVlIoMFwTUWIGAeuHRUieGtCXBgWgaHIwwGNCayaxHKWXIntiWYQDIUGnefrnSOyBPCpBnnAFGDrUmMjLXOGQpdvrrwKkbcxboaiuSPZqCXWdSkImvVwfvwJVCxMgBkPDNHCWufstPFhiHePMQNRNVAMelbLlpIiPKsigLbcxkJEddFjMExukZeHROvXCFBZgdRyRLRUZNvtsfIMWWxBoCgHaTXJvWYlhwunCZFRhTMzFKviUFzuuWAWVcOCmusaqvAsiURknDsMOhaTkbvgpwMUmVjZZPaRkDUOeytFYoeiQSuiuZhkhSmEzJEEpWUsvYdixVUtuZlLxyhpWhsYOAgJyFZUuZIPLTEtvXHqkAtcoQnscuhVbjCCbbwIFOmBWntgoCLTzQTsrwhGNTYXJRxEDzINYGxEtVvNoAebSYDUQurHelZUoVDtHNsdSATwLsMBJzcplLXewWEGQSPEJwLBIOlKnRBXwNSDSAnZFjMFdaOmlCtlfKuJwciqYNLZAPNjQbNksXMsRaIUiPiKyRoFvyquxITEppqdmciPtipFmAOYTFlEMJfVOjjHWcFsiBZbXNOzZIKhMZbFjzTFNYaTGElRjpoNnKtFxrCeYruelZNohPqKyxNTzplLDwVoTSYXbIcjAFVKynnFyVRbxUoNdWzMtHGJvjCoKhrkkVnGvKGrGRaKibCKbNNEsDyRSveppOuWbYSbQcyGkOzyBlUQcVcDYzJbKbMbaEQzfRbNDAKNMmYOeHUYQLtxuyYIuZWVRNFMVqWFNGnIQMynFWPBuKsWVfLDqZiNOxzjnPDFDhJvMDgDtKiShAceusIKOiBmQWkVrOFZYZRJTsVZrWfrTNvIlGEktylgjHUIrZCbrlTxSNmCgBSWcTEMlKbCOnkYODrZFXuHTPFDEJcEKQTGHSyBtfZdUpXRsrLcTWQPIRjIduJYadvGTfWTjkzcNDDgVFHEPVDZgqudugHGNIENJpYsCUXXefSXeSOXqUNYKnJzYkXXWgWkGyDcxFoRtwIVXDYAvfMjyLXyjHqBhVVgFwePmelzStnsvZoygDrZtHjNrTkPNJhpxYBzLAgumNXRkNrdjedhoFRxEmzYESDZdWLjcPNKsZOylusEyxkClYGNShVnPXebRLSoMOnHZBMtedawUUeAcvniVUbHVIvRJzzSBMGqDfzHviXKvRmGCNzwiGiUjWCfPEhFODfYIwEwCMxLvVFMNOENcFlfXKncePWhkICskhbJBiUsRbnJUMbkXlJfdnOELs";

// Upstream rejected vector: packed ML-KEM polynomial >= 3329^256.
const REJECTED_MLKEM_POLY: &str = "SEAL_AMMrbCLypqOBCipoVJeNLbPaNDTGnuCjbLDtVoXFXEebLFUmWnZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvuCXQiWsvZvtAOSGNccImvVwfvwJVCxMgBkPDNHCWufstPFhiHePMQNRNVAMelbLlpIiPKsigLbcxkJEddFjMExukZeHROvXCFBZgdRyRLRUZNvtsfIMWWxBoCgHaTXJvWYlhwunCZFRhTMzFKviUFzuuWAWVcOCmusaqvAsiURknDsMOhaTkbvgpwMUmVjZZPaRkDUOeytFYoeiQSuiuZhkhSmEzJEEpWUsvYdixVUtuZlLxyhpWhsYOAgJyFZUuZIPLTEtvXHqkAtcoQnscuhVbjCCbbwIFOmBWntgoCLTzQTsrwhGNTYXJRxEDzINYGxEtVvNoAebSYDUQurHelZUoVDtHNsdSATwLsMBJzcplLXewWEGQSPEJwLBIOlKnRBXwNSDSAnZFjMFdaOmlCtlfKuJwciqYNLZAPNjQbNksXMsRaIUiPiKyRoFvyquxITEppqdmciPtipFmAOYTFlEMJfVOjjHWcFsiBZbXNOzZIKhMZbFjzTFNYaTGElRjpoNnKtFxrCeYruelZNohPqKyxNTzplLDwVoTSYXbIcjAFVKynnFyVRbxUoNdWzMtHGJvjCoKhrkkVnGvKGrGRaKibCKbNNEsDyRSveppOuWbYSbQcyGkOzyBlUQcVcDYzJbKbMbaEQzfRbNDAKNMmYOeHUYQLtxuyYIuZWVRNFMVqWFNGnIQMynFWPBuKsWVfLDqZiNOxzjnPDFDhJvMDgDtKiShAceusIKOiBmQWkVrOFZYZRJTsVZrWfrTNvIlGEktylgjHUIrZCbrlTxSNmCgBSWcTEMlKbCOnkYODrZFXuHTPFDEJcEKQTGHSyBtfZdUpXRsrLcTWQPIRjIduJYadvGTfWTjkzcNDDgVFHEPVDZgqudugHGNIENJpYsCUXXefSXeSOXqUNYKnJzYkXXWgWkGyDcxFoRtwIVXDYAvfMjyLXyjHqBhVVgFwePmelzStnsvZoygDrZtHjNrTkPNJhpxYBzLAgumNXRkNrdjedhoFRxEmzYESDZdWLjcPNKsZOylusEyxkClYGNShVnPXebRLSoMOnHZBMtedawUUeAcvniVUbHVIvRJzzSBMGqDfzHviXKvRmGCNzwiGiUjWCfPEhFODfYIwEwCMxLvVFMNOENcFlfXKncePWhkICskhbJBiUsRbnJUMbkXlJBZtsCwz";

fn valid_sepolia_config_json() -> String {
    let pins: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../reference/seal-sepolia-pins.v1.json"
    ))
    .unwrap();
    json!({
        "version": 1,
        "deploymentId": pins["deploymentId"],
        "chainId": SEPOLIA_CHAIN_ID,
        "rpcUrl": SEPOLIA_DEFAULT_RPC_URL,
        "relayerUrl": pins["relayerUrl"],
        "rpcPolicy": {
            "checkpoint": {
                "number": SEPOLIA_DEPLOYMENT_BLOCK,
                "hash": pins["checkpointHash"]
            }
        },
        "pool": SEPOLIA_POOL,
        "sealPool": {
            "chainId": SEPOLIA_CHAIN_ID,
            "fromBlock": SEPOLIA_DEPLOYMENT_BLOCK,
            "pool": SEPOLIA_POOL,
            "codeHashes": pins["codeHashes"]
        }
    })
    .to_string()
}

fn valid_relayer_pins_json() -> String {
    let cfg: serde_json::Value = serde_json::from_str(&valid_sepolia_config_json()).unwrap();
    json!({
        "version": 1,
        "chainId": SEPOLIA_CHAIN_ID,
        "pool": SEPOLIA_POOL,
        "codeHashes": cfg["sealPool"]["codeHashes"]
    })
    .to_string()
}

#[test]
fn sepolia_config_and_relayer_pins_validate_and_mainnet_is_hard_blocked() {
    const {
        assert!(!SEAL_MAINNET_AUDITED);
    }
    let summary = validate_deployment_config(
        &valid_sepolia_config_json(),
        Some(&valid_relayer_pins_json()),
    )
    .unwrap();
    assert_eq!(summary.chain_id, SEPOLIA_CHAIN_ID);
    assert_eq!(summary.from_block, SEPOLIA_DEPLOYMENT_BLOCK);
    assert!(summary.relayer_pins_verified);
    assert_eq!(summary.rpc_host, "ethereum-sepolia-rpc.publicnode.com");
    assert_eq!(summary.relayer_host.as_deref(), Some("intent.sealpool.app"));

    // Mainnet hard-block
    let mainnet_cfg = valid_sepolia_config_json().replace("11155111", "1");
    let err = validate_deployment_config(&mainnet_cfg, None).unwrap_err();
    assert_eq!(err.code, "seal_mainnet_blocked");

    // Arbitrary other chain blocked
    let arb_cfg = valid_sepolia_config_json().replace("11155111", "8453");
    assert_eq!(
        validate_deployment_config(&arb_cfg, None).unwrap_err().code,
        "seal_unsupported_chain"
    );

    // Tampered codeHash blocked
    let bad_hash = valid_sepolia_config_json().replace(
        "0xf9dab45b896d443eef5b3bf69cdbbf9780d62ee5d774f164aea0346dffd5347b",
        "0x0000000000000000000000000000000000000000000000000000000000000001",
    );
    assert_eq!(
        validate_deployment_config(&bad_hash, None)
            .unwrap_err()
            .code,
        "seal_pin_mismatch"
    );

    // Tampered relayer pins blocked
    let bad_pins = valid_relayer_pins_json().replace(
        "0x15e2c66264d724381eeac41ce73d71056df8dd70b5a1a8e6aa08062dfcf1a28a",
        "0xdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
    );
    assert_eq!(
        validate_deployment_config(&valid_sepolia_config_json(), Some(&bad_pins))
            .unwrap_err()
            .code,
        "seal_pin_mismatch"
    );
}

#[test]
fn upstream_spec_413_seal_address_vectors_validate_and_reject_exact_failure_classes() {
    let ok = validate_seal_address(VALID_SEAL_ADDRESS).unwrap();
    assert_eq!(ok.suite, 0x02);
    assert_eq!(ok.length, SEAL_ADDRESS_LEN);
    assert_eq!(
        ok.pk_hex,
        "0x53757ca4405e8a7773deb44f7571d2ae13f1023a1a7fcfa23b8271e40625df1f"
    );
    assert!(ok.fingerprint.starts_with("SEAL "));

    // Prefix checks
    assert_eq!(
        validate_seal_address(&VALID_SEAL_ADDRESS[5..])
            .unwrap_err()
            .code,
        "seal_address_prefix"
    );
    assert_eq!(
        validate_seal_address(&VALID_SEAL_ADDRESS.replacen("SEAL_", "seal_", 1))
            .unwrap_err()
            .code,
        "seal_address_prefix"
    );
    // Length checks
    assert_eq!(
        validate_seal_address(&VALID_SEAL_ADDRESS[..SEAL_ADDRESS_LEN - 1])
            .unwrap_err()
            .code,
        "seal_address_length"
    );
    assert_eq!(
        validate_seal_address(&format!("{VALID_SEAL_ADDRESS} "))
            .unwrap_err()
            .code,
        "seal_address_length"
    );
    // Alphabet / bidi checks
    let mut bad_alpha = VALID_SEAL_ADDRESS.to_string();
    bad_alpha.replace_range(10..11, "7");
    assert_eq!(
        validate_seal_address(&bad_alpha).unwrap_err().code,
        "seal_address_alphabet"
    );
    assert_eq!(
        validate_seal_address(&format!("SEAL_\u{202E}{}", &VALID_SEAL_ADDRESS[5..]))
            .unwrap_err()
            .code,
        "seal_address_alphabet"
    );
    // Check letter (Luhn mod 52) typo detection
    let mut bad_luhn = VALID_SEAL_ADDRESS.to_string();
    bad_luhn.replace_range(SEAL_ADDRESS_LEN - 1..SEAL_ADDRESS_LEN, "z");
    assert_eq!(
        validate_seal_address(&bad_luhn).unwrap_err().code,
        "seal_address_check"
    );
    // Canonical KoalaBear pk field element check
    assert_eq!(
        validate_seal_address(REJECTED_PK_FIELD).unwrap_err().code,
        "seal_address_field"
    );
    // Packed ML-KEM polynomial out-of-range check
    assert_eq!(
        validate_seal_address(REJECTED_MLKEM_POLY).unwrap_err().code,
        "seal_address_key"
    );
    // Low-order X25519 key check
    assert_eq!(
        validate_seal_address(REJECTED_LOW_ORDER_X25519)
            .unwrap_err()
            .code,
        "seal_address_key"
    );
}

#[test]
fn network_ssrf_tor_offline_and_redirect_guards_fail_closed() {
    // LocalOnly & Offline hard-block
    assert_eq!(
        enforce_network_policy(
            SecurityProfile::LocalOnly,
            false,
            Some("socks5h://127.0.0.1:9050"),
            SEPOLIA_DEFAULT_RPC_URL
        )
        .unwrap_err()
        .code,
        "seal_offline_blocked"
    );
    assert_eq!(
        enforce_network_policy(
            SecurityProfile::PrivateCloud,
            true,
            Some("socks5h://127.0.0.1:9050"),
            SEPOLIA_DEFAULT_RPC_URL
        )
        .unwrap_err()
        .code,
        "seal_offline_blocked"
    );
    // Missing or non-loopback Tor blocked
    assert_eq!(
        enforce_network_policy(
            SecurityProfile::AnonCloud,
            false,
            None,
            SEPOLIA_DEFAULT_RPC_URL
        )
        .unwrap_err()
        .code,
        "seal_needs_tor"
    );
    assert_eq!(
        enforce_network_policy(
            SecurityProfile::AnonCloud,
            false,
            Some("socks5h://evil.example:9050"),
            SEPOLIA_DEFAULT_RPC_URL
        )
        .unwrap_err()
        .code,
        "seal_needs_tor"
    );
    // SSRF, credentials, clearnet HTTP, IP literals, unpinned hosts all blocked
    for bad in [
        "http://ethereum-sepolia-rpc.publicnode.com",
        "https://user:pass@ethereum-sepolia-rpc.publicnode.com",
        "https://127.0.0.1:8545",
        "https://169.254.169.254/latest/meta-data",
        "https://[::ffff:127.0.0.1]/rpc",
        "https://100.64.0.1/rpc",
        "https://evil-sepolia-rpc.example.com",
    ] {
        let code = validate_endpoint_url(bad, false).unwrap_err().code;
        assert!(
            matches!(code, "seal_invalid_url" | "seal_ssrf_blocked"),
            "{bad} -> {code}"
        );
    }
    // Redirect refusal
    for status in [301, 302, 303, 307, 308] {
        assert_eq!(
            reject_http_redirect_status(status).unwrap_err().code,
            "seal_redirect_blocked"
        );
    }
    assert!(reject_http_redirect_status(200).is_ok());
}

#[test]
fn json_envelope_parser_handles_malformed_oversized_and_redacts_secrets() {
    // Oversized rejected
    let huge = " ".repeat(MAX_CLI_OUTPUT_BYTES + 1);
    assert_eq!(
        parse_cli_envelope(&huge).unwrap_err().code,
        "seal_output_too_large"
    );

    // Malformed / wrong schema / ambiguous rejected
    assert_eq!(
        parse_cli_envelope("").unwrap_err().code,
        "seal_invalid_envelope"
    );
    assert_eq!(
        parse_cli_envelope("{not json").unwrap_err().code,
        "seal_invalid_envelope"
    );
    assert_eq!(
        parse_cli_envelope(r#"{"schemaVersion":2,"ok":true,"data":{}}"#)
            .unwrap_err()
            .code,
        "seal_unsupported_schema"
    );
    assert_eq!(
        parse_cli_envelope(
            r#"{"schemaVersion":1,"ok":true,"data":{},"error":{"code":"x","message":"y"}}"#
        )
        .unwrap_err()
        .code,
        "seal_invalid_envelope"
    );

    // Strips `words` field if ever emitted by `account new`
    let stripped = parse_cli_envelope(r#"{"schemaVersion":1,"ok":true,"data":{"address":"0x1234","words":"abandon abandon abandon"}}"#).unwrap();
    assert!(stripped.get("words").is_none());
    assert_eq!(stripped["address"], "0x1234");

    // Secret redaction on CLI errors: private key hex, env vars, 24-word mnemonic, bidi
    let leaked_key = r#"{"schemaVersion":1,"ok":false,"error":{"code":"command_failed","message":"bad key 0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa in SEAL_SENDER_PRIVATE_KEY=secret"}}"#;
    let err = parse_cli_envelope(leaked_key).unwrap_err();
    assert_eq!(err.code, "seal_cli_error");
    assert!(!err.message.contains("aaaaaaaaaaaaaaaa"));
    assert!(!err.message.contains("SEAL_SENDER_PRIVATE_KEY"));

    let leaked_mnemonic = redact_seal_secrets(
        "failed importing abandon ability able about above absent absorb abstract absurd abuse access accident account accuse achieve acid acoustic acquire across act action actor actress actual",
    );
    assert!(!leaked_mnemonic.contains("abandon"));
    assert!(leaked_mnemonic.to_ascii_lowercase().contains("redacted"));

    // Balance envelope splits idle vs Aave V3 earn and tracks reserved notes & payments
    let bal_json = json!({
        "schemaVersion": 1,
        "ok": true,
        "data": {
            "block": "12315600",
            "blockHash": "0xabcd",
            "balances": [
                { "position": { "id": "0x00", "token": "0x00", "symbol": "ETH", "decimals": 18, "mode": "idle" }, "shares": "100000000000000000", "assets": "100000000000000000" },
                { "position": { "id": "0x01", "token": "0x94a9", "symbol": "USDC", "decimals": 6, "mode": "aave" }, "shares": "50000000", "assets": "50250000" }
            ],
            "notes": [
                { "position": "0x00", "commitment": "1", "shares": "100", "reserved": false },
                { "position": "0x01", "commitment": "2", "shares": "50", "reserved": true }
            ],
            "payments": [
                { "direction": "outgoing", "status": "pending", "commitment": "99", "position": "0x01", "shares": "1000000", "source": "sent" }
            ]
        }
    })
    .to_string();
    let snap = parse_balance_envelope(&bal_json).unwrap();
    assert_eq!(snap.idle_balances.len(), 1);
    assert_eq!(snap.aave_earn_balances.len(), 1);
    assert_eq!(snap.aave_earn_balances[0].mode, "aave");
    assert_eq!(snap.note_count, 2);
    assert_eq!(snap.reserved_note_count, 1);
    assert_eq!(snap.payments.len(), 1);
}

#[test]
fn cli_builder_touch_id_seatbelt_memory_governor_and_backup_o_nofollow() {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let work = dir.path().join("work");
    fs::create_dir_all(&work).unwrap();
    fs::set_permissions(&work, fs::Permissions::from_mode(0o700)).unwrap();
    let cfg = work.join("testnet-config.json");
    let db = work.join("seal-wallet.json");
    let kf = work.join("signer.key");
    let out = work.join("payment.json");
    let backup = work.join("account-backup.json");

    // --execute rejected without Touch ID
    let no_tid = build_cli_invocation(
        &SealAction::PaymentSend {
            position: "0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8:aave".into(),
            shares: "1000000".into(),
            recipient_seal: VALID_SEAL_ADDRESS.into(),
            output_path: out.to_str().unwrap().into(),
            direct_final: true,
            execute: true,
        },
        SecurityProfile::AnonCloud,
        false,
        Some("socks5h://127.0.0.1:9050"),
        SEPOLIA_DEFAULT_RPC_URL,
        cfg.to_str().unwrap(),
        db.to_str().unwrap(),
        kf.to_str().unwrap(),
        work.to_str().unwrap(),
        false,
        16 * (1 << 30),
    )
    .unwrap_err();
    assert_eq!(no_tid.code, "seal_touch_id_required");

    // Confirmed direct payment produces exact arg-array with --direct and --execute
    let inv = build_cli_invocation(
        &SealAction::PaymentSend {
            position: "0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8:aave".into(),
            shares: "1000000".into(),
            recipient_seal: VALID_SEAL_ADDRESS.into(),
            output_path: out.to_str().unwrap().into(),
            direct_final: true,
            execute: true,
        },
        SecurityProfile::AnonCloud,
        false,
        Some("socks5h://127.0.0.1:9050"),
        SEPOLIA_DEFAULT_RPC_URL,
        cfg.to_str().unwrap(),
        db.to_str().unwrap(),
        kf.to_str().unwrap(),
        work.to_str().unwrap(),
        true,
        16 * (1 << 30),
    )
    .unwrap();
    assert_eq!(inv.argv[0], "--json");
    assert!(inv.argv.contains(&"--direct".to_string()));
    assert!(inv.argv.contains(&"--execute".to_string()));
    assert!(inv.disclosures.iter().any(|d| d.contains(BACKUP_WARNING)));
    assert!(inv.seatbelt_profile.contains("(deny network*)"));
    assert!(inv.seatbelt_profile.contains("(deny file-write*)"));

    // Real macOS Seatbelt profile execution check
    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("/usr/bin/sandbox-exec")
            .args(["-p", &inv.seatbelt_profile, "/usr/bin/true"])
            .status()
            .unwrap();
        assert!(
            status.success(),
            "Seatbelt profile failed: {}",
            inv.seatbelt_profile
        );
    }

    // Wrong RFQ adapter rejected
    let bad_rfq = build_cli_invocation(
        &SealAction::RfqLegPreview {
            sell_position: "0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8:aave".into(),
            buy_position: "0xFF34B3d4Aee8ddCd6F9AFFFB6Fe49bD371b8a357:aave".into(),
            shares: "5000000".into(),
            to_precommitment: "0x1111111111111111111111111111111111111111111111111111111111111111"
                .into(),
            trade_hash: "0x2222222222222222222222222222222222222222222222222222222222222222".into(),
            adapter: "0x0000000000000000000000000000000000000001".into(),
            deadline: 1_900_000_000,
            execute: false,
        },
        SecurityProfile::AnonCloud,
        false,
        Some("socks5h://127.0.0.1:9050"),
        SEPOLIA_DEFAULT_RPC_URL,
        cfg.to_str().unwrap(),
        db.to_str().unwrap(),
        kf.to_str().unwrap(),
        work.to_str().unwrap(),
        false,
        16 * (1 << 30),
    )
    .unwrap_err();
    assert_eq!(bad_rfq.code, "seal_pin_mismatch");

    // Pinned Sepolia RFQ dry-run succeeds with honest maker disclosure
    let ok_rfq = build_cli_invocation(
        &SealAction::RfqLegPreview {
            sell_position: "0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8:aave".into(),
            buy_position: "0xFF34B3d4Aee8ddCd6F9AFFFB6Fe49bD371b8a357:aave".into(),
            shares: "5000000".into(),
            to_precommitment: "0x1111111111111111111111111111111111111111111111111111111111111111"
                .into(),
            trade_hash: "0x2222222222222222222222222222222222222222222222222222222222222222".into(),
            adapter: SEPOLIA_RFQ_ADAPTER.into(),
            deadline: 1_900_000_000,
            execute: false,
        },
        SecurityProfile::AnonCloud,
        false,
        Some("socks5h://127.0.0.1:9050"),
        SEPOLIA_DEFAULT_RPC_URL,
        cfg.to_str().unwrap(),
        db.to_str().unwrap(),
        kf.to_str().unwrap(),
        work.to_str().unwrap(),
        false,
        16 * (1 << 30),
    )
    .unwrap();
    assert!(
        ok_rfq
            .disclosures
            .iter()
            .any(|d| d.contains("RFQ Maker Visibility"))
    );

    // Symlink backup target MUST be rejected fail-closed
    let real_target = work.join("real.txt");
    fs::write(&real_target, b"untouched").unwrap();
    let sym_dest = work.join("symlink-backup.json");
    symlink(&real_target, &sym_dest).unwrap();
    // Valid upstream AES-256-GCM seal-account envelope: 12-byte base64 nonce + >=17-byte base64 ciphertext
    let payload = br#"{"format":"seal-account","stack":"hash-based","nonce":"AQIDBAUGBwgJCgsM","ciphertext":"AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8="}"#;
    let sym_err = write_encrypted_backup_atomic(sym_dest.to_str().unwrap(), payload).unwrap_err();
    assert_eq!(sym_err.code, "seal_symlink_rejected");
    assert_eq!(fs::read(&real_target).unwrap(), b"untouched");

    // Placeholder / non-AES-GCM / extra-field backup payloads MUST be rejected fail-closed
    for bad_backup in [
        br#"{"format":"plaintext"}"#.as_slice(),
        br#"{"format":"seal-account","stack":"hash-based","nonce":"pending-cli-export","ciphertext":"require-staged-seal-cli"}"#,
        br#"{"format":"seal-account","stack":"hash-based","nonce":"AAAA","ciphertext":"AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8="}"#,
        br#"{"format":"seal-account","stack":"hash-based","nonce":"AQIDBAUGBwgJCgsM","ciphertext":"short"}"#,
        br#"{"format":"seal-account","stack":"hash-based","nonce":"AQIDBAUGBwgJCgsM","ciphertext":"AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=","extra":1}"#,
    ] {
        assert_eq!(
            write_encrypted_backup_atomic(backup.to_str().unwrap(), bad_backup)
                .unwrap_err()
                .code,
            "seal_invalid_backup"
        );
    }

    // Valid encrypted backup written atomically with 0600 permissions
    let receipt = write_encrypted_backup_atomic(backup.to_str().unwrap(), payload).unwrap();
    assert_eq!(receipt.mode_octal, "0600");
    assert_eq!(receipt.format, "seal-account");
    let perms = fs::symlink_metadata(&backup).unwrap().permissions().mode() & 0o777;
    assert_eq!(perms, 0o600);

    // Seatbelt rejects plain socks5:// (DNS leak risk) and allows socks5h:// only
    assert_eq!(
        build_seatbelt_profile(work.to_str().unwrap(), "socks5://127.0.0.1:9050")
            .unwrap_err()
            .code,
        "seal_needs_tor"
    );
    assert!(build_seatbelt_profile(work.to_str().unwrap(), "socks5h://127.0.0.1:9050").is_ok());

    // Post-canonicalization Seatbelt metacharacter guard: symlink target containing `"` or `)` rejected
    let evil_target = work.join(r#"bad"quote)dir"#);
    fs::create_dir_all(&evil_target).unwrap();
    let benign_link = work.join("tor-link.sock");
    symlink(&evil_target, &benign_link).unwrap();
    assert_eq!(
        build_seatbelt_profile(
            work.to_str().unwrap(),
            &format!("unix:{}", benign_link.display())
        )
        .unwrap_err()
        .code,
        "seal_unsafe_path"
    );

    // Local AccountExport succeeds under LocalOnly with a zero-network (deny network*) Seatbelt profile
    let export_inv = build_cli_invocation(
        &SealAction::AccountExport {
            output_path: backup.to_str().unwrap().into(),
        },
        SecurityProfile::LocalOnly,
        true,
        None,
        SEPOLIA_DEFAULT_RPC_URL,
        cfg.to_str().unwrap(),
        db.to_str().unwrap(),
        kf.to_str().unwrap(),
        work.to_str().unwrap(),
        true,
        16 * (1 << 30),
    )
    .unwrap();
    assert!(export_inv.tor_proxy_env.is_empty());
    assert!(export_inv.seatbelt_profile.contains("(deny network*)"));
    assert!(
        !export_inv
            .seatbelt_profile
            .contains("allow network-outbound")
    );

    // MemoryGovernor headroom check recommends unloading active heavy LLM
    let gov = MemoryGovernor::default();
    gov.set_memory_budget(2 * (1 << 30), 0, 0, 0);
    let _ = gov.acquire_heavy(
        HeavyModelKind::LocalChat,
        "qwen",
        1_600_000_000,
        Instant::now(),
    );
    let mem = check_prover_memory(&gov, 8 * (1 << 30), None);
    assert!(mem.recommend_unload_local_models);
    assert!(!mem.sufficient);
    assert_eq!(mem.required_headroom_bytes, PROVER_MIN_HEADROOM_BYTES);

    // Registry snapshot check
    let snap = registry_snapshot(16 * (1 << 30));
    assert_eq!(snap.pins.chain_id, SEPOLIA_CHAIN_ID);
    assert!(snap.prover_memory.sufficient);
}
