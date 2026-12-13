//! Wave B1 & Pirate Face integration tests:
//! - Tor `.onion` control-plane URL validation & transport-scoped witness key pinning
//! - Bounded streaming gzip catalog snapshot decompression, gzip-bomb rejection,
//!   per-entry Ed25519 verification, offline zero-egress search, and reverse SHA-256 `find`
//! - Selective quant `--include` glob filtering, companion/LICENSE retention, and
//!   subset `TransportBindingV1` validation
//! - Pirate Face piece length spec, quant labels, API URL validation, and
//!   `.torrent` / SHA-256 parity + tamper rejection.

use std::fs;
use std::io::Write as _;

use chrono::Utc;
use cloak_model_share::bencode::parse_v1_torrent_bytes;
use cloak_model_share::contracts::{
    RedistributionScope, TrustBadge, validate_binding_against_torrent,
};
use cloak_model_share::openface::{
    DEFAULT_OPENFACE_MIRROR, OPENFACE_SCHEMA_VERSION, OPENFACE_TOR_ONION_HOST,
    OPENFACE_TOR_ONION_MIRROR, OpenFaceBrowseQuery, OpenFaceCatalogEntry, OpenFaceError,
    approved_openface_witness_keys, approved_openface_witness_keys_for_transport,
    build_verified_package_with_includes, is_valid_tor_v3_onion_host, match_glob_ci,
    mirror_url_is_tor_onion, pack_openface_hybrid_bytes, select_files_for_include_patterns,
    validate_openface_mirror_url, validate_openface_mirror_url_with_tor,
};
use cloak_model_share::pirateface::{
    DEFAULT_PIRATEFACE_API, PirateFaceFileRef, PirateFaceRepoLookup,
    build_pirateface_verified_package_from_parts, canonical_pirateface_piece_length,
    summarize_quant_label, validate_pirateface_api_url,
};
use cloak_model_share::snapshot::{
    SnapshotMeta, decompress_snapshot_bounded, find_in_local_snapshot_by_sha256,
    parse_and_verify_snapshot, search_local_snapshot,
};
use flate2::Compression;
use flate2::write::GzEncoder;

#[test]
fn tor_onion_mirror_validation_and_witness_pinning_fail_closed() {
    assert!(is_valid_tor_v3_onion_host(OPENFACE_TOR_ONION_HOST));
    assert!(!is_valid_tor_v3_onion_host("short.onion"));
    assert!(!is_valid_tor_v3_onion_host("openface.co"));
    // Base32 excludes digits 0, 1, 8, 9.
    assert!(!is_valid_tor_v3_onion_host(&format!("{}.onion", "0".repeat(56))));

    assert!(mirror_url_is_tor_onion(Some(OPENFACE_TOR_ONION_MIRROR)));
    assert!(!mirror_url_is_tor_onion(Some(DEFAULT_OPENFACE_MIRROR)));

    // Clearnet path MUST reject `.onion` URLs and MUST NOT pin official witness keys for them.
    assert!(validate_openface_mirror_url(Some(OPENFACE_TOR_ONION_MIRROR)).is_err());
    assert!(validate_openface_mirror_url_with_tor(Some(OPENFACE_TOR_ONION_MIRROR), false).is_err());
    assert!(approved_openface_witness_keys(OPENFACE_TOR_ONION_MIRROR).is_empty());
    assert!(approved_openface_witness_keys_for_transport(OPENFACE_TOR_ONION_MIRROR, false).is_empty());

    // Tor-routed path accepts the official v3 `.onion` and pins the official witness keys.
    let validated = validate_openface_mirror_url_with_tor(Some(OPENFACE_TOR_ONION_MIRROR), true).unwrap();
    assert_eq!(validated, OPENFACE_TOR_ONION_MIRROR);
    let onion_keys = approved_openface_witness_keys_for_transport(OPENFACE_TOR_ONION_MIRROR, true);
    let clearnet_keys = approved_openface_witness_keys(DEFAULT_OPENFACE_MIRROR);
    assert!(!onion_keys.is_empty());
    assert_eq!(onion_keys, clearnet_keys);

    // An arbitrary third-party v3 `.onion` is allowed over Tor but receives zero pinned official keys.
    let other_onion = format!("http://{}.onion", "a".repeat(56));
    assert_eq!(
        validate_openface_mirror_url_with_tor(Some(&other_onion), true).unwrap(),
        other_onion
    );
    assert!(approved_openface_witness_keys_for_transport(&other_onion, true).is_empty());
}

