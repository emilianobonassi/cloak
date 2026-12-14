//! Wave B1 offline gzipped ETag catalog snapshot (`/api/v1/snapshot/catalog.jsonl`),
//! strict 128 MiB streaming decompression guard, per-entry Ed25519 v2 witness verification,
//! zero-query-leak local search, and reverse SHA-256 provenance lookup (`openface find`).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use cloak_core::storage::{make_owner_only_dir, write_owner_only_atomically};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::openface::{
    ControlPlaneContext, DEFAULT_OPENFACE_MIRROR, OPENFACE_TOR_ONION_HOST, OpenFaceBrowseQuery,
    OpenFaceBrowseResponse, OpenFaceBrowseRow, OpenFaceCatalogEntry, OpenFaceDownloadFile,
    OpenFaceError, OpenFaceStats, approved_openface_witness_keys_for_transport,
    audit_openface_entry_for_transport, build_control_plane_client, check_control_plane_policy,
    count_openface_witnesses, get_with_mirror_failover, has_invalid_attestation,
    is_valid_tor_v3_onion_host, mirror_candidates, read_bounded_bytes, read_listing_for_transport,
    validate_openface_mirror_url_with_tor,
};

pub const MAX_SNAPSHOT_DECOMPRESSED_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_SNAPSHOT_COMPRESSED_BYTES: usize = 64 * 1024 * 1024;
pub const SNAPSHOT_MAX_AGE_SECS: i64 = 6 * 3600;
pub const OFFICIAL_OPENFACE_CATALOG_ID: &str = "openface-official";

/// Canonical logical catalog identity for snapshot cache matching and ETag reuse.
/// All official OpenFace mirrors (`https://openface.co`, `https://*.openface.co`, and the official
/// Tor v3 `.onion` host) resolve to `"openface-official"` so automatic mirror failover never
/// prevents offline snapshot opens. Custom third-party mirrors retain their normalized origin URL.
pub fn logical_catalog_id(mirror_url: &str, tor_routed: bool) -> String {
    if let Ok(u) = Url::parse(mirror_url.trim())
        && let Some(host) = u.host_str()
    {
        let host = host.to_ascii_lowercase();
        let https_official = u.scheme() == "https" && (host == "openface.co" || host.ends_with(".openface.co"));
        let onion_official = tor_routed && u.scheme() == "http" && host == OPENFACE_TOR_ONION_HOST;
        if https_official || onion_official {
            return OFFICIAL_OPENFACE_CATALOG_ID.into();
        }
        return u.as_str().trim_end_matches('/').to_ascii_lowercase();
    }
    mirror_url.trim().trim_end_matches('/').to_ascii_lowercase()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    pub fetched_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_mirror_url: Option<String>,
    pub source_url: String,
    #[serde(default)]
    pub via_tor: bool,
    pub total_entries: usize,
    pub verified_entries: usize,
    pub rejected_entries: usize,
}

impl SnapshotMeta {
    /// Returns the logical catalog identity for this cached snapshot, deriving it cleanly from
    /// `source_url` for older metadata files written prior to explicit `catalog_id` persistence.
    pub fn effective_catalog_id(&self) -> String {
        self.catalog_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| logical_catalog_id(&self.source_url, self.via_tor))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotSyncResult {
    pub from_cache: bool,
    pub not_modified: bool,
    pub stale_fallback: bool,
    pub catalog_id: String,
    pub source_url: String,
    pub via_tor: bool,
    pub cache_path: String,
    pub fetched_at: DateTime<Utc>,
    pub total_entries: usize,
    pub verified_entries: usize,
    pub rejected_entries: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotFileHit {
    pub source: String,
    pub repo_id: String,
    pub repo_type: String,
    pub revision: String,
    pub file_path: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub infohash_v1: String,
    pub infohash_v2: String,
    pub license: Option<String>,
    pub locally_verified_witnesses: usize,
}

fn cache_paths(data_dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let dir = data_dir.join("model-share/openface-cache");
    let snap = dir.join("catalog-snapshot.jsonl");
    let meta = dir.join("catalog-snapshot.meta.json");
    (dir, snap, meta)
}

/// Decompresses gzip-encoded bytes (detected via magic `0x1f 0x8b`) with a hard byte ceiling
/// to prevent gzip bombs, or returns raw JSONL bytes bounded by `max_bytes`.
pub fn decompress_snapshot_bounded(raw: &[u8], max_bytes: usize) -> Result<Vec<u8>, OpenFaceError> {
    if raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        let mut decoder = GzDecoder::new(raw).take((max_bytes as u64).saturating_add(1));
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|e| OpenFaceError::InvalidPayload(format!("corrupt gzip snapshot: {e}")))?;
        if out.len() > max_bytes {
            return Err(OpenFaceError::InvalidPayload(format!(
                "decompressed snapshot exceeded {max_bytes}-byte safety cap"
            )));
        }
        Ok(out)
    } else {
        if raw.len() > max_bytes {
            return Err(OpenFaceError::InvalidPayload(format!(
                "snapshot exceeded {max_bytes}-byte safety cap"
            )));
        }
        Ok(raw.to_vec())
    }
}

