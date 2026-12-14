//! Authoritative read-only POIDH v3 `eth_call` verifier and `pendingWithdrawals` reader.
//!
//! Enforces fail-closed `SecurityProfile` / `Strict Offline Session` / Tor SOCKS5 routing via
//! `app_platform::evaluate_egress_policy_with_proxy` and `TorSocksResolver::build_http_client`,
//! no redirects, and bounded JSON-RPC streaming (`work_http::read_bounded_bytes`).

use std::collections::HashMap;
use std::time::Duration;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tiny_keccak::{Hasher, Keccak};
use url::Url;

use crate::app_platform::{EgressTransport, evaluate_egress_policy_with_proxy};
use crate::poidh::{PoidhCanonicalId, PoidhError, PoidhNetwork, is_private_or_loopback_host};
use crate::security_profile::SecurityProfile;
use crate::taskmarket_tempo::TorSocksResolver;
use crate::vault::is_valid_evm_address;
use crate::work_http::{BoundedReadError, read_bounded_bytes};

pub const MAX_RPC_RESPONSE_BYTES: usize = 512 * 1024;
const MAX_ABI_STRING_BYTES: usize = 64 * 1024;
const ZERO_ADDRESS: &str = "0x0000000000000000000000000000000000000000";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoidhRpcPolicy {
    pub profile: SecurityProfile,
    pub offline: bool,
    pub prefer_tor: bool,
    #[serde(default)]
    pub tor_socks_proxy: Option<String>,
    #[serde(default)]
    pub rpc_url_override: Option<String>,
    #[serde(skip)]
    pub allow_loopback_rpc_for_test: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoidhExpectedSnapshot {
    #[serde(default)]
    pub issuer: Option<String>,
    #[serde(default)]
    pub amount_wei: Option<String>,
    #[serde(default)]
    pub stage: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OnChainBountyStage {
    Open,
    Voting,
    Accepted,
    Canceled,
}

impl OnChainBountyStage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Voting => "voting",
            Self::Accepted => "accepted",
            Self::Canceled => "canceled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PoidhVerificationStatus {
    Verified,
    Mismatch,
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnChainBounty {
    pub id: u64,
    pub issuer: String,
    pub name: String,
    pub description: String,
    pub amount_wei: String,
    pub claimer: String,
    pub created_at: u64,
    pub claim_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnChainVoteTracker {
    pub yes_wei: String,
    pub no_wei: String,
    pub deadline_unix: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoidhChainVerification {
    pub status: PoidhVerificationStatus,
    pub network: PoidhNetwork,
    pub chain_id: u64,
    pub number: u64,
    pub contract_id: u64,
    pub contract_address: String,
    pub rpc_endpoint: String,
    pub verified_via_tor: bool,
    pub checked_at_utc: String,
    pub on_chain_stage: Option<OnChainBountyStage>,
    pub on_chain_issuer: Option<String>,
    pub on_chain_amount_wei: Option<String>,
    pub on_chain_amount_eth: Option<String>,
    pub on_chain_claimer: Option<String>,
    pub on_chain_claim_id: Option<u64>,
    pub voting_claim_id: Option<u64>,
    pub vote_tracker: Option<OnChainVoteTracker>,
    pub min_bounty_wei: Option<String>,
    pub min_contribution_wei: Option<String>,
    pub mismatches: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoidhPendingWithdrawal {
    pub network: PoidhNetwork,
    pub chain_id: u64,
    pub contract_address: String,
    pub address: String,
    pub amount_wei: String,
    pub amount_eth: String,
    pub has_withdrawable: bool,
    pub rpc_endpoint: String,
    pub verified_via_tor: bool,
    pub checked_at_utc: String,
}

pub fn function_selector(signature: &str) -> [u8; 4] {
    let mut hasher = Keccak::v256();
    hasher.update(signature.as_bytes());
    let mut out = [0u8; 32];
    hasher.finalize(&mut out);
    [out[0], out[1], out[2], out[3]]
}

pub fn encode_empty_call(signature: &str) -> String {
    format!("0x{}", hex::encode(function_selector(signature)))
}

pub fn encode_uint256_call(signature: &str, value: u64) -> String {
    let mut data = Vec::with_capacity(36);
    data.extend_from_slice(&function_selector(signature));
    data.extend_from_slice(&[0u8; 24]);
    data.extend_from_slice(&value.to_be_bytes());
    format!("0x{}", hex::encode(data))
}

pub fn encode_address_call(signature: &str, address: &str) -> Result<String, PoidhError> {
    if !is_valid_evm_address(address) {
        return Err(PoidhError::InvalidAddress);
    }
    let addr_bytes = hex::decode(&address[2..]).map_err(|_| PoidhError::InvalidAddress)?;
    let mut data = Vec::with_capacity(36);
    data.extend_from_slice(&function_selector(signature));
    data.extend_from_slice(&[0u8; 12]);
    data.extend_from_slice(&addr_bytes);
    Ok(format!("0x{}", hex::encode(data)))
}

fn u256_be_to_decimal(word: &[u8]) -> String {
    let mut digits: Vec<u8> = vec![0];
    for &byte in word {
        let mut carry = u16::from(byte);
        for d in &mut digits {
            let v = u16::from(*d) * 256 + carry;
            *d = (v % 10) as u8;
            carry = v / 10;
        }
        while carry > 0 {
            digits.push((carry % 10) as u8);
            carry /= 10;
        }
    }
    while digits.len() > 1 && digits.last() == Some(&0) {
        digits.pop();
    }
    digits.iter().rev().map(|d| (b'0' + *d) as char).collect()
}

pub fn format_wei_exact(wei: &str) -> String {
    let trimmed = wei.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return "0 ETH".into();
    }
    let padded = if trimmed.len() < 19 {
        format!("{}{trimmed}", "0".repeat(19 - trimmed.len()))
    } else {
        trimmed.to_string()
    };
    let split = padded.len() - 18;
    let whole_raw = padded[..split].trim_start_matches('0');
    let whole_clean = if whole_raw.is_empty() { "0" } else { whole_raw };
    let whole_grouped = group_thousands(whole_clean);
    let frac = padded[split..].trim_end_matches('0');
    if frac.is_empty() {
        format!("{whole_grouped} ETH")
    } else {
        format!("{whole_grouped}.{frac} ETH")
    }
}

fn group_thousands(digits: &str) -> String {
    let bytes = digits.as_bytes();
    if bytes.len() <= 3 {
        return digits.to_string();
    }
    let mut out = String::with_capacity(bytes.len() + bytes.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

fn decode_hex_result(raw: &str) -> Result<Vec<u8>, PoidhError> {
    let stripped = raw
        .trim()
        .strip_prefix("0x")
        .ok_or_else(|| PoidhError::RpcDecode("RPC result missing 0x prefix.".into()))?;
    if stripped.len() % 2 != 0 {
        return Err(PoidhError::RpcDecode("RPC hex result has odd length.".into()));
    }
    hex::decode(stripped).map_err(|_| PoidhError::RpcDecode("RPC result is not valid hex.".into()))
}

fn word_to_u64(word: &[u8]) -> Result<u64, PoidhError> {
    if word.len() != 32 || word[..24].iter().any(|&b| b != 0) {
        return Err(PoidhError::RpcDecode("ABI uint256 overflows u64.".into()));
    }
    let mut tail = [0u8; 8];
    tail.copy_from_slice(&word[24..32]);
    Ok(u64::from_be_bytes(tail))
}

fn word_to_address(word: &[u8]) -> Result<String, PoidhError> {
    if word.len() != 32 || word[..12].iter().any(|&b| b != 0) {
        return Err(PoidhError::RpcDecode("ABI address word has non-zero padding.".into()));
    }
    Ok(format!("0x{}", hex::encode(&word[12..32])))
}

fn decode_abi_string(bytes: &[u8], offset_word: &[u8]) -> Result<String, PoidhError> {
    let offset = usize::try_from(word_to_u64(offset_word)?)
        .map_err(|_| PoidhError::RpcDecode("ABI string offset overflow.".into()))?;
    let len_end = offset
        .checked_add(32)
        .filter(|&e| e <= bytes.len())
        .ok_or_else(|| PoidhError::RpcDecode("ABI string offset out of bounds.".into()))?;
    let str_len = usize::try_from(word_to_u64(&bytes[offset..len_end])?)
        .map_err(|_| PoidhError::RpcDecode("ABI string length overflow.".into()))?;
    if str_len > MAX_ABI_STRING_BYTES {
        return Err(PoidhError::RpcDecode("ABI string exceeds 64 KiB cap.".into()));
    }
    let str_end = len_end
        .checked_add(str_len)
        .filter(|&e| e <= bytes.len())
        .ok_or_else(|| PoidhError::RpcDecode("ABI string body truncated.".into()))?;
    Ok(String::from_utf8_lossy(&bytes[len_end..str_end]).into_owned())
}

pub fn decode_uint256_word(bytes: &[u8]) -> Result<String, PoidhError> {
    if bytes.len() < 32 {
        return Err(PoidhError::RpcDecode("Expected 32-byte uint256 ABI word.".into()));
    }
    Ok(u256_be_to_decimal(&bytes[..32]))
}

/// Decodes `PoidhV3.bounties(uint256)` tuple:
/// `(uint256 id, address issuer, string name, string description, uint256 amount, address claimer, uint256 createdAt, uint256 claimId)`.
pub fn decode_bounty_tuple(bytes: &[u8]) -> Result<OnChainBounty, PoidhError> {
    if bytes.len() < 8 * 32 {
        return Err(PoidhError::RpcDecode("Bounty ABI response shorter than 8 words.".into()));
    }
    let id = word_to_u64(&bytes[0..32])?;
    let issuer = word_to_address(&bytes[32..64])?;
    let name = decode_abi_string(bytes, &bytes[64..96])?;
    let description = decode_abi_string(bytes, &bytes[96..128])?;
    let amount_wei = u256_be_to_decimal(&bytes[128..160]);
    let claimer = word_to_address(&bytes[160..192])?;
    let created_at = word_to_u64(&bytes[192..224])?;
    let claim_id = word_to_u64(&bytes[224..256])?;
    Ok(OnChainBounty { id, issuer, name, description, amount_wei, claimer, created_at, claim_id })
}

/// Decodes `PoidhV3.bountyVotingTracker(uint256)` tuple `(uint256 yes, uint256 no, uint256 deadline)`.
pub fn decode_voting_tracker(bytes: &[u8]) -> Result<OnChainVoteTracker, PoidhError> {
    if bytes.len() < 3 * 32 {
        return Err(PoidhError::RpcDecode("Voting tracker ABI response shorter than 3 words.".into()));
    }
    Ok(OnChainVoteTracker {
        yes_wei: u256_be_to_decimal(&bytes[0..32]),
        no_wei: u256_be_to_decimal(&bytes[32..64]),
        deadline_unix: word_to_u64(&bytes[64..96])?,
    })
}

fn resolve_rpc_endpoint(network: PoidhNetwork, policy: &PoidhRpcPolicy) -> Result<String, PoidhError> {
    let raw = policy
        .rpc_url_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| network.default_rpc_url());
    let parsed = Url::parse(raw)
        .map_err(|_| PoidhError::Blocked("Invalid POIDH RPC URL.".into()))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(PoidhError::Blocked("POIDH RPC URL must not embed credentials.".into()));
    }
    let host = parsed.host_str().unwrap_or("");
    if policy.allow_loopback_rpc_for_test {
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(PoidhError::Blocked("Unsupported test RPC scheme.".into()));
        }
        return Ok(parsed.as_str().to_string());
    }
    if parsed.scheme() != "https" || is_private_or_loopback_host(host) {
        return Err(PoidhError::Blocked(
            "POIDH RPC endpoint must be a public https:// host.".into(),
        ));
    }
    Ok(parsed.as_str().to_string())
}

async fn send_rpc_batch(
    network: PoidhNetwork,
    policy: &PoidhRpcPolicy,
    batch: Vec<Value>,
) -> Result<(String, bool, HashMap<u64, Value>), PoidhError> {
    let decision = evaluate_egress_policy_with_proxy(
        policy.profile,
        policy.offline,
        policy.prefer_tor,
        policy.tor_socks_proxy.as_deref(),
        EgressTransport::HttpsTorCapable,
    );
    if !decision.allowed {
        return Err(PoidhError::Blocked(
            decision
                .reason
                .unwrap_or_else(|| "POIDH RPC read blocked by security policy.".into()),
        ));
    }
    let endpoint = resolve_rpc_endpoint(network, policy)?;
    let resolver = TorSocksResolver::new(policy.tor_socks_proxy.clone());
    let client = resolver.build_http_client(
        decision.use_tor,
        Duration::from_secs(15),
        Some("Regents-Cloak-POIDH/2"),
        "Start Tor before reading on-chain POIDH v3 state.",
        PoidhError::Blocked,
        PoidhError::RpcUnavailable,
    )?;
    let mut resp = client
        .post(&endpoint)
        .header("Accept", "application/json")
        .json(&batch)
        .send()
        .await
        .map_err(|e| PoidhError::RpcUnavailable(format!("POIDH RPC request failed: {e}")))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(PoidhError::RpcUnavailable(format!(
            "POIDH RPC returned HTTP {status}."
        )));
    }
    let body = read_bounded_bytes(&mut resp, MAX_RPC_RESPONSE_BYTES)
        .await
        .map_err(|e| match e {
            BoundedReadError::Oversized => {
                PoidhError::RpcDecode("POIDH RPC response exceeded 512 KiB.".into())
            }
            BoundedReadError::Transport => {
                PoidhError::RpcUnavailable("POIDH RPC stream interrupted.".into())
            }
        })?;
    let items: Vec<Value> = serde_json::from_slice(&body)
        .map_err(|e| PoidhError::RpcDecode(format!("Invalid POIDH JSON-RPC batch response: {e}")))?;
    let mut by_id = HashMap::with_capacity(items.len());
    for item in items {
        if let Some(id) = item.get("id").and_then(Value::as_u64) {
            by_id.insert(id, item);
        }
    }
    Ok((endpoint, decision.use_tor, by_id))
}

fn extract_result_hex(by_id: &HashMap<u64, Value>, id: u64, label: &str) -> Result<String, PoidhError> {
    let entry = by_id
        .get(&id)
        .ok_or_else(|| PoidhError::RpcDecode(format!("Missing JSON-RPC response for {label}.")))?;
    if let Some(err) = entry.get("error") {
        let msg = err.get("message").and_then(Value::as_str).unwrap_or("RPC error");
        return Err(PoidhError::RpcUnavailable(format!("{label} RPC error: {msg}")));
    }
    entry
        .get("result")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| PoidhError::RpcDecode(format!("Missing hex result for {label}.")))
}

fn verify_rpc_chain_id(by_id: &HashMap<u64, Value>, expected: u64) -> Result<(), PoidhError> {
    let hex_chain = extract_result_hex(by_id, 1, "eth_chainId")?;
    let trimmed = hex_chain
        .trim()
        .strip_prefix("0x")
        .ok_or_else(|| PoidhError::RpcDecode("Invalid eth_chainId hex.".into()))?;
    let actual = u64::from_str_radix(trimmed, 16)
        .map_err(|_| PoidhError::RpcDecode("Unparseable eth_chainId.".into()))?;
    if actual != expected {
        return Err(PoidhError::RpcDecode(format!(
            "RPC chain ID mismatch: expected {expected}, got {actual}."
        )));
    }
    Ok(())
}

fn not_found_verification(
    id: &PoidhCanonicalId,
    rpc_endpoint: String,
    verified_via_tor: bool,
    checked_at_utc: String,
    min_bounty_wei: Option<String>,
    min_contribution_wei: Option<String>,
    reason: &str,
) -> PoidhChainVerification {
    PoidhChainVerification {
        status: PoidhVerificationStatus::NotFound,
        network: id.network,
        chain_id: id.chain_id,
        number: id.number,
        contract_id: id.contract_id,
        contract_address: id.contract_address.clone(),
        rpc_endpoint,
        verified_via_tor,
        checked_at_utc,
        on_chain_stage: None,
        on_chain_issuer: None,
        on_chain_amount_wei: None,
        on_chain_amount_eth: None,
        on_chain_claimer: None,
        on_chain_claim_id: None,
        voting_claim_id: None,
        vote_tracker: None,
        min_bounty_wei,
        min_contribution_wei,
        mismatches: vec![reason.into()],
    }
}

/// Verifies a canonical POIDH v3 bounty against live on-chain contract state via `eth_call`.
pub async fn verify_bounty_on_chain(
    id: &PoidhCanonicalId,
    expected: Option<&PoidhExpectedSnapshot>,
    policy: &PoidhRpcPolicy,
) -> Result<PoidhChainVerification, PoidhError> {
    let to = id.contract_address.as_str();
    let batch = vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "eth_chainId", "params": []}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "eth_call", "params": [{"to": to, "data": encode_uint256_call("bounties(uint256)", id.contract_id)}, "latest"]}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "eth_call", "params": [{"to": to, "data": encode_uint256_call("bountyCurrentVotingClaim(uint256)", id.contract_id)}, "latest"]}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "eth_call", "params": [{"to": to, "data": encode_uint256_call("bountyVotingTracker(uint256)", id.contract_id)}, "latest"]}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "eth_call", "params": [{"to": to, "data": encode_empty_call("MIN_BOUNTY_AMOUNT()")}, "latest"]}),
        json!({"jsonrpc": "2.0", "id": 6, "method": "eth_call", "params": [{"to": to, "data": encode_empty_call("MIN_CONTRIBUTION()")}, "latest"]}),
    ];
    let (rpc_endpoint, verified_via_tor, by_id) = send_rpc_batch(id.network, policy, batch).await?;
    verify_rpc_chain_id(&by_id, id.chain_id)?;

    let checked_at_utc = Utc::now().to_rfc3339();
    let min_bounty_wei = extract_result_hex(&by_id, 5, "MIN_BOUNTY_AMOUNT")
        .ok()
        .and_then(|h| decode_hex_result(&h).ok())
        .and_then(|b| decode_uint256_word(&b).ok());
    let min_contribution_wei = extract_result_hex(&by_id, 6, "MIN_CONTRIBUTION")
        .ok()
        .and_then(|h| decode_hex_result(&h).ok())
        .and_then(|b| decode_uint256_word(&b).ok());

    let bounty_bytes = decode_hex_result(&extract_result_hex(&by_id, 2, "bounties")?)?;
    if bounty_bytes.is_empty() {
        return Ok(not_found_verification(
            id, rpc_endpoint, verified_via_tor, checked_at_utc, min_bounty_wei,
            min_contribution_wei, "Bounty not found on POIDH v3 contract.",
        ));
    }
    let bounty = decode_bounty_tuple(&bounty_bytes)?;
    if bounty.issuer == ZERO_ADDRESS || bounty.id != id.contract_id {
        return Ok(not_found_verification(
            id, rpc_endpoint, verified_via_tor, checked_at_utc, min_bounty_wei,
            min_contribution_wei, "Bounty ID does not exist on the v3 contract.",
        ));
    }

    let voting_claim_id = extract_result_hex(&by_id, 3, "bountyCurrentVotingClaim")
        .ok()
        .and_then(|h| decode_hex_result(&h).ok())
        .and_then(|b| (b.len() >= 32).then(|| word_to_u64(&b[..32]).ok()).flatten());
    let vote_tracker = extract_result_hex(&by_id, 4, "bountyVotingTracker")
        .ok()
        .and_then(|h| decode_hex_result(&h).ok())
        .and_then(|b| decode_voting_tracker(&b).ok());

    let stage = if bounty.claimer.eq_ignore_ascii_case(&bounty.issuer) {
        OnChainBountyStage::Canceled
    } else if bounty.claimer != ZERO_ADDRESS {
        OnChainBountyStage::Accepted
    } else if voting_claim_id.unwrap_or(0) > 0 {
        OnChainBountyStage::Voting
    } else {
        OnChainBountyStage::Open
    };

    let mut mismatches = Vec::new();
    if let Some(exp) = expected {
        if let Some(exp_issuer) = exp.issuer.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && !exp_issuer.eq_ignore_ascii_case(&bounty.issuer)
        {
            mismatches.push(format!(
                "Issuer mismatch: indexed {exp_issuer} vs on-chain {}.",
                bounty.issuer
            ));
        }
        if let Some(exp_wei) = exp.amount_wei.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && exp_wei != bounty.amount_wei
        {
            mismatches.push(format!(
                "Reward mismatch: indexed {} vs on-chain {}.",
                format_wei_exact(exp_wei),
                format_wei_exact(&bounty.amount_wei)
            ));
        }
        if let Some(exp_stage) = exp.stage.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let norm = exp_stage.to_ascii_lowercase();
            let stage_ok = match norm.as_str() {
                "open" => stage == OnChainBountyStage::Open,
                "voting" | "unresolved vote" => stage == OnChainBountyStage::Voting,
                "accepted" => stage == OnChainBountyStage::Accepted,
                "canceled" | "cancelled" => stage == OnChainBountyStage::Canceled,
                "completed" => matches!(stage, OnChainBountyStage::Accepted | OnChainBountyStage::Canceled),
                _ => true,
            };
            if !stage_ok {
                mismatches.push(format!(
                    "Status mismatch: indexed '{exp_stage}' vs on-chain '{}'.",
                    stage.as_str()
                ));
            }
        }
    }

    let status = if mismatches.is_empty() {
        PoidhVerificationStatus::Verified
    } else {
        PoidhVerificationStatus::Mismatch
    };
    let on_chain_amount_eth = Some(format_wei_exact(&bounty.amount_wei));
    Ok(PoidhChainVerification {
        status,
        network: id.network,
        chain_id: id.chain_id,
        number: id.number,
        contract_id: id.contract_id,
        contract_address: id.contract_address.clone(),
        rpc_endpoint,
        verified_via_tor,
        checked_at_utc,
        on_chain_stage: Some(stage),
        on_chain_issuer: Some(bounty.issuer),
        on_chain_amount_wei: Some(bounty.amount_wei),
        on_chain_amount_eth,
        on_chain_claimer: Some(bounty.claimer),
        on_chain_claim_id: Some(bounty.claim_id),
        voting_claim_id,
        vote_tracker,
        min_bounty_wei,
        min_contribution_wei,
        mismatches,
    })
}