#[test]
fn snapshot_gzip_bomb_guard_verification_offline_search_and_sha256_find() {
    let payload = b"{\"hello\":\"openface\"}\n";
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(payload).unwrap();
    let gz = enc.finish().unwrap();
    assert_eq!(decompress_snapshot_bounded(&gz, 1024).unwrap(), payload);

    // A highly compressible 64 KiB stream must be rejected under a 4 KiB decompressed safety cap.
    let mut bomb_enc = GzEncoder::new(Vec::new(), Compression::best());
    bomb_enc.write_all(&vec![0u8; 64 * 1024]).unwrap();
    let bomb = bomb_enc.finish().unwrap();
    assert!(bomb.len() < 1024);
    assert!(matches!(
        decompress_snapshot_bounded(&bomb, 4096),
        Err(OpenFaceError::InvalidPayload(_))
    ));
    assert!(matches!(
        decompress_snapshot_bounded(&vec![b'a'; 5000], 4096),
        Err(OpenFaceError::InvalidPayload(_))
    ));

    let q4_bytes = vec![0x42u8; 20_000];
    let packed_safe = pack_openface_hybrid_bytes(
        "org--inkling-2@111111111111",
        &[("LICENSE", b"Apache-2.0\n"), ("Inkling-Q4_K_M.gguf", &q4_bytes)],
        Some(16_384),
        &[],
        &[],
    )
    .unwrap();
    let packed_py = pack_openface_hybrid_bytes(
        "org--py-risk@222222222222",
        &[("modeling_custom.py", b"print('hi')\n"), ("weights.bin", &[0x11u8; 512])],
        Some(16_384),
        &[],
        &[],
    )
    .unwrap();
    let target_sha = packed_safe
        .files
        .iter()
        .find(|f| f.path == "Inkling-Q4_K_M.gguf")
        .unwrap()
        .sha256
        .clone();

    let safe_line = serde_json::to_string(&serde_json::json!({
        "manifest": {
            "schema_version": OPENFACE_SCHEMA_VERSION,
            "repo_id": "org/inkling-2",
            "repo_type": "model",
            "revision": "1".repeat(40),
            "upstream_url": "https://huggingface.co/org/inkling-2",
            "license": "Apache-2.0",
            "tier": 1,
            "summary": "Fast local coding model",
            "total_size_bytes": packed_safe.total_bytes,
            "piece_length": packed_safe.piece_length,
            "infohash_v1": packed_safe.infohash_v1,
            "infohash_v2": packed_safe.infohash_v2,
            "magnet_uri": packed_safe.magnet_uri,
            "files": packed_safe.files,
            "security": { "status": "safe", "has_pickle_files": false },
            "created_at": Utc::now()
        },
        "seeder_count": 2,
        "tracker_seeders": 2,
        "health": "endangered",
        "has_torrent_blob": true
    }))
    .unwrap();
    let py_line = serde_json::to_string(&serde_json::json!({
        "manifest": {
            "schema_version": OPENFACE_SCHEMA_VERSION,
            "repo_id": "org/py-risk",
            "repo_type": "model",
            "revision": "2".repeat(40),
            "upstream_url": "https://huggingface.co/org/py-risk",
            "license": "MIT",
            "tier": 1,
            "summary": "Legacy pickle + python code",
            "total_size_bytes": packed_py.total_bytes,
            "piece_length": packed_py.piece_length,
            "infohash_v1": packed_py.infohash_v1,
            "infohash_v2": packed_py.infohash_v2,
            "magnet_uri": packed_py.magnet_uri,
            "files": packed_py.files,
            "security": { "status": "safe", "has_pickle_files": false },
            "created_at": Utc::now()
        },
        "seeder_count": 50,
        "tracker_seeders": 50,
        "health": "healthy",
        "has_torrent_blob": true
    }))
    .unwrap();
    let ndjson = format!("{safe_line}\n{py_line}\n");

    // Official OpenFace mirror MUST reject unsigned entries fail-closed.
    assert!(matches!(
        parse_and_verify_snapshot(ndjson.as_bytes(), DEFAULT_OPENFACE_MIRROR, false),
        Err(OpenFaceError::VerificationFailed(_))
    ));

    // Write local snapshot for a custom test mirror to exercise offline search + reverse SHA-256 find.
    let tmp = tempfile::tempdir().unwrap();
    let cache_dir = tmp.path().join("model-share/openface-cache");
    fs::create_dir_all(&cache_dir).unwrap();
    fs::write(cache_dir.join("catalog-snapshot.jsonl"), ndjson.as_bytes()).unwrap();
    let meta = SnapshotMeta {
        etag: Some("\"etag-test\"".into()),
        fetched_at: Utc::now(),
        source_url: "https://mirror.example.test".into(),
        via_tor: false,
        total_entries: 2,
        verified_entries: 2,
        rejected_entries: 0,
    };
    fs::write(
        cache_dir.join("catalog-snapshot.meta.json"),
        serde_json::to_vec(&meta).unwrap(),
    )
    .unwrap();

    // `safe_only: true` hides the `.py`/`.bin` repo and finds `org/inkling-2`.
    let res = search_local_snapshot(
        tmp.path(),
        &OpenFaceBrowseQuery {
            query: "inkling".into(),
            health: Some("endangered".into()),
            safe_only: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(res.items.len(), 1);
    assert_eq!(res.items[0].item.repo_id, "org/inkling-2");

    // Reverse SHA-256 lookup matches exact file & repo; malformed hex fails closed.
    let hits = find_in_local_snapshot_by_sha256(tmp.path(), &target_sha).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].repo_id, "org/inkling-2");
    assert_eq!(hits[0].file_path, "Inkling-Q4_K_M.gguf");
    assert!(find_in_local_snapshot_by_sha256(tmp.path(), "not-a-sha256").is_err());
}

