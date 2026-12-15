//! Sprint 3 serverless OpenFace `v0.4.3` discovery verifiers:
//! 1. **BEP-44 Signed DHT Pointers** (`openface/pkg/dhtkeep/dhtkeep.go`) — canonical salt derivation,
//!    strict Ed25519 pubkey & `R` point validation (defeating `ring 0.17.14` torsion acceptance),
//!    `+24h` clock-skew guard, and bencoded payload decoding (`i1`, `i2`, `r`, `sc`, `sz`, `ts`, `v`).
//! 2. **Nostr NIP-35 `kind:2003` Dual-Crypto Trust Bridge** (`openface/pkg/syndicate/nostr.go`) —
//!    verifies canonical NIP-01 event ID AND verifies the embedded `["openface_witness", pubkey, base64(bep44)]`
//!    Ed25519 witness proof against OpenFace's pinned witness keys with zero Nostr key trust required.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use chrono::Utc;
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::openface::{
    OFFICIAL_OPENFACE_WITNESS_KEYS, OpenFaceError, is_canonical_ed25519_point,
    parse_canonical_ed25519_pubkey,
};

pub const BEP44_MAX_VALUE_BYTES: usize = 1_000;
pub const BEP44_MAX_FUTURE_SKEW_SECS: i64 = 24 * 3600;
pub const NOSTR_KIND_TORRENT: u64 = 2003;
pub const MAX_WITNESS_TAG_B64_BYTES: usize = 8 * 1024;
pub const SEC_FLAG_PICKLE: u64 = 1 << 0;
pub const SEC_FLAG_PYTHON: u64 = 1 << 1;