/// Verifies every NDJSON entry in a snapshot against pinned Ed25519 witness keys, returning
/// only verified entries along with `(total, verified, rejected)` counts.
pub fn parse_and_verify_snapshot(
    raw_jsonl: &[u8],
    mirror_url: &str,
    tor_routed: bool,
) -> Result<(Vec<OpenFaceBrowseRow>, usize, usize, usize), OpenFaceError> {
    let approved = approved_openface_witness_keys_for_transport(mirror_url, tor_routed);
    let enforce_witness = !approved.is_empty();
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    let (mut total, mut verified, mut rejected) = (0usize, 0usize, 0usize);

    for line in raw_jsonl.split(|&b| b == b'\n') {
        let trimmed = trim_ascii_bytes(line);
        if trimmed.is_empty() {
            continue;
        }
        total += 1;
        let Ok(listing) = read_listing_for_transport(mirror_url, trimmed, tor_routed) else {
            rejected += 1;
            continue;
        };
        if has_invalid_attestation(&listing.entry.manifest) {
            rejected += 1;
            continue;
        }
        if enforce_witness {
            let counts = count_openface_witnesses(&listing.entry.manifest, approved);
            if counts.trusted_witnesses == 0 {
                rejected += 1;
                continue;
            }
        }
        verified += 1;
        if !seen.insert(listing.selection.id.clone()) {
            continue;
        }
        let item = audit_openface_entry_for_transport(mirror_url, &listing.entry, tor_routed);
        let files = if listing.download_issue.is_some() {
            Vec::new()
        } else {
            listing
                .entry
                .manifest
                .files
                .iter()
                .map(|f| {
                    let spec = listing.entry.manifest.file_spec(f);
                    OpenFaceDownloadFile {
                        url: spec.download_url(listing.entry.manifest.https_base()),
                        path: spec.path,
                        size: spec.size,
                        sha256: spec.sha256,
                    }
                })
                .collect()
        };
        rows.push(OpenFaceBrowseRow {
            item,
            selection: listing.selection,
            files,
            download_issue: listing.download_issue.map(str::to_owned),
        });
    }
    if enforce_witness && verified == 0 && rejected > 0 {
        return Err(OpenFaceError::VerificationFailed(format!(
            "snapshot failed Ed25519 witness verification ({rejected} entries rejected)"
        )));
    }
    Ok((rows, total, verified, rejected))
}

fn trim_ascii_bytes(mut s: &[u8]) -> &[u8] {
    while let Some((&b, rest)) = s.split_first() {
        if b.is_ascii_whitespace() { s = rest; } else { break; }
    }
    while let Some((&b, rest)) = s.split_last() {
        if b.is_ascii_whitespace() { s = rest; } else { break; }
    }
    s
}

