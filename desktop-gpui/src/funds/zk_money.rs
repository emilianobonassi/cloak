//! Reader for public zk.money request links and names only. Claim links
//! contain bearer material and do not enter the request decoder.
use super::{read::amount, *};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use cloak_core::starfish_live::keccak256;
use std::collections::BTreeMap;

const FORMAT: &str = "This isn’t a complete public zk.money request. Use a testnet request or a public handle.";
const TEST_DOMAIN: &str = "oxidestaging.eth";

fn handle(text: &str) -> Read<String> {
    let lower = text.trim().to_ascii_lowercase();
    let name = lower.strip_prefix('@').unwrap_or(&lower);
    let name = name.strip_suffix(".oxidestaging.eth").unwrap_or(name);
    let valid = name.len() <= 31
        && !name.is_empty()
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name.as_bytes().get(2..4) != Some(b"--")
        && name.trim_start_matches('_').bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if valid {
        Ok(format!("{name}.{TEST_DOMAIN}"))
    } else {
        Err("Use a testnet handle of up to 31 letters, digits or hyphens. Only leading underscores are supported.")
    }
}

fn name_hash(name: &str) -> String {
    let mut node = [0_u8; 32];
    for label in name.split('.').rev() {
        node = keccak256(&[node, keccak256(label.as_bytes())].concat());
    }
    format!("0x{}", hex::encode(node))
}

enum Field<'a> {
    Number(u64),
    Text(&'a str),
    Bytes(&'a [u8]),
}

// The link uses one small, flat CBOR map with integer keys. Lengths are
// bounded by the 512-byte request, and every field must decode exactly once.
fn header(data: &mut &[u8]) -> Option<(u8, u64)> {
    let (&tag, rest) = data.split_first()?;
    *data = rest;
    let value = match tag & 31 {
        n @ 0..=23 => u64::from(n),
        n @ 24..=27 => {
            let (bytes, rest) = data.split_at_checked(1 << (n - 24))?;
            *data = rest;
            bytes.iter().fold(0, |v, &b| (v << 8) | u64::from(b))
        }
        _ => return None,
    };
    Some((tag >> 5, value))
}

fn request_map(mut bytes: &[u8]) -> Option<BTreeMap<u64, Field<'_>>> {
    let (5, count) = header(&mut bytes)? else {
        return None;
    };
    let mut fields = BTreeMap::new();
    for _ in 0..count {
        let (0, id @ 1..=13) = header(&mut bytes)? else {
            return None;
        };
        let value = match header(&mut bytes)? {
            (0, n) => Field::Number(n),
            (kind @ (2 | 3), n) => {
                let (part, rest) = bytes.split_at_checked(n.try_into().ok()?)?;
                bytes = rest;
                if kind == 2 { Field::Bytes(part) } else { Field::Text(std::str::from_utf8(part).ok()?) }
            }
            _ => return None,
        };
        if fields.insert(id, value).is_some() {
            return None;
        }
    }
    bytes.is_empty().then_some(fields)
}

pub(super) fn inspect(raw: &str) -> Read<Review> {
    use Field::*;
    let value = raw.trim();
    if !value.contains("://") {
        let name = handle(value)?;
        let mut r = Review::new("aztec", "Testnet handle", "Aztec · Name format");
        r.outcome = Outcome::Snapshot;
        r.line("Normalized name", &name);
        r.line("Name hash", name_hash(&name));
        r.note("No lookup was made. A matching format does not establish registration or ownership.");
        return Ok(r);
    }
    let encoded = value
        .strip_prefix("https://wallet.zk.money/request#")
        .or_else(|| value.strip_prefix("https://zk.money/request#"))
        .filter(|s| s.len() <= 684)
        .ok_or(FORMAT)?;
    let data = URL_SAFE_NO_PAD.decode(encoded).map_err(|_| FORMAT)?;
    if data.len() > 512 {
        return Err(FORMAT);
    }
    let map = request_map(&data).ok_or(FORMAT)?;
    let Some(Number(version @ 1..=3)) = map.get(&1) else {
        return Err("Use a request with an explicit testnet network in format 1, 2 or 3.");
    };
    if !matches!(map.get(&8), Some(Text("testnet"))) {
        return Err("Only Aztec testnet requests can be reviewed here.");
    }
    let Some(Text(tag)) = map.get(&3) else {
        return Err(FORMAT);
    };
    let name = handle(tag)?;
    let request_id = match map.get(&2) {
        Some(Bytes(bytes)) if *version == 3 && bytes.len() == 32 => {
            format!("0x{}", hex::encode(bytes))
        }
        Some(Text(identifier)) if *version < 3 && !identifier.is_empty() && identifier.len() <= 128 => {
            digest(identifier.as_bytes())
        }
        _ => return Err(FORMAT),
    };
    if *version < 3 && map.keys().any(|k| *k > 9) {
        return Err(FORMAT);
    }
    let Some(Bytes(atomic)) = map.get(&4) else {
        return Err(FORMAT);
    };
    if atomic.is_empty() || atomic.len() > 16 {
        return Err(FORMAT);
    }
    let units = atomic.iter().fold(0u128, |v, &b| (v << 8) | u128::from(b));
    let places = match map.get(&9) {
        None => 6,
        Some(Number(n @ 0..=36)) => *n as usize,
        _ => return Err(FORMAT),
    };
    let ticker = match map.get(&5) {
        None => "units",
        Some(Text(s))
            if !s.is_empty()
                && s.len() <= 20
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) =>
        {
            s
        }
        _ => return Err(FORMAT),
    };
    let mut r = Review::new("aztec", "Public payment request", format!("Testnet · Format {version}"));
    r.outcome = Outcome::Snapshot;
    r.line("Requested amount", format!("{} {ticker}", amount(units, places)));
    r.line("Requested by", name);
    r.line(if *version == 3 { "Request ID" } else { "Request ID fingerprint" }, request_id);
    for (k, label, size) in [(10, "Token address", 32), (11, "Requester address", 32), (12, "Resolver address", 20)] {
        if let Some(entry) = map.get(&k) {
            let Bytes(b) = entry else {
                return Err(FORMAT);
            };
            if b.len() != size && !(k == 11 && b.len() == 8) {
                return Err(FORMAT);
            }
            r.line(label, format!("0x{}", hex::encode(b)));
        }
    }
    if let Some(field) = map.get(&7) {
        let Number(ms) = field else {
            return Err(FORMAT);
        };
        let when = DateTime::from_timestamp_millis((*ms).try_into().map_err(|_| FORMAT)?).ok_or(FORMAT)?;
        r.valid_until = Some(when.timestamp());
    }
    if map.contains_key(&6) {
        r.note("A note was present and has been omitted.");
    }
    r.note("The sender and token are unverified. No claim, authorization or payment was created.");
    Ok(r)
}