/// Raw BEP-44 record JSON matching `openface/pkg/dhtkeep/dhtkeep.go::Record`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bep44Record {
    pub k: String,
    pub salt: String,
    pub seq: i64,
    pub sig: String,
    pub v_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedBep44Pointer {
    pub pubkey_hex: String,
    pub trusted_official_witness: bool,
    pub salt_hex: String,
    pub seq: i64,
    pub infohash_v1: String,
    pub infohash_v2: String,
    pub revision: String,
    pub size_bytes: u64,
    pub timestamp_unix: i64,
    pub version: u64,
    pub has_pickle_files: bool,
    pub has_python_code: bool,
    pub magnet_uri: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NostrEventRaw {
    pub id: String,
    pub pubkey: String,
    pub created_at: i64,
    pub kind: u64,
    pub tags: Vec<Vec<String>>,
    pub content: String,
    #[serde(default)]
    pub sig: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedNostrTorrentEvent {
    pub event_id: String,
    pub nostr_pubkey: String,
    pub created_at: i64,
    pub repo_type: String,
    pub repo_id: String,
    pub subset: String,
    pub revision: String,
    pub title: Option<String>,
    pub trackers: Vec<String>,
    pub witness_pointer: VerifiedBep44Pointer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum VerifiedServerlessPointer {
    Bep44(VerifiedBep44Pointer),
    NostrNip35(VerifiedNostrTorrentEvent),
}

/// Computes OpenFace `v0.4.3` `SaltForRepo(repoType, repoID, subset)`:
/// `"of1:" || sha256("openface-bep44-v1:" || canonical_key)[..20]` (exact 24 bytes).
pub fn bep44_salt_for_repo(repo_type: &str, repo_id: &str, subset: &str) -> [u8; 24] {
    let rt = match repo_type.trim().to_ascii_lowercase().as_str() {
        "dataset" => "dataset",
        _ => "model",
    };
    let mut canonical = format!("{rt}:{}", repo_id.trim().to_ascii_lowercase());
    let sub = subset.trim().to_ascii_lowercase();
    if !sub.is_empty() {
        canonical.push_str("::");
        canonical.push_str(&sub);
    }
    let mut hasher = Sha256::new();
    hasher.update(b"openface-bep44-v1:");
    hasher.update(canonical.as_bytes());
    let digest = hasher.finalize();
    let mut out = [0u8; 24];
    out[..4].copy_from_slice(b"of1:");
    out[4..24].copy_from_slice(&digest[..20]);
    out
}

/// Constructs the exact BEP-44 signing buffer:
/// `4:salt<salt_len>:<salt_bytes>3:seqi<seq>e1:v<raw_v>`
pub fn bep44_signing_buffer(salt: &[u8], seq: i64, raw_v: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(salt.len() + raw_v.len() + 48);
    if !salt.is_empty() {
        buf.extend_from_slice(b"4:salt");
        buf.extend_from_slice(salt.len().to_string().as_bytes());
        buf.push(b':');
        buf.extend_from_slice(salt);
    }
    buf.extend_from_slice(b"3:seqi");
    buf.extend_from_slice(seq.to_string().as_bytes());
    buf.extend_from_slice(b"e1:v");
    buf.extend_from_slice(raw_v);
    buf
}

fn parse_bencode_payload_dict(raw: &[u8]) -> Result<Bep44DecodedPayload, OpenFaceError> {
    if raw.len() < 2 || raw[0] != b'd' || raw[raw.len() - 1] != b'e' {
        return Err(OpenFaceError::VerificationFailed(
            "BEP-44 value must be a bencoded dictionary".into(),
        ));
    }
    let mut pos = 1usize;
    let end = raw.len() - 1;
    let mut prev_key: Option<Vec<u8>> = None;
    let mut out = Bep44DecodedPayload::default();

    while pos < end {
        let key = read_benc_bytes(raw, &mut pos, end)?;
        if let Some(prev) = &prev_key
            && key.as_slice() <= prev.as_slice()
        {
            return Err(OpenFaceError::VerificationFailed(
                "BEP-44 payload dict keys not strictly sorted".into(),
            ));
        }
        prev_key = Some(key.clone());
        match key.as_slice() {
            b"i1" => out.i1 = bytes_to_utf8(read_benc_bytes(raw, &mut pos, end)?)?,
            b"i2" => out.i2 = bytes_to_utf8(read_benc_bytes(raw, &mut pos, end)?)?,
            b"r" => out.r = bytes_to_utf8(read_benc_bytes(raw, &mut pos, end)?)?,
            b"sc" => out.sc = read_benc_u64(raw, &mut pos, end)?,
            b"sz" => out.sz = read_benc_u64(raw, &mut pos, end)?,
            b"ts" => out.ts = read_benc_i64(raw, &mut pos, end)?,
            b"v" => out.v = read_benc_u64(raw, &mut pos, end)?,
            _ => skip_benc_value(raw, &mut pos, end, 0)?,
        }
    }
    if pos != end {
        return Err(OpenFaceError::VerificationFailed(
            "trailing bytes in BEP-44 payload".into(),
        ));
    }
    Ok(out)
}

#[derive(Default)]
struct Bep44DecodedPayload {
    i1: String,
    i2: String,
    r: String,
    sc: u64,
    sz: u64,
    ts: i64,
    v: u64,
}

fn bytes_to_utf8(b: Vec<u8>) -> Result<String, OpenFaceError> {
    String::from_utf8(b)
        .map_err(|_| OpenFaceError::VerificationFailed("non-UTF8 field in BEP-44 payload".into()))
}

fn read_benc_bytes(raw: &[u8], pos: &mut usize, end: usize) -> Result<Vec<u8>, OpenFaceError> {
    let colon = raw[*pos..end]
        .iter()
        .position(|&b| b == b':')
        .ok_or_else(|| {
            OpenFaceError::VerificationFailed("malformed bencode string length".into())
        })?;
    let len_bytes = &raw[*pos..*pos + colon];
    if len_bytes.is_empty()
        || !len_bytes.iter().all(|b| b.is_ascii_digit())
        || (len_bytes.len() > 1 && len_bytes[0] == b'0')
    {
        return Err(OpenFaceError::VerificationFailed(
            "non-canonical bencode string length".into(),
        ));
    }
    let len_str = std::str::from_utf8(len_bytes)
        .map_err(|_| OpenFaceError::VerificationFailed("non-ASCII bencode string length".into()))?;
    let len: usize = len_str
        .parse()
        .map_err(|_| OpenFaceError::VerificationFailed("invalid bencode string length".into()))?;
    *pos += colon + 1;
    if *pos + len > end {
        return Err(OpenFaceError::VerificationFailed(
            "truncated bencode byte string".into(),
        ));
    }
    let slice = raw[*pos..*pos + len].to_vec();
    *pos += len;
    Ok(slice)
}

fn read_benc_i64(raw: &[u8], pos: &mut usize, end: usize) -> Result<i64, OpenFaceError> {
    if *pos >= end || raw[*pos] != b'i' {
        return Err(OpenFaceError::VerificationFailed(
            "expected bencode integer".into(),
        ));
    }
    *pos += 1;
    let e_rel = raw[*pos..end]
        .iter()
        .position(|&b| b == b'e')
        .ok_or_else(|| OpenFaceError::VerificationFailed("unterminated bencode integer".into()))?;
    let num_bytes = &raw[*pos..*pos + e_rel];
    if num_bytes.is_empty() {
        return Err(OpenFaceError::VerificationFailed(
            "empty bencode integer".into(),
        ));
    }
    let digits = if num_bytes[0] == b'-' {
        &num_bytes[1..]
    } else {
        num_bytes
    };
    if digits.is_empty()
        || !digits.iter().all(|b| b.is_ascii_digit())
        || (num_bytes == b"-0")
        || (digits.len() > 1 && digits[0] == b'0')
    {
        return Err(OpenFaceError::VerificationFailed(
            "non-canonical bencode integer".into(),
        ));
    }
    let num_str = std::str::from_utf8(num_bytes)
        .map_err(|_| OpenFaceError::VerificationFailed("non-ASCII bencode integer".into()))?;
    let val: i64 = num_str
        .parse()
        .map_err(|_| OpenFaceError::VerificationFailed("invalid bencode integer".into()))?;
    *pos += e_rel + 1;
    Ok(val)
}

fn read_benc_u64(raw: &[u8], pos: &mut usize, end: usize) -> Result<u64, OpenFaceError> {
    let v = read_benc_i64(raw, pos, end)?;
    u64::try_from(v)
        .map_err(|_| OpenFaceError::VerificationFailed("negative unsigned bencode field".into()))
}

const MAX_BENC_DEPTH: usize = 16;

fn skip_benc_value(
    raw: &[u8],
    pos: &mut usize,
    end: usize,
    depth: usize,
) -> Result<(), OpenFaceError> {
    if depth >= MAX_BENC_DEPTH {
        return Err(OpenFaceError::VerificationFailed(
            "BEP-44 bencode nesting depth exceeded".into(),
        ));
    }
    if *pos >= end {
        return Err(OpenFaceError::VerificationFailed(
            "unexpected EOF in bencode".into(),
        ));
    }
    match raw[*pos] {
        b'i' => {
            let _ = read_benc_i64(raw, pos, end)?;
            Ok(())
        }
        b'l' => {
            *pos += 1;
            while *pos < end && raw[*pos] != b'e' {
                skip_benc_value(raw, pos, end, depth + 1)?;
            }
            if *pos >= end {
                return Err(OpenFaceError::VerificationFailed(
                    "unterminated bencode list".into(),
                ));
            }
            *pos += 1;
            Ok(())
        }
        b'd' => {
            *pos += 1;
            let mut prev_k: Option<Vec<u8>> = None;
            while *pos < end && raw[*pos] != b'e' {
                let k = read_benc_bytes(raw, pos, end)?;
                if let Some(prev) = &prev_k
                    && k.as_slice() <= prev.as_slice()
                {
                    return Err(OpenFaceError::VerificationFailed(
                        "nested bencode dict keys not sorted".into(),
                    ));
                }
                prev_k = Some(k);
                skip_benc_value(raw, pos, end, depth + 1)?;
            }
            if *pos >= end {
                return Err(OpenFaceError::VerificationFailed(
                    "unterminated bencode dict".into(),
                ));
            }
            *pos += 1;
            Ok(())
        }
        b'0'..=b'9' => {
            let _ = read_benc_bytes(raw, pos, end)?;
            Ok(())
        }
        _ => Err(OpenFaceError::VerificationFailed(
            "unknown bencode token".into(),
        )),
    }
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Cryptographically verifies a BEP-44 signed DHT pointer against canonical Ed25519 encoding
/// rules (rejecting non-canonical `y >= p` and all 8 `E[8]` small-order torsion points on both
/// `k` and signature `R`), `+24h` clock-skew bounds, and optional expected repo salt.
pub fn verify_bep44_record(
    rec: &Bep44Record,
    expected_repo: Option<(&str, &str, &str)>,
    approved_keys: &[&str],
    now_unix: i64,
) -> Result<VerifiedBep44Pointer, OpenFaceError> {
    if rec.seq <= 0 || rec.seq > now_unix.saturating_add(BEP44_MAX_FUTURE_SKEW_SECS) {
        return Err(OpenFaceError::VerificationFailed(format!(
            "BEP-44 sequence {} is invalid or >24h in the future",
            rec.seq
        )));
    }
    let pub_bytes = parse_canonical_ed25519_pubkey(&rec.k).ok_or_else(|| {
        OpenFaceError::VerificationFailed(
            "BEP-44 public key is non-canonical, small-order, or invalid".into(),
        )
    })?;
    let sig_bytes = hex::decode(rec.sig.trim()).map_err(|_| {
        OpenFaceError::VerificationFailed("BEP-44 signature is not valid hex".into())
    })?;
    if sig_bytes.len() != 64 || !is_canonical_ed25519_point(&sig_bytes[..32]) {
        return Err(OpenFaceError::VerificationFailed(
            "BEP-44 Ed25519 signature has invalid length or non-canonical R point".into(),
        ));
    }
    let salt_bytes = hex::decode(rec.salt.trim())
        .map_err(|_| OpenFaceError::VerificationFailed("BEP-44 salt is not valid hex".into()))?;
    if salt_bytes.len() > 64 {
        return Err(OpenFaceError::VerificationFailed(
            "BEP-44 salt exceeds 64-byte limit".into(),
        ));
    }
    if let Some((rt, repo_id, subset)) = expected_repo {
        let want = bep44_salt_for_repo(rt, repo_id, subset);
        if salt_bytes.as_slice() != want.as_slice() {
            return Err(OpenFaceError::VerificationFailed(
                "BEP-44 salt does not match expected repository identity".into(),
            ));
        }
    }
    let raw_v = hex::decode(rec.v_hex.trim())
        .map_err(|_| OpenFaceError::VerificationFailed("BEP-44 v_hex is not valid hex".into()))?;
    if raw_v.is_empty() || raw_v.len() > BEP44_MAX_VALUE_BYTES {
        return Err(OpenFaceError::VerificationFailed(format!(
            "BEP-44 value length {} outside 1..={BEP44_MAX_VALUE_BYTES} bytes",
            raw_v.len()
        )));
    }

    let sign_buf = bep44_signing_buffer(&salt_bytes, rec.seq, &raw_v);
    let verifier = UnparsedPublicKey::new(&ED25519, &pub_bytes);
    verifier.verify(&sign_buf, &sig_bytes).map_err(|_| {
        OpenFaceError::VerificationFailed("BEP-44 Ed25519 signature verification failed".into())
    })?;

    let payload = parse_bencode_payload_dict(&raw_v)?;
    if payload.v != 1 {
        return Err(OpenFaceError::VerificationFailed(format!(
            "unsupported BEP-44 payload version {}",
            payload.v
        )));
    }
    if !is_hex(&payload.i1, 40) || !is_hex(&payload.i2, 64) {
        return Err(OpenFaceError::VerificationFailed(
            "BEP-44 payload missing valid 40-hex i1 or 64-hex i2 infohash".into(),
        ));
    }
    if !payload.r.is_empty() && !is_hex(&payload.r, 40) {
        return Err(OpenFaceError::VerificationFailed(
            "BEP-44 payload revision must be a 40-hex commit SHA".into(),
        ));
    }
    if payload.ts < 0 || payload.ts > now_unix.saturating_add(BEP44_MAX_FUTURE_SKEW_SECS) {
        return Err(OpenFaceError::VerificationFailed(
            "BEP-44 payload timestamp is negative or >24h in the future".into(),
        ));
    }
    let pk_hex = hex::encode(pub_bytes);
    let trusted_official_witness = approved_keys
        .iter()
        .filter_map(|k| parse_canonical_ed25519_pubkey(k))
        .any(|k| k == pub_bytes);
    let i1_lower = payload.i1.to_ascii_lowercase();
    let i2_lower = payload.i2.to_ascii_lowercase();
    let magnet_uri = format!("magnet:?xt=urn:btih:{i1_lower}&xt=urn:btmh:1220{i2_lower}");
    Ok(VerifiedBep44Pointer {
        pubkey_hex: pk_hex,
        trusted_official_witness,
        salt_hex: hex::encode(salt_bytes),
        seq: rec.seq,
        infohash_v1: i1_lower,
        infohash_v2: i2_lower,
        revision: payload.r.to_ascii_lowercase(),
        size_bytes: payload.sz,
        timestamp_unix: payload.ts,
        version: payload.v,
        has_pickle_files: (payload.sc & SEC_FLAG_PICKLE) != 0,
        has_python_code: (payload.sc & SEC_FLAG_PYTHON) != 0,
        magnet_uri,
    })
}

/// Computes canonical NIP-01 event ID: `sha256([0,"<pubkey>",<created_at>,<kind>,<tags>,<content>])`.
pub fn compute_nostr_event_id(ev: &NostrEventRaw) -> Result<String, OpenFaceError> {
    let canonical = serde_json::to_string(&(
        0u8,
        &ev.pubkey,
        ev.created_at,
        ev.kind,
        &ev.tags,
        &ev.content,
    ))
    .map_err(|e| OpenFaceError::InvalidPayload(e.to_string()))?;
    Ok(hex::encode(Sha256::digest(canonical.as_bytes())))
}

/// Verifies an OpenFace `v0.4.3` Nostr NIP-35 `kind:2003` torrent event via its Dual-Crypto
/// Trust Bridge: validates canonical NIP-01 event ID, extracts the embedded `openface_witness`
/// BEP-44 record, cryptographically verifies its Ed25519 signature + official witness key status,
/// and cross-checks `openface_repo`, `x` (v1), `i` (btmh:1220 v2), and salt consistency.
pub fn verify_nostr_nip35_event(
    raw_json: &str,
    approved_keys: &[&str],
    now_unix: i64,
) -> Result<VerifiedNostrTorrentEvent, OpenFaceError> {
    let ev: NostrEventRaw = serde_json::from_str(raw_json)
        .map_err(|e| OpenFaceError::InvalidPayload(format!("invalid Nostr event JSON: {e}")))?;
    if ev.kind != NOSTR_KIND_TORRENT {
        return Err(OpenFaceError::VerificationFailed(format!(
            "expected Nostr NIP-35 kind {NOSTR_KIND_TORRENT}, got {}",
            ev.kind
        )));
    }
    if !is_hex(&ev.pubkey, 64) || !is_hex(&ev.id, 64) {
        return Err(OpenFaceError::VerificationFailed(
            "Nostr event has invalid pubkey or id".into(),
        ));
    }
    let expected_id = compute_nostr_event_id(&ev)?;
    if !expected_id.eq_ignore_ascii_case(&ev.id) {
        return Err(OpenFaceError::VerificationFailed(format!(
            "Nostr NIP-01 event id mismatch (computed {expected_id}, got {})",
            ev.id
        )));
    }

    let mut repo_tag: Option<(String, String, String, String)> = None;
    let mut tag_v1: Option<String> = None;
    let mut tag_v2: Option<String> = None;
    let mut title: Option<String> = None;
    let mut trackers: Vec<String> = Vec::new();
    let mut witness_tag: Option<(String, String)> = None;

    for tag in &ev.tags {
        let Some(k) = tag.first().map(String::as_str) else {
            continue;
        };
        match k {
            "openface_repo" if tag.len() >= 5 => {
                repo_tag = Some((
                    tag[1].clone(),
                    tag[2].clone(),
                    tag[3].clone(),
                    tag[4].clone(),
                ));
            }
            "x" if tag.len() >= 2 => tag_v1 = Some(tag[1].trim().to_ascii_lowercase()),
            "i" if tag.len() >= 2 => {
                if let Some(hex_v2) = tag[1].trim().strip_prefix("btmh:1220") {
                    tag_v2 = Some(hex_v2.to_ascii_lowercase());
                }
            }
            "title" if tag.len() >= 2 => title = Some(tag[1].clone()),
            "tracker" if tag.len() >= 2 => trackers.push(tag[1].clone()),
            "openface_witness" if tag.len() >= 3 => {
                witness_tag = Some((
                    tag[1].trim().to_ascii_lowercase(),
                    tag[2].trim().to_string(),
                ));
            }
            _ => {}
        }
    }

    let (repo_type, repo_id, subset, revision) = repo_tag.ok_or_else(|| {
        OpenFaceError::VerificationFailed(
            "Nostr NIP-35 event missing required openface_repo tag".into(),
        )
    })?;
    let (witness_pk, witness_b64) = witness_tag.ok_or_else(|| {
        OpenFaceError::VerificationFailed(
            "Nostr NIP-35 event lacks openface_witness Dual-Crypto Trust Bridge tag".into(),
        )
    })?;
    if witness_b64.len() > MAX_WITNESS_TAG_B64_BYTES {
        return Err(OpenFaceError::VerificationFailed(
            "openface_witness payload exceeds 8 KiB limit".into(),
        ));
    }
    let decoded = BASE64_STD.decode(witness_b64.as_bytes()).map_err(|_| {
        OpenFaceError::VerificationFailed("openface_witness base64 decode failed".into())
    })?;
    let bep44: Bep44Record = serde_json::from_slice(&decoded).map_err(|e| {
        OpenFaceError::VerificationFailed(format!("embedded BEP-44 record invalid: {e}"))
    })?;
    if !bep44.k.trim().eq_ignore_ascii_case(&witness_pk) {
        return Err(OpenFaceError::VerificationFailed(
            "openface_witness tag pubkey disagrees with embedded BEP-44 key".into(),
        ));
    }

    let pointer = verify_bep44_record(
        &bep44,
        Some((&repo_type, &repo_id, &subset)),
        approved_keys,
        now_unix,
    )?;
    if let Some(v1) = &tag_v1
        && !v1.eq_ignore_ascii_case(&pointer.infohash_v1)
    {
        return Err(OpenFaceError::VerificationFailed(
            "Nostr x tag infohash_v1 disagrees with signed BEP-44 witness payload".into(),
        ));
    }
    if let Some(v2) = &tag_v2
        && !v2.eq_ignore_ascii_case(&pointer.infohash_v2)
    {
        return Err(OpenFaceError::VerificationFailed(
            "Nostr i tag btmh:1220 infohash_v2 disagrees with signed BEP-44 witness payload".into(),
        ));
    }
    if !pointer.revision.is_empty() && !revision.eq_ignore_ascii_case(&pointer.revision) {
        return Err(OpenFaceError::VerificationFailed(
            "Nostr openface_repo revision disagrees with signed BEP-44 witness payload".into(),
        ));
    }

    Ok(VerifiedNostrTorrentEvent {
        event_id: ev.id.to_ascii_lowercase(),
        nostr_pubkey: ev.pubkey.to_ascii_lowercase(),
        created_at: ev.created_at,
        repo_type,
        repo_id,
        subset,
        revision: revision.to_ascii_lowercase(),
        title,
        trackers,
        witness_pointer: pointer,
    })
}

/// Auto-detects and verifies either a BEP-44 signed DHT JSON record OR a Nostr NIP-35
/// `kind:2003` event JSON against OpenFace's pinned official Ed25519 witness keys.
pub fn verify_serverless_pointer_json(
    raw_json: &str,
    expected_repo: Option<(&str, &str, &str)>,
) -> Result<VerifiedServerlessPointer, OpenFaceError> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() || trimmed.len() > 64 * 1024 {
        return Err(OpenFaceError::InvalidPayload(
            "Provide a BEP-44 JSON record or Nostr NIP-35 kind:2003 event JSON (max 64 KiB)."
                .into(),
        ));
    }
    let val: serde_json::Value = serde_json::from_str(trimmed)
        .map_err(|e| OpenFaceError::InvalidPayload(format!("Invalid JSON: {e}")))?;
    let now_unix = Utc::now().timestamp();
    if val.get("kind").and_then(serde_json::Value::as_u64) == Some(NOSTR_KIND_TORRENT) {
        let ev = verify_nostr_nip35_event(trimmed, OFFICIAL_OPENFACE_WITNESS_KEYS, now_unix)?;
        Ok(VerifiedServerlessPointer::NostrNip35(ev))
    } else if val.get("v_hex").is_some() && val.get("k").is_some() {
        let rec: Bep44Record = serde_json::from_value(val)
            .map_err(|e| OpenFaceError::InvalidPayload(format!("Invalid BEP-44 record: {e}")))?;
        let ptr = verify_bep44_record(
            &rec,
            expected_repo,
            OFFICIAL_OPENFACE_WITNESS_KEYS,
            now_unix,
        )?;
        Ok(VerifiedServerlessPointer::Bep44(ptr))
    } else {
        Err(OpenFaceError::InvalidPayload(
            "Unrecognized payload: expected a BEP-44 record ({k, salt, seq, sig, v_hex}) or Nostr NIP-35 event (kind: 2003).".into(),
        ))
    }
}
