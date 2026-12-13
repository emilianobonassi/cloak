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

    let work_catalog = reg.integration_catalog(Some(IntegrationSphere::Work));
    let work_ids: BTreeSet<&str> = work_catalog.iter().map(|d| d.id.as_str()).collect();
    for required in ["darkbloom", "antseed", "taskmarket", "poidh", "imd", "arkhai"] {
        assert!(work_ids.contains(required), "missing Work descriptor: {required}");
    }
}