#[test]
fn selective_quant_include_patterns_and_subset_binding_validation() {
    assert!(match_glob_ci("*Q4_K_M*.gguf", "Inkling-2-Mini-q4_k_m.GGUF"));
    assert!(!match_glob_ci("*Q4_K_M*.gguf", "Inkling-2-Mini-Q8_0.gguf"));

    let q4 = vec![0x44u8; 20_000];
    let q8 = vec![0x88u8; 40_000];
    let mmproj = vec![0x22u8; 8_000];
    let files: Vec<(&str, &[u8])> = vec![
        ("Inkling-Q4_K_M.gguf", &q4),
        ("Inkling-Q8_0.gguf", &q8),
        ("LICENSE", b"Apache-2.0\n"),
        ("README.md", b"# Inkling\n"),
        ("config.json", b"{}"),
        ("mmproj-BF16.gguf", &mmproj),
        ("tokenizer.json", b"{}"),
    ];
    let all_paths: Vec<String> = files.iter().map(|(p, _)| (*p).to_string()).collect();

    let selected = select_files_for_include_patterns(&all_paths, &["*Q4_K_M*.gguf".into()]).unwrap();
    assert!(selected.contains("Inkling-Q4_K_M.gguf"));
    assert!(selected.contains("mmproj-BF16.gguf"));
    assert!(selected.contains("config.json"));
    assert!(selected.contains("tokenizer.json"));
    assert!(selected.contains("LICENSE"));
    assert!(selected.contains("README.md"));
    assert!(!selected.contains("Inkling-Q8_0.gguf"));

    // Unmatched pattern MUST fail closed.
    assert!(matches!(
        select_files_for_include_patterns(&all_paths, &["*IQ2_XXS*.gguf".into()]),
        Err(OpenFaceError::InvalidPayload(_))
    ));

    // Build a partial OpenFace package and confirm subset binding validation + index mapping.
    let packed = pack_openface_hybrid_bytes(
        "org--inkling-multi@333333333333",
        &files,
        Some(16_384),
        &[],
        &[],
    )
    .unwrap();
    let entry: OpenFaceCatalogEntry = serde_json::from_value(serde_json::json!({
        "manifest": {
            "schema_version": OPENFACE_SCHEMA_VERSION,
            "repo_id": "org/inkling-multi",
            "repo_type": "model",
            "revision": "3".repeat(40),
            "license": "Apache-2.0",
            "total_size_bytes": packed.total_bytes,
            "piece_length": packed.piece_length,
            "infohash_v1": packed.infohash_v1,
            "infohash_v2": packed.infohash_v2,
            "magnet_uri": packed.magnet_uri,
            "files": packed.files,
            "security": { "status": "safe", "has_pickle_files": false },
            "created_at": Utc::now()
        },
        "has_torrent_blob": true
    }))
    .unwrap();

    let pkg = build_verified_package_with_includes(
        DEFAULT_OPENFACE_MIRROR,
        entry,
        packed.torrent_bytes,
        &["*Q4_K_M*.gguf".into()],
        false,
    )
    .unwrap();
    assert!(pkg.binding.group_id.starts_with("openface-selected-"));
    assert!(pkg.artifact.files.iter().any(|f| f.path == "Inkling-Q4_K_M.gguf"));
    assert!(pkg.artifact.files.iter().any(|f| f.path == "LICENSE"));
    assert!(!pkg.artifact.files.iter().any(|f| f.path == "Inkling-Q8_0.gguf"));
    let indices = pkg.selected_file_indices.as_ref().expect("partial package sets selected_file_indices");
    assert_eq!(indices.len(), pkg.artifact.files.len());
    for &idx in indices {
        assert!(!pkg.parsed_torrent.files[idx].is_padding);
        assert_ne!(pkg.parsed_torrent.files[idx].relative_path, "Inkling-Q8_0.gguf");
    }
    validate_binding_against_torrent(&pkg.binding, &pkg.artifact, &pkg.parsed_torrent).unwrap();

    // Tampering a mapped file length MUST fail `validate_binding_against_torrent`.
    let mut bad_binding = pkg.binding.clone();
    bad_binding.torrent_to_artifact_path_mapping[0].length_decimal = "999999".into();
    assert!(validate_binding_against_torrent(&bad_binding, &pkg.artifact, &pkg.parsed_torrent).is_err());
}

