//! Dev-preview Tacit V2 STARFISH verification, mainnet contract registry, native `CREATE2`
//! vanity salt kernel, ERC-8810 PQ derivation helpers, and Door review checklists.
//!
//! Strictly compile-time gated (`#[cfg(feature = "dev-private-funds")]`), strictly zero-network,
//! and strictly honest about unverified ZK proof legs (`docs/QUANTUM-STATUS.md`).

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tiny_keccak::{Hasher, Keccak};
use zeroize::Zeroizing;

pub const MAX_ARCHIVE_BYTES: usize = 1_048_576;
pub const MAX_MINE_BATCH: u32 = 500_000;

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
    pub words: Vec<String>,
    pub moves: Vec<StarfishMove>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TacitContractEntry {
    pub id: String,
    pub label: String,
    pub address: String,
    pub category: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TacitRegistrySnapshot {
    pub quantum_status_notice: String,
    pub prover_health_url: String,
    pub ceremony_coordinator_url: String,
    pub ceremony_coordinator_key: String,
    pub ceremony_transport_disclosure: String,
    pub contracts: Vec<TacitContractEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Create2MineResult {
    pub checked: u32,
    pub best_address: Option<String>,
    pub best_salt_hex: Option<String>,
    pub best_zero_bytes: u8,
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
    s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn digest_v2_list(hex_str: &str, tag: u8, item_size: usize) -> Option<String> {
    let payload = hex_str.strip_prefix("0x")?;
    if !is_lower_hex(payload) || payload.len() % (item_size * 2) != 0 {
        return None;
    }
    let raw = hex::decode(payload).ok()?;
    let count = (raw.len() / item_size) as u64;
    let mut hasher = Sha256::new();
    hasher.update(b"tacit-v2-list");
    hasher.update([tag]);
    hasher.update(count.to_be_bytes());
    hasher.update(&raw);
    Some(hex::encode(hasher.finalize()))
}

/// Verifies a public STARFISH V2 migration archive offline (SHA-256 `tacit-v2-list`,
/// contiguous state chain, strictly ordered `u128` totals, and move records).
/// Does NOT verify SP1 or Ziren ZK proofs.
pub fn verify_archive(raw_json: &str) -> Result<StarfishArchiveReport, String> {
    if raw_json.len() > MAX_ARCHIVE_BYTES {
        return Err("Use a complete public STARFISH archive from genesis, up to 1 MiB.".into());
    }
    let trimmed = raw_json.trim();
    if trimmed.is_empty() || has_forbidden_control_or_bidi(trimmed) {
        return Err("Archive input is empty or contains disallowed control/bidi characters.".into());
    }
    let archive: RawArchive = serde_json::from_str(trimmed)
        .map_err(|_| "Archive JSON is malformed or missing required fields.".to_string())?;
    let lander_norm = archive.lander.trim().to_ascii_lowercase();
    let genesis_norm = archive.genesis.trim().to_ascii_lowercase();
    let relation_norm = archive.relation.trim().to_ascii_lowercase();
    let example = archive.chain_id == 31337 && lander_norm == STARFISH_EXAMPLE_LANDER;
    if !(example || (archive.chain_id == 1 && lander_norm == STARFISH_MAINNET_LANDER))
        || archive.count == 0
        || archive.count != archive.blocks.len()
        || !(example || relation_norm == STARFISH_MAINNET_RELATION)
        || genesis_norm.len() != 66
        || !genesis_norm.strip_prefix("0x").is_some_and(is_lower_hex)
    {
        return Err("Use a complete public STARFISH archive from genesis, up to 1 MiB.".into());
    }

    let mut previous = genesis_norm;
    let mut seen_states: HashSet<String> = HashSet::from([previous.clone()]);
    let mut moves = Vec::new();
    let mut words_out = Vec::with_capacity(archive.blocks.len());

    for (idx, block) in archive.blocks.iter().enumerate() {
        let pv = block.public_values.trim();
        let pv_hex = pv.strip_prefix("0x").ok_or("Inconsistent block publicValues.")?;
        if pv_hex.len() != 1152 || !is_lower_hex(pv_hex) {
            return Err("Inconsistent block publicValues.".into());
        }
        let word = |i: usize| &pv_hex[i * 64..(i + 1) * 64];
        let state = block.state.trim();
        let expected_prev = format!("0x{}", word(0));
        let expected_state = format!("0x{}", word(1));
        let expected_rel = format!("0x{}", word(9));
        let mig_digest = digest_v2_list(block.migrations.trim(), 6, 52)
            .ok_or("Inconsistent migrations list.")?;
        let tot_digest = digest_v2_list(block.migration_totals.trim(), 7, 96)
            .ok_or("Inconsistent migrationTotals list.")?;

        if previous != expected_prev
            || state != expected_state
            || !seen_states.insert(state.to_string())
            || relation_norm != expected_rel
            || mig_digest != word(15)
            || tot_digest != word(16)
        {
            return Err("Archive state chain or list digests do not match.".into());
        }

        let mut totals: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut last_key = "";
        let rows = block.migration_totals.trim().strip_prefix("0x").unwrap_or("");
        for chunk in rows.as_bytes().chunks_exact(192) {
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
            if !(1..=4).contains(&asset_id) {
                return Err("Unsupported asset ID in migration totals.".into());
            }
            let units = u128::from_str_radix(&row[128..192], 16)
                .map_err(|_| "Invalid u128 units in migration totals.")?;
            if units == 0 {
                return Err("Zero migration total is invalid.".into());
            }
            last_key = key;
            totals
                .entry(to)
                .or_default()
                .insert(ASSETS[(asset_id - 1) as usize].to_string(), units.to_string());
        }

        let mut remaining_dests: HashSet<String> = totals.keys().cloned().collect();
        let mut last_move = "";
        let items = block.migrations.trim().strip_prefix("0x").unwrap_or("");
        for (pos, chunk) in items.as_bytes().chunks_exact(104).enumerate() {
            let rec = std::str::from_utf8(chunk).map_err(|_| "Inconsistent migration item.")?;
            if rec < last_move {
                return Err("Migration items are out of canonical order.".into());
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
        words_out.push(pv.to_string());
        previous = state.to_string();
    }

    Ok(StarfishArchiveReport {
        example,
        chain_id: archive.chain_id,
        block_count: archive.blocks.len(),
        words: words_out,
        moves,
    })
}

pub fn keccak256(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Keccak::v256();
    hasher.update(bytes);
    let mut out = [0u8; 32];
    hasher.finalize(&mut out);
    out
}

/// Computes EIP-1014 `CREATE2` address: `keccak256(0xff || deployer || salt || init_code_hash)[12..32]`.
pub fn create2_address(deployer: [u8; 20], salt: [u8; 32], init_code_hash: [u8; 32]) -> [u8; 20] {
    let mut preimage = [0u8; 85];
    preimage[0] = 0xff;
    preimage[1..21].copy_from_slice(&deployer);
    preimage[21..53].copy_from_slice(&salt);
    preimage[53..85].copy_from_slice(&init_code_hash);
    let hash = keccak256(&preimage);
    let mut addr = [0u8; 20];
    addr.copy_from_slice(&hash[12..32]);
    addr
}

pub fn leading_zero_bytes(addr: &[u8; 20]) -> u8 {
    addr.iter().take_while(|&&b| b == 0).count() as u8
}

fn parse_fixed_hex<const N: usize>(raw: &str, label: &str) -> Result<[u8; N], String> {
    let s = raw.trim().strip_prefix("0x").or_else(|| raw.trim().strip_prefix("0X")).unwrap_or(raw.trim());
    let decoded = hex::decode(s).map_err(|_| format!("invalid {label} hex"))?;
    decoded.try_into().map_err(|_| format!("{label} must be {N} bytes"))
}

/// Mines a bounded CPU batch of `CREATE2` salts using a 24-byte prefix + 8-byte big-endian nonce.
pub fn mine_create2_batch(
    deployer_hex: &str,
    init_code_hash_hex: &str,
    salt_prefix24_hex: &str,
    start_nonce: u64,
    iterations: u32,
    min_zero_bytes: u8,
) -> Result<Create2MineResult, String> {
    let deployer: [u8; 20] = parse_fixed_hex(deployer_hex, "deployer")?;
    let init_code_hash: [u8; 32] = parse_fixed_hex(init_code_hash_hex, "initCodeHash")?;
    let prefix: [u8; 24] = parse_fixed_hex(salt_prefix24_hex, "saltPrefix24")?;
    let count = iterations.min(MAX_MINE_BATCH);
    let mut salt = [0u8; 32];
    salt[..24].copy_from_slice(&prefix);

    let mut best_zeros: u8 = 0;
    let mut best_addr: Option<[u8; 20]> = None;
    let mut best_salt: Option<[u8; 32]> = None;

    for offset in 0..count {
        let nonce = start_nonce.wrapping_add(u64::from(offset));
        salt[24..32].copy_from_slice(&nonce.to_be_bytes());
        let addr = create2_address(deployer, salt, init_code_hash);
        let zeros = leading_zero_bytes(&addr);
        if zeros >= min_zero_bytes && (best_addr.is_none() || zeros > best_zeros) {
            best_zeros = zeros;
            best_addr = Some(addr);
            best_salt = Some(salt);
        }
    }

    Ok(Create2MineResult {
        checked: count,
        best_address: best_addr.map(|a| format!("0x{}", hex::encode(a))),
        best_salt_hex: best_salt.map(|s| format!("0x{}", hex::encode(s))),
        best_zero_bytes: best_zeros,
    })
}

/// Computes zeroized ERC-8810 (`PQRecoveryRegistry`) domain-separated `xi` and `secret` inputs
/// matching `tacit.finance/pq/` (`PQRecoveryRegistry/ml-dsa-44/v1` and `PQRecoveryRegistry/secret/v1`).
pub fn erc8810_derivation_inputs(
    entropy32: &[u8; 32],
    chain_id: u64,
    account: [u8; 20],
    nonce: u64,
) -> (Zeroizing<[u8; 32]>, Zeroizing<[u8; 32]>) {
    let xi_tag = keccak256(b"PQRecoveryRegistry/ml-dsa-44/v1");
    let mut xi_buf = Zeroizing::new([0u8; 96]);
    xi_buf[0..32].copy_from_slice(&xi_tag);
    xi_buf[32..64].copy_from_slice(entropy32);
    xi_buf[76..96].copy_from_slice(&account);
    let xi = Zeroizing::new(keccak256(xi_buf.as_slice()));

    let sec_tag = keccak256(b"PQRecoveryRegistry/secret/v1");
    let mut sec_buf = Zeroizing::new([0u8; 160]);
    sec_buf[0..32].copy_from_slice(&sec_tag);
    sec_buf[32..64].copy_from_slice(entropy32);
    sec_buf[88..96].copy_from_slice(&chain_id.to_be_bytes());
    sec_buf[108..128].copy_from_slice(&account);
    sec_buf[152..160].copy_from_slice(&nonce.to_be_bytes());
    let secret = Zeroizing::new(keccak256(sec_buf.as_slice()));
    (xi, secret)
}

pub fn review_checklist(path: &str) -> Result<(&'static str, &'static str), String> {
    match path.trim() {
        "Pay" => Ok((
            "Tacit · Pay review",
            "Open Private → Tacit & STARFISH → Pay. Enter amount locally, review the unverified draft line, and verify deposit, sweep, and pool credit separately.",
        )),
        "STARFISH" => Ok((
            "Tacit · STARFISH V2 review",
            "Open Private → Tacit & STARFISH → STARFISH V2. Check the live dual-leg status (Ziren hash + SP1) and verify any public migration archive before reviewing successor notes. Do not retry an uncertain move.",
        )),
        "Prove" => Ok((
            "Tacit · Swarm Node review",
            "Open Private → Tacit & STARFISH → Swarm Node. Verify SHA-256 pins before starting tacit-prover or BLS12-381 ceremony, keep ServingQoS active on battery/thermals, and confirm your Cloak payout address.",
        )),
        "PQ" => Ok((
            "Tacit · ERC-8810 PQ recovery review",
            "Open Private → Tacit & STARFISH → PQ Recovery. Check PQRecoveryRegistry (0x0000000000002128fD14004c9f5EA831e93f2022) coverage across Ethereum, Base, Arbitrum, and OP Mainnet without pasting raw 24-word seeds into a browser.",
        )),
        _ => Err("Choose Pay, STARFISH, Prove, or PQ.".into()),
    }
}

pub fn registry_snapshot() -> TacitRegistrySnapshot {
    let entry = |id: &str, label: &str, address: &str, category: &str, note: &str| TacitContractEntry {
        id: id.into(),
        label: label.into(),
        address: address.into(),
        category: category.into(),
        note: note.into(),
    };
    TacitRegistrySnapshot {
        quantum_status_notice: QUANTUM_STATUS_NOTICE.into(),
        prover_health_url: "http://127.0.0.1:47815/health".into(),
        ceremony_coordinator_url: "http://136.36.139.116:18518".into(),
        ceremony_coordinator_key: "109b804e1e20c7800965130016dcb1550e0de087f6e032057ad822588ee621ab".into(),
        ceremony_transport_disclosure: "BLS12-381 Phase-1 ceremony streams ~10 GB down / ~10 GB up over raw HTTP IP 136.36.139.116:18518 authenticated by its pinned Ed25519 coordinator key. Explicit opt-in required; isolated from wallet traffic.".into(),
        contracts: vec![
            entry("tacit_blocks_v2", "TacitBlocksV2 (STARFISH Chain)", STARFISH_MAINNET_LANDER, "STARFISH V2", "ETH/TAC/DAI/wstETH pools; 10 bps exit fee; 7d reclaim; 1h force; 30d exodus"),
            entry("tacit_seats_v2", "TacitSeatsV2", "0x000000000001d9435df37952cec1fa0745303698", "STARFISH V2", "1,000 TAC/seat staking; 10-min exclusive leader window"),
            entry("tacit_v2_boxes", "TacitV2Boxes", "0x000000000000405778dce503380cfc52cd3b4116", "STARFISH V2", "Fresh single-use CREATE2 EIP-712 deposit boxes (never reuse)"),
            entry("tacit_v2_zap", "TacitV2Zap", "0x0000000000002b78a4b9cdfc4578cd47576b6d16", "STARFISH V2", "Permit2 + 1-tx ETH→wstETH double-yield shield"),
            entry("ziren_leg", "ZirenBlockVerifier (Leg 0 Entry)", "0x000000000001a487b4bf52ac31f5f678f6375644", "STARFISH V2", "Hash-based WHIR over KoalaBear + 30-round Poseidon2"),
            entry("ziren_verifier", "Ziren Verifier", "0x00000000000142412d89f92d9bb215f96cf8741d", "STARFISH V2", "3-tx settlement (~20M gas total)"),
            entry("sp1_leg", "SP1BlockVerifier (Leg 1 Entry)", "0x0000000000014948b52365a4bf3456aa6cd4a5a1", "STARFISH V2", "Groth16 BN254 leg; 7-day one-way drop timelock"),
            entry("sp1_verifier", "SP1 Verifier (Praxis 283)", "0x0000000000018f42cc24fb231a34e79ab7a88ff4", "STARFISH V2", "Keyed by 283-contribution Praxis ceremony"),
            entry("tacit_v2_hasher", "TacitV2Hasher", "0x000000000001ff6d6228b14c7120565e801fbc0e", "STARFISH V2", "On-chain Poseidon2 for trustless 30-day exodus"),
            entry("pq_registry", "PQRecoveryRegistry (ERC-8810)", "0x0000000000002128fD14004c9f5EA831e93f2022", "ERC-8810 PQ", "ML-DSA-44 backup registry on Ethereum, Base, Arbitrum & OP"),
            entry("defi_pool_v1", "Tacit V1 DeFi Pool", "0x000000000Ed1eabD231Be41d93b719056F7febFC", "Tacit V1", "Confidential V1 pool"),
            entry("pay_pool_v1", "Tacit V1 Pay Pool", "0x000000c2A20657CE25f2Ba99737933D031AFBEE9", "Tacit V1", "Device-proved ETH/token pay pool"),
            entry("tac_token", "TAC Token", "0xA1313eb9f3A445606D9583bcAc3ebeB56a858279", "Protocol", "Half-price V2 tips, seat staking & governance"),
            entry("pay_relay_registry", "Pay Relay Registry", "0x00000000000299F48Fb844626ab96c6A20059a01", "Swarm", "1,000 TAC staked Pay Relays (7-day unbonding)"),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eip1014_create2_vector_matches_spec() {
        let init_hash = keccak256(&[0x00]);
        let addr = create2_address([0u8; 20], [0u8; 32], init_hash);
        assert_eq!(format!("0x{}", hex::encode(addr)), "0x4d1a2e2bb4f88f0250f26ffff098b0b30b26bf38");
    }

    #[test]
    fn verify_archive_rejects_malformed_and_bidi() {
        assert!(verify_archive("{}").is_err());
        assert!(verify_archive("{\"chainId\":1,\"lander\":123}").is_err());
        assert!(verify_archive("\u{202E}{\"chainId\":1}").is_err());
    }

    #[test]
    fn verify_archive_accepts_consistent_example_chain() {
        let genesis = "0x".to_string() + &"11".repeat(32);
        let state1 = "0x".to_string() + &"22".repeat(32);
        let rel = "0x".to_string() + &"33".repeat(32);
        let dest = "aa".repeat(20);
        let item = "bb".repeat(32);
        let migrations = format!("0x{dest}{item}");
        let totals = format!("0x{}{}{:064x}{:064x}", "0".repeat(24), dest, 1u64, 500u128);
        let w15 = digest_v2_list(&migrations, 6, 52).unwrap();
        let w16 = digest_v2_list(&totals, 7, 96).unwrap();
        let mut words = vec!["0".repeat(64); 18];
        words[0] = "11".repeat(32);
        words[1] = "22".repeat(32);
        words[9] = "33".repeat(32);
        words[15] = w15;
        words[16] = w16;
        let pv = format!("0x{}", words.concat());
        let json = serde_json::json!({
            "chainId": 31337,
            "lander": STARFISH_EXAMPLE_LANDER,
            "genesis": genesis,
            "count": 1,
            "relation": rel,
            "blocks": [{
                "publicValues": pv,
                "state": state1,
                "migrations": migrations,
                "migrationTotals": totals
            }]
        })
        .to_string();
        let report = verify_archive(&format!("  {json}\n")).expect("valid example archive");
        assert!(report.example);
        assert_eq!(report.moves.len(), 1);
        assert_eq!(report.moves[0].totals.get("ETH").map(String::as_str), Some("500"));
    }

    #[test]
    fn erc8810_derivation_is_deterministic_and_domain_separated() {
        let (xi1, s1) = erc8810_derivation_inputs(&[7u8; 32], 1, [9u8; 20], 0);
        let (xi2, s2) = erc8810_derivation_inputs(&[7u8; 32], 8453, [9u8; 20], 0);
        assert_eq!(*xi1, *xi2);
        assert_ne!(*s1, *s2);
    }

    #[test]
    fn mine_create2_batch_finds_zero_byte_match() {
        let res = mine_create2_batch(
            STARFISH_MAINNET_LANDER,
            &format!("0x{}", hex::encode(keccak256(b"test"))),
            &format!("0x{}", "00".repeat(24)),
            0,
            2048,
            1,
        )
        .unwrap();
        assert_eq!(res.checked, 2048);
        assert!(res.best_zero_bytes >= 1);
        assert!(res.best_address.as_deref().unwrap().starts_with("0x00"));
    }
}