/// Fetches or revalidates OpenFace's gzipped NDJSON catalog snapshot with conditional ETag,
/// strict 128 MiB decompression ceiling, and per-entry Ed25519 v2 witness verification.
pub async fn sync_openface_snapshot(
    data_dir: &Path,
    mirror_url: Option<&str>,
    force_refresh: bool,
    offline_only: bool,
    ctx: ControlPlaneContext<'_>,
) -> Result<SnapshotSyncResult, OpenFaceError> {
    let requested_onion = mirror_url
        .and_then(|raw| Url::parse(raw.trim()).ok())
        .and_then(|u| u.host_str().map(is_valid_tor_v3_onion_host))
        .unwrap_or(false);
    let tor_routed = ctx.via_tor || requested_onion;
    let mirror = validate_openface_mirror_url_with_tor(mirror_url, tor_routed)?;
    let requested_catalog = logical_catalog_id(&mirror, tor_routed);
    let (cache_dir, snap_path, meta_path) = cache_paths(data_dir);
    let existing_meta: Option<SnapshotMeta> = fs::read(&meta_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let has_local = snap_path.is_file() && existing_meta.is_some();

    if let Some(meta) = existing_meta.as_ref()
        && has_local
        && meta.effective_catalog_id() == requested_catalog
    {
        let age_secs = Utc::now().signed_duration_since(meta.fetched_at).num_seconds();
        if offline_only || ctx.offline_session_enforced || (!force_refresh && age_secs < SNAPSHOT_MAX_AGE_SECS) {
            let raw = fs::read(&snap_path).map_err(|e| OpenFaceError::Io(e.to_string()))?;
            let (_, total, verified, rejected) = parse_and_verify_snapshot(&raw, &meta.source_url, meta.via_tor)?;
            return Ok(SnapshotSyncResult {
                from_cache: true,
                not_modified: false,
                stale_fallback: false,
                catalog_id: meta.effective_catalog_id(),
                source_url: meta.source_url.clone(),
                via_tor: meta.via_tor,
                cache_path: snap_path.to_string_lossy().into_owned(),
                fetched_at: meta.fetched_at,
                total_entries: total,
                verified_entries: verified,
                rejected_entries: rejected,
            });
        }
    }

    if offline_only || ctx.offline_session_enforced {
        return Err(OpenFaceError::PolicyDenied(
            "No cached OpenFace snapshot found on disk. Sync once online (or over Tor) for offline search.".into(),
        ));
    }
    check_control_plane_policy(
        ctx.profile,
        ctx.offline_session_enforced,
        tor_routed,
        "OpenFace catalog snapshot sync",
    )?;
    let client = build_control_plane_client(
        ctx.tor_socks_proxy,
        tor_routed,
        Duration::from_secs(if tor_routed { 90 } else { 45 }),
    )?;
    let candidates = mirror_candidates(&mirror, tor_routed);
    let mut headers: Vec<(&str, &str)> = vec![("Accept-Encoding", "gzip")];
    let etag_owned = existing_meta
        .as_ref()
        .filter(|m| has_local && !force_refresh && m.effective_catalog_id() == requested_catalog)
        .and_then(|m| m.etag.clone());
    if let Some(et) = etag_owned.as_deref() {
        headers.push(("If-None-Match", et));
    }

    let fetched = get_with_mirror_failover(&client, &candidates, "/api/v1/snapshot/catalog.jsonl", &headers).await;
    let (resp, winner) = match fetched {
        Ok(ok) => ok,
        Err(err) => {
            if let Some(meta) = existing_meta
                && has_local
                && meta.effective_catalog_id() == requested_catalog
                && let Ok(raw) = fs::read(&snap_path)
                && let Ok((_, total, verified, rejected)) = parse_and_verify_snapshot(&raw, &meta.source_url, meta.via_tor)
            {
                let catalog_id = meta.effective_catalog_id();
                return Ok(SnapshotSyncResult {
                    from_cache: true,
                    not_modified: false,
                    stale_fallback: true,
                    catalog_id,
                    source_url: meta.source_url,
                    via_tor: meta.via_tor,
                    cache_path: snap_path.to_string_lossy().into_owned(),
                    fetched_at: meta.fetched_at,
                    total_entries: total,
                    verified_entries: verified,
                    rejected_entries: rejected,
                });
            }
            return Err(err);
        }
    };

    if resp.status() == reqwest::StatusCode::NOT_MODIFIED
        && has_local
        && let Some(mut meta) = existing_meta
        && meta.effective_catalog_id() == requested_catalog
    {
        if let Some(et) = resp.headers().get(reqwest::header::ETAG).and_then(|v| v.to_str().ok()) {
            meta.etag = Some(et.trim().to_string());
        }
        meta.fetched_at = Utc::now();
        meta.catalog_id = Some(requested_catalog.clone());
        meta.configured_mirror_url = Some(mirror.clone());
        let raw = fs::read(&snap_path).map_err(|e| OpenFaceError::Io(e.to_string()))?;
        let (_, total, verified, rejected) = parse_and_verify_snapshot(&raw, &meta.source_url, meta.via_tor)?;
        meta.total_entries = total;
        meta.verified_entries = verified;
        meta.rejected_entries = rejected;
        if let Ok(bytes) = serde_json::to_vec_pretty(&meta) {
            let _ = write_owner_only_atomically(&meta_path, &bytes);
        }
        return Ok(SnapshotSyncResult {
            from_cache: true,
            not_modified: true,
            stale_fallback: false,
            catalog_id: requested_catalog,
            source_url: winner,
            via_tor: tor_routed,
            cache_path: snap_path.to_string_lossy().into_owned(),
            fetched_at: meta.fetched_at,
            total_entries: total,
            verified_entries: verified,
            rejected_entries: rejected,
        });
    }

    if !resp.status().is_success() {
        return Err(OpenFaceError::Network(format!(
            "catalog snapshot returned HTTP {} from {winner}",
            resp.status()
        )));
    }
    let etag = resp
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let wire = read_bounded_bytes(resp, MAX_SNAPSHOT_COMPRESSED_BYTES).await?;
    let jsonl = decompress_snapshot_bounded(&wire, MAX_SNAPSHOT_DECOMPRESSED_BYTES)?;
    let (_, total, verified, rejected) = parse_and_verify_snapshot(&jsonl, &winner, tor_routed)?;

    make_owner_only_dir(&cache_dir).map_err(|e| OpenFaceError::Io(e.to_string()))?;
    let now = Utc::now();
    let meta = SnapshotMeta {
        etag,
        fetched_at: now,
        catalog_id: Some(requested_catalog.clone()),
        configured_mirror_url: Some(mirror),
        source_url: winner.clone(),
        via_tor: tor_routed,
        total_entries: total,
        verified_entries: verified,
        rejected_entries: rejected,
    };
    write_owner_only_atomically(&snap_path, &jsonl).map_err(|e| OpenFaceError::Io(e.to_string()))?;
    let meta_bytes = serde_json::to_vec_pretty(&meta).map_err(|e| OpenFaceError::Io(e.to_string()))?;
    write_owner_only_atomically(&meta_path, &meta_bytes).map_err(|e| OpenFaceError::Io(e.to_string()))?;

    Ok(SnapshotSyncResult {
        from_cache: false,
        not_modified: false,
        stale_fallback: false,
        catalog_id: requested_catalog,
        source_url: winner,
        via_tor: tor_routed,
        cache_path: snap_path.to_string_lossy().into_owned(),
        fetched_at: now,
        total_entries: total,
        verified_entries: verified,
        rejected_entries: rejected,
    })
}

/// Loads all verified `OpenFaceCatalogEntry` objects from the local snapshot cache,
/// enforcing pinned Ed25519 witness verification for official mirrors (`storage_interop`).
pub(crate) fn load_verified_snapshot_entries(
    data_dir: &Path,
) -> Result<(Vec<OpenFaceCatalogEntry>, String, bool), OpenFaceError> {
    let (_, snap_path, meta_path) = cache_paths(data_dir);
    let raw = fs::read(&snap_path).map_err(|_| {
        OpenFaceError::Io("No cached OpenFace snapshot on disk yet. Click Sync Snapshot once first.".into())
    })?;
    let meta: Option<SnapshotMeta> = fs::read(&meta_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let source_url = meta
        .as_ref()
        .map(|m| m.source_url.clone())
        .unwrap_or_else(|| DEFAULT_OPENFACE_MIRROR.into());
    let via_tor = meta.as_ref().is_some_and(|m| m.via_tor);
    let approved = approved_openface_witness_keys_for_transport(&source_url, via_tor);
    let enforce_witness = !approved.is_empty();

    let mut entries = Vec::new();
    let mut seen_v2 = BTreeSet::new();
    let (mut verified, mut rejected) = (0usize, 0usize);
    for line in raw.split(|&b| b == b'\n') {
        let trimmed = trim_ascii_bytes(line);
        if trimmed.is_empty() {
            continue;
        }
        let Ok(listing) = read_listing_for_transport(&source_url, trimmed, via_tor) else {
            rejected += 1;
            continue;
        };
        if has_invalid_attestation(&listing.entry.manifest) {
            rejected += 1;
            continue;
        }
        if enforce_witness && count_openface_witnesses(&listing.entry.manifest, approved).trusted_witnesses == 0 {
            rejected += 1;
            continue;
        }
        verified += 1;
        let key = listing.entry.manifest.infohash_v2.to_ascii_lowercase();
        if seen_v2.insert(key) {
            entries.push(listing.entry);
        }
    }
    if enforce_witness && verified == 0 && rejected > 0 {
        return Err(OpenFaceError::VerificationFailed(format!(
            "snapshot failed Ed25519 witness verification ({rejected} entries rejected)"
        )));
    }
    Ok((entries, source_url, via_tor))
}

/// Zero-network, zero-query-leak local search across the verified cached OpenFace snapshot.
pub fn search_local_snapshot(
    data_dir: &Path,
    query: &OpenFaceBrowseQuery,
) -> Result<OpenFaceBrowseResponse, OpenFaceError> {
    let (_, snap_path, meta_path) = cache_paths(data_dir);
    let raw = fs::read(&snap_path).map_err(|_| {
        OpenFaceError::Io("No cached OpenFace snapshot on disk yet. Click Sync Snapshot once to enable offline search.".into())
    })?;
    let meta: Option<SnapshotMeta> = fs::read(&meta_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let source_url = meta
        .as_ref()
        .map(|m| m.source_url.as_str())
        .unwrap_or(DEFAULT_OPENFACE_MIRROR);
    let via_tor = meta.as_ref().is_some_and(|m| m.via_tor);
    let (all_rows, _, verified, _) = parse_and_verify_snapshot(&raw, source_url, via_tor)?;

    let q_lower = query.query.trim().to_ascii_lowercase();
    let health_filter = query
        .health
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty() && !h.eq_ignore_ascii_case("all"));
    let rtype = query.repo_type.as_deref().unwrap_or("model");

    let mut endangered_count = 0u64;
    let mut active_swarm_seeders = 0u64;
    let mut filtered: Vec<OpenFaceBrowseRow> = Vec::new();
    for row in all_rows {
        if row.item.health.eq_ignore_ascii_case("endangered") {
            endangered_count += 1;
        }
        active_swarm_seeders = active_swarm_seeders.saturating_add(row.item.seeder_count);
        if !rtype.is_empty() && rtype != "all" && !row.item.repo_type.eq_ignore_ascii_case(rtype) {
            continue;
        }
        if !q_lower.is_empty()
            && !row.item.repo_id.to_ascii_lowercase().contains(&q_lower)
            && !row.item.summary.to_ascii_lowercase().contains(&q_lower)
        {
            continue;
        }
        if let Some(h) = health_filter && !row.item.health.eq_ignore_ascii_case(h) {
            continue;
        }
        if query.max_size_bytes.is_some_and(|cap| row.item.total_size_bytes > cap) {
            continue;
        }
        if query.safe_only && (!row.item.pickle_warning_files.is_empty() || row.item.has_python_code) {
            continue;
        }
        if query.official_only && !row.item.is_official_org {
            continue;
        }
        filtered.push(row);
    }
    // OpenFace v0.4.0 relevance ranking when a search query is active: boost exact org matches,
    // curated Official Orgs, and clean non-pickle/non-Python repos above unverified/risky forks.
    if q_lower.is_empty() {
        filtered.sort_by(|a, b| {
            b.item
                .seeder_count
                .cmp(&a.item.seeder_count)
                .then_with(|| a.item.repo_id.cmp(&b.item.repo_id))
        });
    } else {
        filtered.sort_by(|a, b| {
            let score = |row: &OpenFaceBrowseRow| -> (u8, u8, u8, u64) {
                let exact_org = u8::from(
                    crate::orgs::repo_org_prefix(&row.item.repo_id).eq_ignore_ascii_case(&q_lower),
                );
                let official = u8::from(row.item.is_official_org);
                let clean = u8::from(row.item.pickle_warning_files.is_empty() && !row.item.has_python_code);
                (exact_org, official, clean, row.item.seeder_count)
            };
            score(b).cmp(&score(a)).then_with(|| a.item.repo_id.cmp(&b.item.repo_id))
        });
    }
    let total = filtered.len() as u64;
    let offset = query.offset.unwrap_or(0) as usize;
    let limit = query.limit.unwrap_or(25).clamp(1, 100) as usize;
    let items: Vec<OpenFaceBrowseRow> = filtered.into_iter().skip(offset).take(limit).collect();
    let next_offset = (offset as u64).saturating_add(items.len() as u64);
    let has_more = !items.is_empty() && next_offset < total;

    Ok(OpenFaceBrowseResponse {
        mirror_url: source_url.to_string(),
        stats: Some(OpenFaceStats {
            total_repos: verified as u64,
            verified_repos: verified as u64,
            pending_targets: 0,
            total_models: verified as u64,
            total_datasets: 0,
            total_bytes: 0,
            verified_bytes: 0,
            endangered_count,
            vulnerable_count: 0,
            immortal_count: 0,
            active_seed_nodes: 0,
            active_swarm_seeders,
            active_swarm_leechers: 0,
        }),
        total,
        next_offset: Some(next_offset),
        has_more,
        items,
        note: "Offline local search over Ed25519-verified OpenFace snapshot (zero search query egress).".into(),
    })
}

/// Reverse SHA-256 provenance lookup (`openface find`) across the verified local snapshot.
pub fn find_in_local_snapshot_by_sha256(
    data_dir: &Path,
    sha256_hex: &str,
) -> Result<Vec<SnapshotFileHit>, OpenFaceError> {
    let needle = sha256_hex.trim().to_ascii_lowercase();
    if needle.len() != 64 || !needle.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(OpenFaceError::InvalidPayload(
            "Provide a valid 64-character SHA-256 hex digest.".into(),
        ));
    }
    let (_, snap_path, meta_path) = cache_paths(data_dir);
    let Ok(raw) = fs::read(&snap_path) else {
        return Ok(Vec::new());
    };
    let meta: Option<SnapshotMeta> = fs::read(&meta_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let source_url = meta
        .as_ref()
        .map(|m| m.source_url.as_str())
        .unwrap_or(DEFAULT_OPENFACE_MIRROR);
    let via_tor = meta.as_ref().is_some_and(|m| m.via_tor);
    let (rows, _, _, _) = parse_and_verify_snapshot(&raw, source_url, via_tor)?;

    let mut hits = Vec::new();
    for row in rows {
        for f in row.files {
            if f.sha256.eq_ignore_ascii_case(&needle) {
                hits.push(SnapshotFileHit {
                    source: "openface-snapshot".into(),
                    repo_id: row.item.repo_id.clone(),
                    repo_type: row.item.repo_type.clone(),
                    revision: row.item.revision.clone(),
                    file_path: f.path,
                    size_bytes: f.size,
                    sha256: f.sha256,
                    infohash_v1: row.item.infohash_v1.clone(),
                    infohash_v2: row.item.infohash_v2.clone(),
                    license: row.item.license.clone(),
                    locally_verified_witnesses: row.item.locally_verified_witnesses,
                });
            }
        }
    }
    Ok(hits)
}

/// Cryptographically verified OpenFace snapshot manifest entry (`locally_verified_witnesses > 0`)
/// used to cross-check external community catalogs (such as Pirate Face) by exact revision,
/// infohash, and per-file SHA-256 — never by `repo_id` string alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedSnapshotManifest {
    pub repo_id: String,
    pub revision: String,
    pub infohash_v1: String,
    pub locally_verified_witnesses: usize,
    pub verified_witness_labels: Vec<String>,
    pub file_sha256s: BTreeMap<String, String>,
}

fn is_hex_of_len(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Returns true iff an Ed25519-verified local OpenFace manifest matches `(repo_id, infohash_v1)`.
pub fn snapshot_matches_spotlight(
    manifests: &[VerifiedSnapshotManifest],
    repo_id: &str,
    infohash_v1: &str,
) -> bool {
    if !is_hex_of_len(infohash_v1, 40) {
        return false;
    }
    manifests.iter().any(|m| {
        m.locally_verified_witnesses > 0
            && m.repo_id.eq_ignore_ascii_case(repo_id)
            && m.infohash_v1.eq_ignore_ascii_case(infohash_v1)
    })
}

/// Returns true iff an Ed25519-verified local OpenFace manifest matches `(repo_id, 40-hex revision)`.
pub fn snapshot_matches_maker(
    manifests: &[VerifiedSnapshotManifest],
    repo_id: &str,
    revision: &str,
) -> bool {
    if !is_hex_of_len(revision, 40) {
        return false;
    }
    manifests.iter().any(|m| {
        m.locally_verified_witnesses > 0
            && m.repo_id.eq_ignore_ascii_case(repo_id)
            && m.revision.eq_ignore_ascii_case(revision)
    })
}

/// Returns the matching Ed25519-verified local OpenFace manifest iff `repo_id`, 40-hex `revision`,
/// optional full-torrent `infohash_v1`, and EVERY `(relative_path, sha256)` pair match identically.
pub fn snapshot_match_for_files<'a>(
    manifests: &'a [VerifiedSnapshotManifest],
    repo_id: &str,
    revision: &str,
    expected_infohash_v1: Option<&str>,
    files: &[(&str, &str)],
) -> Option<&'a VerifiedSnapshotManifest> {
    if !is_hex_of_len(revision, 40) || files.is_empty() {
        return None;
    }
    if let Some(ih) = expected_infohash_v1
        && !is_hex_of_len(ih, 40)
    {
        return None;
    }
    manifests.iter().find(|m| {
        m.locally_verified_witnesses > 0
            && m.repo_id.eq_ignore_ascii_case(repo_id)
            && m.revision.eq_ignore_ascii_case(revision)
            && expected_infohash_v1.is_none_or(|ih| m.infohash_v1.eq_ignore_ascii_case(ih))
            && files.iter().all(|(path, sha)| {
                is_hex_of_len(sha, 64)
                    && m.file_sha256s
                        .get(*path)
                        .is_some_and(|verified_sha| verified_sha.eq_ignore_ascii_case(sha))
            })
    })
}