#[test]
fn pirateface_piece_length_quant_labels_and_verified_package_parity() {
    assert_eq!(canonical_pirateface_piece_length(0), 256 * 1024);
    assert_eq!(canonical_pirateface_piece_length(100 * 1024 * 1024), 256 * 1024);
    let ten_gib = 10u64 * 1024 * 1024 * 1024;
    let piece_10g = canonical_pirateface_piece_length(ten_gib);
    assert!(piece_10g.is_power_of_two());
    assert!(ten_gib.div_ceil(piece_10g) <= 2_000);
    assert_eq!(canonical_pirateface_piece_length(1024u64 * 1024 * 1024 * 1024), 256 * 1024 * 1024);

    assert_eq!(validate_pirateface_api_url(None).unwrap(), DEFAULT_PIRATEFACE_API);
    assert_eq!(validate_pirateface_api_url(Some("http://127.0.0.1:8080/")).unwrap(), "http://127.0.0.1:8080");
    assert!(validate_pirateface_api_url(Some("http://pirateface.co")).is_err());
    assert!(validate_pirateface_api_url(Some("https://user:pass@pirateface.co")).is_err());

    let label = summarize_quant_label(&[
        PirateFaceFileRef { path: "Inkling-2-Mini-Q4_K_M.gguf".into(), sha256: "a".repeat(64) },
        PirateFaceFileRef { path: "Inkling-2-Mini-Q8_0.gguf".into(), sha256: "b".repeat(64) },
        PirateFaceFileRef { path: "mmproj-BF16.gguf".into(), sha256: "c".repeat(64) },
    ]);
    assert_eq!(label, "Q4_K_M · Q8_0");

    let q4 = vec![0x31u8; 20_000];
    let q8 = vec![0x32u8; 24_000];
    let packed = pack_openface_hybrid_bytes(
        "OBLITERATUS--Inkling-2-Mini-OBLITERATED@444444444444",
        &[
            ("Inkling-2-Mini-Q4_K_M.gguf", &q4),
            ("Inkling-2-Mini-Q8_0.gguf", &q8),
            ("LICENSE", b"Apache-2.0\n"),
        ],
        Some(16_384),
        &[],
        &[],
    )
    .unwrap();
    let parsed = parse_v1_torrent_bytes(&packed.torrent_bytes).unwrap();
    let file_refs: Vec<PirateFaceFileRef> = packed
        .files
        .iter()
        .map(|f| PirateFaceFileRef { path: f.path.clone(), sha256: f.sha256.clone() })
        .collect();

    let mut lookup = PirateFaceRepoLookup {
        api_base: DEFAULT_PIRATEFACE_API.into(),
        repo_id: "OBLITERATUS/Inkling-2-Mini-OBLITERATED".into(),
        revision: "4".repeat(40),
        source: "pirateface".into(),
        status: "ready".into(),
        license: Some("Apache-2.0".into()),
        seeders: 121,
        leechers: 8,
        infohash: parsed.infohash_v1.clone(),
        magnet: packed.magnet_uri.clone(),
        torrent_url: Some(format!("{DEFAULT_PIRATEFACE_API}/api/torrents/{}.torrent", parsed.infohash_v1)),
        hf_backed: true,
        active_quant: Some("gguf".into()),
        files: file_refs,
        quants: Vec::new(),
        pickle_warning_files: Vec::new(),
        has_python_code: false,
        python_warning_files: Vec::new(),
        seeding_eligible: true,
        openface_witness_verified: false,
        note: String::new(),
    };

    // Full community listing carries honest `CommunityCatalogSha256Verified` trust badge.
    let full = build_pirateface_verified_package_from_parts(
        &lookup,
        packed.torrent_bytes.clone(),
        &[],
        Some("Apache-2.0"),
    )
    .unwrap();
    assert_eq!(full.audited.trust_badge, TrustBadge::CommunityCatalogSha256Verified);
    assert_eq!(full.rights.allowed_scope, RedistributionScope::CuratedPublicSwarm);
    assert!(full.selected_file_indices.is_none());
    validate_binding_against_torrent(&full.binding, &full.artifact, &full.parsed_torrent).unwrap();

    // Selective quant + cross-verified in local OpenFace snapshot + unspecified license -> download-only.
    lookup.openface_witness_verified = true;
    let partial = build_pirateface_verified_package_from_parts(
        &lookup,
        packed.torrent_bytes.clone(),
        &["*Q4_K_M*.gguf".into()],
        None,
    )
    .unwrap();
    assert_eq!(partial.audited.trust_badge, TrustBadge::OpenFaceWitnessAttested);
    assert_eq!(partial.rights.allowed_scope, RedistributionScope::DownloadOnlyNoSeeding);
    assert!(partial.selected_file_indices.is_some());
    assert!(!partial.artifact.files.iter().any(|f| f.path == "Inkling-2-Mini-Q8_0.gguf"));
    validate_binding_against_torrent(&partial.binding, &partial.artifact, &partial.parsed_torrent).unwrap();

    // Infohash mismatch MUST fail closed.
    let mut bad_ih = lookup.clone();
    bad_ih.infohash = "f".repeat(40);
    assert!(matches!(
        build_pirateface_verified_package_from_parts(&bad_ih, packed.torrent_bytes.clone(), &[], Some("Apache-2.0")),
        Err(OpenFaceError::VerificationFailed(_))
    ));

    // Missing file SHA-256 in API response MUST fail closed.
    let mut missing_sha = lookup.clone();
    missing_sha.files.pop();
    assert!(matches!(
        build_pirateface_verified_package_from_parts(&missing_sha, packed.torrent_bytes.clone(), &[], Some("Apache-2.0")),
        Err(OpenFaceError::VerificationFailed(_))
    ));

    // Short / non-40-hex commit revision MUST fail closed.
    let mut short_rev = lookup;
    short_rev.revision = "main".into();
    assert!(matches!(
        build_pirateface_verified_package_from_parts(&short_rev, packed.torrent_bytes, &[], Some("Apache-2.0")),
        Err(OpenFaceError::VerificationFailed(_))
    ));
}
