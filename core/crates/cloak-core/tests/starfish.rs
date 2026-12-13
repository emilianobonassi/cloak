#![cfg(feature = "dev-private-funds")]

use cloak_core::provider_registry::{IntegrationSphere, ProviderRegistry};
use cloak_core::starfish::{
    registry_snapshot, review_checklist, verify_archive, STARFISH_EXAMPLE_LANDER,
};
use sha2::{Digest, Sha256};

fn digest_v2_list(hex_str: &str, tag: u8, item_size: usize) -> String {
    let raw = hex::decode(hex_str.strip_prefix("0x").unwrap()).unwrap();
    let mut h = Sha256::new();
    h.update(b"tacit-v2-list");
    h.update([tag]);
    h.update(((raw.len() / item_size) as u64).to_be_bytes());
    h.update(&raw);
    hex::encode(h.finalize())
}

#[test]
fn verify_archive_accepts_consistent_example_and_rejects_duplicates_and_bidi() {
    assert!(verify_archive("{}").is_err());
    assert!(verify_archive("\u{202E}{\"chainId\":1}").is_err());

    let genesis = "0x".to_string() + &"11".repeat(32);
    let state1 = "0x".to_string() + &"22".repeat(32);
    let rel = "0x".to_string() + &"33".repeat(32);
    let dest = "aa".repeat(20);
    let item = "bb".repeat(32);
    let migrations = format!("0x{dest}{item}");
    let totals = format!("0x{}{}{:064x}{:064x}", "0".repeat(24), dest, 1u64, 500u128);
    let make_json = |migs: &str| {
        let mut words = vec!["0".repeat(64); 18];
        words[0] = "11".repeat(32);
        words[1] = "22".repeat(32);
        words[9] = "33".repeat(32);
        words[15] = digest_v2_list(migs, 6, 52);
        words[16] = digest_v2_list(&totals, 7, 96);
        serde_json::json!({
            "chainId": 31337,
            "lander": STARFISH_EXAMPLE_LANDER,
            "genesis": genesis,
            "count": 1,
            "relation": rel,
            "blocks": [{
                "publicValues": format!("0x{}", words.concat()),
                "state": state1,
                "migrations": migs,
                "migrationTotals": totals
            }]
        })
        .to_string()
    };

    let report = verify_archive(&format!("  {}\n", make_json(&migrations))).expect("valid archive");
    assert!(report.example);
    assert_eq!(report.moves.len(), 1);
    assert_eq!(
        report.moves[0].totals.get("ETH").map(String::as_str),
        Some("500")
    );

    let dup_migrations = format!("0x{dest}{item}{dest}{item}");
    assert!(verify_archive(&make_json(&dup_migrations)).is_err());
}

#[test]
fn registry_and_review_checklist_invariants() {
    let snap = registry_snapshot();
    assert_eq!(snap.contracts.len(), 14);
    assert!(snap.quantum_status_notice.contains("ML-KEM-768"));
    assert!(review_checklist("STARFISH").is_ok());
    assert!(review_checklist("Invalid").is_err());

    let private_catalog =
        ProviderRegistry::bundled().integration_catalog(Some(IntegrationSphere::Private));
    assert!(private_catalog.iter().any(|item| item.id == "tacit"));
}
