# Upstream Fast-Follow Audit — OpenFace `v0.4.3` & PirateFace `v0.3.1`

- **Audit Date:** 2026-12-14
- **Upstream Baselines Audited:**
  - `openface-ai/openface`: `v0.4.0` -> `v0.4.3` (`ae72d25c`) + post-release `267d4076` (`2026-12-14T18:35Z`)
  - `pirateface/pirateface_cli`: `0.2.50` -> `v0.3.1` (`7b5c814c`, `2026-12-14T18:16Z`)
- **Cloak Baseline:** `regents-ai/cloak` `origin/main @ 2a6ef94a` (`core/crates/cloak-model-share/`)

## 1. Verified Already At Parity (Zero Drift)

| Area | Upstream (`v0.4.3` / `v0.3.1`) | Cloak (`origin/main @ 2a6ef94a`) | Status |
|---|---|---|---|
| **Pinned Ed25519 Witness Keys** | `pkg/manifest/witness.go`: `1040fc46...636e71` (`openface-epyc-datasets`) & `61c4c7ba...0c0837` (`openface-witness-1`) | `openface.rs:684-691`: exact same 2 pinned Ed25519 keys + canonical `y < p` + 10 small-order torsion rejections | **Parity OK** |
| **EU Tor v3 `.onion` Mirror** | `khhesi4kbuidv7rxsrvxhzfltwpfycnfhqu6ss2tlml347o7xlu5krid.onion` | `openface.rs:32-33`: exact same `.onion`, pinned only over fail-closed `socks5h://` | **Parity OK** |
| **Curated Official Orgs** | `pkg/catalog/orgs.go`: 75 canonical AI labs / quant maintainers | `orgs.rs:12-91`: exact 75/75 match + NFKC/confusable homoglyph + Levenshtein guard | **Parity OK** |
| **OpenFace Packing Exclusions** | `pkg/torrentpack/pack.go:572` `shouldExcludePath` | `openface.rs:2036` `should_exclude_from_pack`: exact match (`.git`, `.huggingface`, `.no_exist`, `.DS_Store`, `Thumbs.db`, `openface.manifest.v1.json`, `.tmp`, `.part`, `.incomplete`, `.lock`, `.metadata`, `.openface.torrent`) | **Parity OK** |
| **IPv4 CGNAT / Metadata SSRF** | `fastfetch.IsBlockedIP`: blocks `100.64.0.0/10` (covers Alibaba `100.100.100.200`), `0.0.0.0/8`, `169.254.0.0/16`, RFC 1918, `fc00::/7` (covers AWS IPv6 IMDS `fd00:ec2::254`), `64:ff9b::/96` & `64:ff9b:1::/48` | `openface.rs:374-410`: already blocks all of these IPv4/ULA/NAT64 ranges | **Parity OK** |
| **Split-GGUF Shard Completeness** | `v0.4.3` strict split-GGUF shard completeness checks | macOS `#10B` (`2a6ef94a`) & Windows/Linux (`swarmClient.ts`): both enforce `isComplete` and block downloading broken partial shard families | **Parity OK** |

## 2. Actionable Rust Security & Protocol Fast-Follows (Next Core Wave — After Wave 2A Slimming)

| Priority | Upstream Source | Gap in Cloak `cloak-model-share` | Planned Fix & Target File |
|---|---|---|---|
| **P1 (Security)** | `openface v0.4.3` `GHSA-cwwp-h393-7c44` (`pkg/fastfetch/fetcher.go:160`) | `openface.rs:393-410` `is_non_public_ipv6` does not yet reject **6to4 (`2002::/16`)**, **Teredo (`2001::/32`)**, or **non-global IPv6 outside `2000::/3`** (fail-closed). | Add `(segs[0] & 0xe000) != 0x2000 \|\| segs[0] == 0x2002 \|\| (segs[0] == 0x2001 && segs[1] == 0)` to `is_non_public_ipv6` in `openface.rs` + unit tests (`~+12` prod LOC). |
| **P1 (Security)** | `openface v0.4.3` `GHSA-cwwp-h393-7c44` (`pkg/p2p/engine.go:370`) | Root `.torrent` `nodes` field is not explicitly stripped before handing metainfo to `librqbit` (`transport.rs`). While Cloak restricts tracker/peer IPs, stripping `nodes` prevents rogue mirror-injected bootstrap DHT targets. | Strip top-level `b"nodes"` when sanitizing verified `.torrent` metainfo before `librqbit` session start in `bencode.rs` / `transport.rs` (`~+25` prod LOC). |
| **P2 (Secret Safety)** | `pirateface_cli v0.3.1` `#413` (`src/pirateface/_internal/skip.py`, Packing Standard v1.0) | When packing user-owned local directories for ModelTorrent sharing (`openface.rs:2036`), Cloak's `should_exclude_from_pack` matches OpenFace (`v0.4.3`) but does not refuse private key / secret artifacts (`id_rsa`, `*.pem`, `*.key`, `__pycache__/`). | Keep OpenFace wire-compat unit test intact while adding a fail-closed secret-file check (`id_rsa`, `*.pem`, `*.key`, `.env`) in `pack_local_model_dir` so users never accidentally publish private keys into a public torrent. |
| **P2 (API Efficiency)** | `openface` `267d4076` (`cmd/openface-api/endangered.go`) | OpenFace now exposes a pre-gzipped, 2 MiB-capped `/api/v1/swarm/endangered?slim=1` endpoint designed for endangered-model rescue feeds. | Optional fast path for the Endangered `<3` rescue shortcut while preserving snapshot offline fallback. |

## 3. High-Value Wave C Product Fast-Follows (Post-Stable)

1. **Verified Native File Previewer (`v0.4.3` `/api/v1/preview/{type}/{repo}?path=...`):** Let users inspect a model's `README.md` or flagged `.py` files inside Cloak before downloading, verifying every byte's SHA-256 locally against the Ed25519-signed manifest (512 KiB cap, zero remote rendering, plain text).
2. **Serverless Discovery Fallbacks (`v0.3.6` BEP-44 DHT + `v0.4.3` Nostr NIP-35 `kind:2003`):** Dual-crypto fail-closed resolution (`BEP-44` ~140 B Ed25519 mutable DHT items + optional Nostr NIP-35 embedding the same `openface_witness` Ed25519 proof) behind the existing confined transport seam, zero central mirror required.
3. **Dedupe / Storage Reclaim (`v0.4.1`/`v0.4.2` `openface dedupe`):** Opt-in 4 KiB head+tail pre-hashed CoW deduplication across Cloak bundles and external local AI caches (strictly preserving D10 independent-inode safety on APFS/Btrfs/XFS).
