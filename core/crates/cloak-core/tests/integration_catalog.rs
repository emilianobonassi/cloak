use cloak_core::{IntegrationSphere, ProviderRegistry};
use std::collections::BTreeSet;

#[test]
fn integration_catalog_covers_all_four_spheres_with_unique_ids() {
    let reg = ProviderRegistry::bundled();
    let all = reg.integration_catalog(None);
    assert!(all.len() >= 20, "expected >= 20 descriptors across all spheres, got {}", all.len());

    let mut seen = BTreeSet::new();
    for entry in &all {
        assert!(!entry.id.trim().is_empty());
        assert!(!entry.display_name.trim().is_empty());
        assert!(!entry.category.trim().is_empty());
        assert!(seen.insert(entry.id.clone()), "duplicate integration id: {}", entry.id);
    }

    for sphere in [
        IntegrationSphere::Local,
        IntegrationSphere::Cloud,
        IntegrationSphere::Private,
        IntegrationSphere::Work,
    ] {
        let filtered = reg.integration_catalog(Some(sphere));
        assert!(!filtered.is_empty(), "sphere {sphere:?} must expose at least one descriptor");
        assert!(filtered.iter().all(|d| d.sphere == sphere));
    }

    let private_catalog = reg.integration_catalog(Some(IntegrationSphere::Private));
    let private_ids: BTreeSet<&str> = private_catalog.iter().map(|d| d.id.as_str()).collect();
    for required in ["privacy_pools_v2", "railgun", "zcash_orchard", "stealth_erc5564", "ens_tor"] {
        assert!(private_ids.contains(required), "missing Private descriptor: {required}");
    }

    let local_catalog = reg.integration_catalog(Some(IntegrationSphere::Local));
    let local_ids: BTreeSet<&str> = local_catalog.iter().map(|d| d.id.as_str()).collect();
    for required in ["local_models", "local_swarm", "local_library", "local_voice"] {
        assert!(local_ids.contains(required), "missing Local descriptor: {required}");
    }

    let cloud_catalog = reg.integration_catalog(Some(IntegrationSphere::Cloud));
    let cloud_ids: BTreeSet<&str> = cloud_catalog.iter().map(|d| d.id.as_str()).collect();
    assert!(
        cloud_ids.contains("antseed_buyer"),
        "missing Cloud descriptor: antseed_buyer"
    );
    let antseed_cloud = cloud_catalog
        .iter()
        .find(|d| d.id == "antseed_buyer")
        .expect("antseed_buyer descriptor must exist");
    assert!(antseed_cloud.keywords.iter().any(|k| k == "antseed"));
    assert!(antseed_cloud.keywords.iter().any(|k| k == "antseed_buyer"));

    let work_catalog = reg.integration_catalog(Some(IntegrationSphere::Work));
    let work_ids: BTreeSet<&str> = work_catalog.iter().map(|d| d.id.as_str()).collect();
    for required in ["darkbloom", "antseed", "taskmarket", "poidh", "imd", "arkhai", "yukon"] {
        assert!(work_ids.contains(required), "missing Work descriptor: {required}");
    }
}