/// Reads pull-payment `pendingWithdrawals(address)` from the POIDH v3 contract (strictly read-only).
pub async fn query_pending_withdrawals(
    network: PoidhNetwork,
    address: &str,
    policy: &PoidhRpcPolicy,
) -> Result<PoidhPendingWithdrawal, PoidhError> {
    let call_data = encode_address_call("pendingWithdrawals(address)", address)?;
    let contract = network.v3_core_contract();
    let batch = vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "eth_chainId", "params": []}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "eth_call", "params": [{"to": contract, "data": call_data}, "latest"]}),
    ];
    let (rpc_endpoint, verified_via_tor, by_id) = send_rpc_batch(network, policy, batch).await?;
    verify_rpc_chain_id(&by_id, network.chain_id())?;
    let bytes = decode_hex_result(&extract_result_hex(&by_id, 2, "pendingWithdrawals")?)?;
    let amount_wei = decode_uint256_word(&bytes)?;
    let amount_eth = format_wei_exact(&amount_wei);
    let has_withdrawable = amount_wei != "0";
    Ok(PoidhPendingWithdrawal {
        network,
        chain_id: network.chain_id(),
        contract_address: contract.to_string(),
        address: address.to_string(),
        amount_wei,
        amount_eth,
        has_withdrawable,
        rpc_endpoint,
        verified_via_tor,
        checked_at_utc: Utc::now().to_rfc3339(),
    })
}