/// Loads all Ed25519-witness-verified OpenFace manifests (`locally_verified_witnesses > 0`) from
/// the local snapshot cache, preserving exact revision, `infohash_v1`, and per-file SHA-256 maps.
pub fn verified_manifests_in_local_snapshot(data_dir: &Path) -> Vec<VerifiedSnapshotManifest> {
    let (_, snap_path, meta_path) = cache_paths(data_dir);
    let Ok(raw) = fs::read(&snap_path) else {
        return Vec::new();
    };
    let meta: Option<SnapshotMeta> = fs::read(&meta_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let source_url = meta
        .as_ref()
        .map(|m| m.source_url.as_str())
        .unwrap_or(DEFAULT_OPENFACE_MIRROR);
    let via_tor = meta.as_ref().is_some_and(|m| m.via_tor);
    let Ok((rows, _, _, _)) = parse_and_verify_snapshot(&raw, source_url, via_tor) else {
        return Vec::new();
    };
    rows.into_iter()
        .filter(|r| r.item.locally_verified_witnesses > 0 && !r.files.is_empty())
        .map(|r| VerifiedSnapshotManifest {
            repo_id: r.item.repo_id,
            revision: r.item.revision,
            infohash_v1: r.item.infohash_v1,
            locally_verified_witnesses: r.item.locally_verified_witnesses,
            verified_witness_labels: r.item.verified_witness_labels,
            file_sha256s: r
                .files
                .into_iter()
                .map(|f| (f.path, f.sha256.to_ascii_lowercase()))
                .collect(),
        })
        .collect()
}
