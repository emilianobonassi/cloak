//! Dev-preview Tacit V2 STARFISH archive verifier, mainnet registry, and Door review checklists.
//!
//! Strictly compile-time gated (`#[cfg(feature = "dev-private-funds")]`), zero-network,
//! Rust 1.85 MSRV-safe, and honest about unverified ZK proof legs (`docs/QUANTUM-STATUS.md`).

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MAX_ARCHIVE_BYTES: usize = 1_048_576;
pub const STARFISH_MAINNET_LANDER: &str = "0x0000000000000c9e1d42cbd694a1dd3715e22d83";
pub const STARFISH_MAINNET_RELATION: &str =
    "0x43f9d81777712d01fb2f81e718e7633476c3de291f1c563e112e8bd23907519d";
pub const STARFISH_EXAMPLE_LANDER: &str = "0x0000000000000000000000000000007ac17b10c5";
pub const QUANTUM_STATUS_NOTICE: &str = "V2 block proofs on the Ziren leg are hash-based, with no known quantum attack. Their parameters are chosen for a stated target under named assumptions, and a complete quantum security proof does not exist yet. Note memos are hybrid ML-KEM-768 and secp256k1, so reading one takes breaking both.";
const ASSETS: [&str; 4] = ["ETH", "TAC", "DAI", "wstETH"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StarfishMove {
    pub block: usize,
    pub position: usize,
    pub bookmark: String,
    pub destination: String,
    pub totals: BTreeMap<String, String>,
    pub item: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StarfishArchiveReport {
    pub example: bool,
    pub chain_id: u64,
    pub block_count: usize,
    pub moves: Vec<StarfishMove>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TacitContractEntry {
    pub label: String,
    pub address: String,
    pub category: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TacitRegistrySnapshot {
    pub quantum_status_notice: String,
    pub ceremony_transport_disclosure: String,
    pub contracts: Vec<TacitContractEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawArchive {
    chain_id: u64,
    lander: String,
    genesis: String,
    count: usize,
    relation: String,
    blocks: Vec<RawBlock>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawBlock {
    public_values: String,
    state: String,
    migrations: String,
    migration_totals: String,
}

pub fn has_forbidden_control_or_bidi(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
            || (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    })
}

fn is_lower_hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn digest_v2_list(hex_str: &str, tag: u8, item_size: usize) -> Option<String> {
    let payload = hex_str.strip_prefix("0x")?;
    if !is_lower_hex(payload) || payload.len() % (item_size * 2) != 0 {
        return None;
    }
    let raw = hex::decode(payload).ok()?;
    let mut hasher = Sha256::new();
    hasher.update(b"tacit-v2-list");
    hasher.update([tag]);
    hasher.update(((raw.len() / item_size) as u64).to_be_bytes());
    hasher.update(&raw);
    Some(hex::encode(hasher.finalize()))
}

/// Verifies a public STARFISH V2 migration archive offline (SHA-256 `tacit-v2-list`,
/// contiguous state chain, strictly ordered `u128` totals, and unique ordered move records).
/// Does NOT verify SP1 or Ziren ZK proofs.
pub fn verify_archive(raw_json: &str) -> Result<StarfishArchiveReport, String> {
    if raw_json.len() > MAX_ARCHIVE_BYTES {
        return Err("Use a complete public STARFISH archive from genesis, up to 1 MiB.".into());
    }
    let trimmed = raw_json.trim();
    if trimmed.is_empty() || has_forbidden_control_or_bidi(trimmed) {
        return Err(
            "Archive input is empty or contains disallowed control/bidi characters.".into(),
        );
    }
    let archive: RawArchive = serde_json::from_str(trimmed)
        .map_err(|_| "Archive JSON is malformed or missing required fields.".to_string())?;
    let lander = archive.lander.trim().to_ascii_lowercase();
    let genesis = archive.genesis.trim().to_ascii_lowercase();
    let relation = archive.relation.trim().to_ascii_lowercase();
    let example = archive.chain_id == 31337 && lander == STARFISH_EXAMPLE_LANDER;
    if !(example || (archive.chain_id == 1 && lander == STARFISH_MAINNET_LANDER))
        || archive.count == 0
        || archive.count != archive.blocks.len()
        || !(example || relation == STARFISH_MAINNET_RELATION)
        || genesis.len() != 66
        || !genesis.strip_prefix("0x").is_some_and(is_lower_hex)
    {
        return Err("Use a complete public STARFISH archive from genesis, up to 1 MiB.".into());
    }

    let mut previous = genesis;
    let mut seen_states = HashSet::from([previous.clone()]);
    let mut moves = Vec::new();

    for (idx, block) in archive.blocks.iter().enumerate() {
        let pv = block.public_values.trim();
        let pv_hex = pv
            .strip_prefix("0x")
            .ok_or("Inconsistent block publicValues.")?;
        if pv_hex.len() != 1152 || !is_lower_hex(pv_hex) {
            return Err("Inconsistent block publicValues.".into());
        }
        let word = |i: usize| &pv_hex[i * 64..(i + 1) * 64];
        let state = block.state.trim();
        let mig_digest = digest_v2_list(block.migrations.trim(), 6, 52)
            .ok_or("Inconsistent migrations list.")?;
        let tot_digest = digest_v2_list(block.migration_totals.trim(), 7, 96)
            .ok_or("Inconsistent migrationTotals list.")?;
        if previous != format!("0x{}", word(0))
            || state != format!("0x{}", word(1))
            || !seen_states.insert(state.to_string())
            || relation != format!("0x{}", word(9))
            || mig_digest != word(15)
            || tot_digest != word(16)
        {
            return Err("Archive state chain or list digests do not match.".into());
        }

        let mut totals: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut last_key = "";
        let rows = block
            .migration_totals
            .trim()
            .strip_prefix("0x")
            .unwrap_or("");
        for chunk in rows.as_bytes().as_chunks::<192>().0 {
            let row = std::str::from_utf8(chunk).map_err(|_| "Inconsistent totals row.")?;
            let key = &row[..128];
            let to = format!("0x{}", &row[24..64]);
            if key <= last_key
                || to == "0x0000000000000000000000000000000000000000"
                || !row[..24].bytes().all(|b| b == b'0')
            {
                return Err("Archive migration totals ordering or destination is invalid.".into());
            }
            let asset_id = u64::from_str_radix(&row[64..128], 16)
                .map_err(|_| "Invalid asset ID in migration totals.")?;
            let units = u128::from_str_radix(&row[128..192], 16)
                .map_err(|_| "Invalid u128 units in migration totals.")?;
            if !(1..=4).contains(&asset_id) || units == 0 {
                return Err("Unsupported asset ID or zero migration total.".into());
            }
            last_key = key;
            totals
                .entry(to)
                .or_default()
                .insert(ASSETS[(asset_id - 1) as usize].into(), units.to_string());
        }

        let mut remaining_dests: HashSet<String> = totals.keys().cloned().collect();
        let mut last_move = "";
        let items = block.migrations.trim().strip_prefix("0x").unwrap_or("");
        for (pos, chunk) in items.as_bytes().as_chunks::<104>().0.iter().enumerate() {
            let rec = std::str::from_utf8(chunk).map_err(|_| "Inconsistent migration item.")?;
            if !last_move.is_empty() && rec <= last_move {
                return Err("Migration items must be strictly ordered and unique.".into());
            }
            let dest = format!("0x{}", &rec[..40]);
            let Some(amounts) = totals.get(&dest) else {
                return Err("Migration item references unknown destination total.".into());
            };
            remaining_dests.remove(&dest);
            last_move = rec;
            moves.push(StarfishMove {
                block: idx + 1,
                position: pos,
                bookmark: format!(
                    "STARFISH V2 | {} | {} | {} | {} | 0x{} | 0x{}",
                    archive.chain_id,
                    idx + 1,
                    pos,
                    state,
                    word(15),
                    word(16)
                ),
                destination: dest,
                totals: amounts.clone(),
                item: format!("0x{}", &rec[40..104]),
            });
        }
        if !remaining_dests.is_empty() {
            return Err("Migration totals contain destinations with no move records.".into());
        }
        previous = state.to_string();
    }

    Ok(StarfishArchiveReport {
        example,
        chain_id: archive.chain_id,
        block_count: archive.blocks.len(),
        moves,
    })
}

pub fn review_checklist(path: &str) -> Result<(&'static str, &'static str), String> {
    match path.trim() {
        "Pay" => Ok((
            "Tacit · Pay review",
            "Open Private → Tacit → Pay & PQ. Enter amount locally, review the unverified draft line, and verify deposit, sweep, and pool credit separately.",
        )),
        "STARFISH" | "Starfish" => Ok((
            "Tacit · Starfish V2 review",
            "Open Private → Tacit → Starfish. Verify any public migration archive before reviewing successor notes. Do not retry an uncertain move.",
        )),
        "Prove" => Ok((
            "Tacit · Swarm Node review",
            "Open Private → Tacit → Swarm Node. Verify SHA-256 pins before starting tacit-prover or BLS12-381 ceremony, keep ServingQoS active on battery/thermals, and confirm your Cloak payout address.",
        )),
        "PQ" => Ok((
            "Tacit · ERC-8810 PQ recovery review",
            "Open Private → Tacit → Pay & PQ. Verify PQRecoveryRegistry (0x0000000000002128fD14004c9f5EA831e93f2022) without pasting raw 24-word seeds into a browser.",
        )),
        _ => Err("Choose Pay, STARFISH, Prove, or PQ.".into()),
    }
}

const REGISTRY_ROWS: &[(&str, &str, &str, &str)] = &[
    (
        "TacitBlocksV2 (STARFISH Chain)",
        STARFISH_MAINNET_LANDER,
        "STARFISH V2",
        "ETH/TAC/DAI/wstETH pools; 10 bps exit fee; 7d reclaim; 1h force; 30d exodus",
    ),
    (
        "TacitSeatsV2",
        "0x000000000001d9435df37952cec1fa0745303698",
        "STARFISH V2",
        "1,000 TAC/seat staking; 10-min exclusive leader window",
    ),
    (
        "TacitV2Boxes",
        "0x000000000000405778dce503380cfc52cd3b4116",
        "STARFISH V2",
        "Fresh single-use CREATE2 EIP-712 deposit boxes (never reuse)",
    ),
    (
        "TacitV2Zap",
        "0x0000000000002b78a4b9cdfc4578cd47576b6d16",
        "STARFISH V2",
        "Permit2 + 1-tx ETH→wstETH double-yield shield",
    ),
    (
        "ZirenBlockVerifier (Leg 0 Entry)",
        "0x000000000001a487b4bf52ac31f5f678f6375644",
        "STARFISH V2",
        "Hash-based WHIR over KoalaBear + 30-round Poseidon2",
    ),
    (
        "Ziren Verifier",
        "0x00000000000142412d89f92d9bb215f96cf8741d",
        "STARFISH V2",
        "3-tx settlement (~20M gas total)",
    ),
    (
        "SP1BlockVerifier (Leg 1 Entry)",
        "0x0000000000014948b52365a4bf3456aa6cd4a5a1",
        "STARFISH V2",
        "Groth16 BN254 leg; 7-day one-way drop timelock",
    ),
    (
        "SP1 Verifier (Praxis 283)",
        "0x0000000000018f42cc24fb231a34e79ab7a88ff4",
        "STARFISH V2",
        "Keyed by 283-contribution Praxis ceremony",
    ),
    (
        "TacitV2Hasher",
        "0x000000000001ff6d6228b14c7120565e801fbc0e",
        "STARFISH V2",
        "On-chain Poseidon2 for trustless 30-day exodus",
    ),
    (
        "PQRecoveryRegistry (ERC-8810)",
        "0x0000000000002128fD14004c9f5EA831e93f2022",
        "ERC-8810 PQ",
        "ML-DSA-44 backup registry on Ethereum, Base, Arbitrum & OP",
    ),
    (
        "Tacit V1 DeFi Pool",
        "0x000000000Ed1eabD231Be41d93b719056F7febFC",
        "Tacit V1",
        "Confidential V1 pool",
    ),
    (
        "Tacit V1 Pay Pool",
        "0x000000c2A20657CE25f2Ba99737933D031AFBEE9",
        "Tacit V1",
        "Device-proved ETH/token pay pool",
    ),
    (
        "TAC Token",
        "0xA1313eb9f3A445606D9583bcAc3ebeB56a858279",
        "Protocol",
        "Half-price V2 tips, seat staking & governance",
    ),
    (
        "Pay Relay Registry",
        "0x00000000000299F48Fb844626ab96c6A20059a01",
        "Swarm",
        "1,000 TAC staked Pay Relays (7-day unbonding)",
    ),
];

pub fn registry_snapshot() -> TacitRegistrySnapshot {
    TacitRegistrySnapshot {
        quantum_status_notice: QUANTUM_STATUS_NOTICE.into(),
        ceremony_transport_disclosure: "BLS12-381 Phase-1 ceremony streams ~10 GB down / ~10 GB up over raw HTTP IP 136.36.139.116:18518 authenticated by pinned Ed25519 key 109b804e1e20c7800965130016dcb1550e0de087f6e032057ad822588ee621ab. Explicit opt-in required; isolated from wallet traffic.".into(),
        contracts: REGISTRY_ROWS.iter().map(|&(label, address, category, note)| TacitContractEntry {
            label: label.into(), address: address.into(), category: category.into(), note: note.into(),
        }).collect(),
    }
}
