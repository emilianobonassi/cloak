//! Pure local EVM calldata decoder, Safe v1.4.1 EIP-712 hash verifier, and plan differ.
//!
//! Zero network calls, zero RPC clients, zero provers, and zero key access.

use crate::amount::{DecimalParseError, U256, format_exact_decimal};
use crate::types::{
    PlanChangeDiff, ReviewPlanV1, ReviewRisk, ReviewSemantics, RiskCode, RiskSeverity,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tiny_keccak::{Hasher, Keccak};

pub const SAFE_MULTISEND_CALL_ONLY_V141_HEX: &str = "0x9641d764fc13c8B624c04430C7356C1C7C8102e2";
pub const SAFE_L2_V141_HEX: &str = "0x29fcB43b46531BcA003ddC8FCB67FFE91900C762";

const SAFE_DOMAIN_SEPARATOR_TYPEHASH: [u8; 32] = [
    0x47, 0xe7, 0x95, 0x34, 0xa2, 0x45, 0x95, 0x2e, 0x8b, 0x16, 0x89, 0x3a, 0x33, 0x6b, 0x85, 0xa3,
    0xd9, 0xea, 0x9f, 0xa8, 0xc5, 0x73, 0xf3, 0xd8, 0x03, 0xaf, 0xb9, 0x2a, 0x79, 0x46, 0x92, 0x18,
];
const SAFE_TX_TYPEHASH: [u8; 32] = [
    0xbb, 0x83, 0x10, 0xd4, 0x86, 0x36, 0x8d, 0xb6, 0xbd, 0x6f, 0x84, 0x94, 0x02, 0xfd, 0xd7, 0x3a,
    0xd5, 0x3d, 0x31, 0x6b, 0x5a, 0x4b, 0x26, 0x44, 0xad, 0x6e, 0xfe, 0x0f, 0x94, 0x12, 0x86, 0xd8,
];

const SEL_TRANSFER: [u8; 4] = [0xa9, 0x05, 0x9c, 0xbb];
const SEL_APPROVE: [u8; 4] = [0x09, 0x5e, 0xa7, 0xb3];
const SEL_TRANSFER_FROM: [u8; 4] = [0x23, 0xb8, 0x72, 0xdd];
const SEL_INCREASE_ALLOWANCE: [u8; 4] = [0x39, 0x50, 0x93, 0x51];
const SEL_MULTISEND: [u8; 4] = [0x8d, 0x80, 0xff, 0x0a];

const SEL_SET_APPROVAL_FOR_ALL: [u8; 4] = [0xa2, 0x2c, 0xb4, 0x65];
const SEL_UPGRADE_TO: [u8; 4] = [0x36, 0x59, 0xcf, 0xe6];
const SEL_UPGRADE_TO_AND_CALL: [u8; 4] = [0x4f, 0x1e, 0xf2, 0x86];
const SEL_TRANSFER_OWNERSHIP: [u8; 4] = [0xf2, 0xfd, 0xe3, 0x8b];
const SEL_ACCEPT_OWNERSHIP: [u8; 4] = [0x79, 0xba, 0x50, 0x97];

pub const MAX_MULTISEND_CALLS: usize = 32;
pub const MAX_SUBCALL_DATA_BYTES: usize = 128 * 1024;
pub const MAX_MULTISEND_DEPTH: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DecodeError {
    #[error("invalid hex payload: {0}")]
    InvalidHex(String),
    #[error("invalid 20-byte EVM address: {0}")]
    InvalidAddress(String),
    #[error("invalid numeric field: {0}")]
    InvalidAmount(#[from] DecimalParseError),
    #[error("Safe operation must be 0 (CALL) or 1 (DELEGATECALL)")]
    InvalidSafeOperation,
    #[error("DELEGATECALL is forbidden except to pinned Safe MultiSendCallOnly v1.4.1")]
    DelegatecallForbidden,
    #[error("malformed MultiSendCallOnly payload: {0}")]
    MalformedMultiSend(String),
    #[error("MultiSend nesting depth exceeded")]
    MaxDepthExceeded,
}

pub fn keccak256(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Keccak::v256();
    hasher.update(bytes);
    let mut out = [0u8; 32];
    hasher.finalize(&mut out);
    out
}

pub fn parse_hex_bytes_strict(raw: &str) -> Result<Vec<u8>, DecodeError> {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("0x") {
        return Ok(Vec::new());
    }
    let body = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .ok_or_else(|| DecodeError::InvalidHex("hex must start with 0x".into()))?;
    if body.len() % 2 != 0 {
        return Err(DecodeError::InvalidHex("odd hex length".into()));
    }
    hex::decode(body).map_err(|_| DecodeError::InvalidHex("malformed hex characters".into()))
}

pub fn parse_eip55_or_hex_address(raw: &str) -> Result<[u8; 20], DecodeError> {
    let t = raw.trim();
    let body = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .ok_or_else(|| DecodeError::InvalidAddress(raw.to_owned()))?;
    if body.len() != 40 {
        return Err(DecodeError::InvalidAddress(raw.to_owned()));
    }
    let bytes = hex::decode(body).map_err(|_| DecodeError::InvalidAddress(raw.to_owned()))?;
    let mut out = [0u8; 20];
    out.copy_from_slice(&bytes);
    let has_upper = body.bytes().any(|b| b.is_ascii_uppercase());
    let has_lower = body.bytes().any(|b| b.is_ascii_lowercase());
    if has_upper && has_lower {
        let expected = eip55_checksum(&out);
        if &expected[2..] != body {
            return Err(DecodeError::InvalidAddress(format!(
                "invalid EIP-55 checksum for {raw}"
            )));
        }
    }
    Ok(out)
}

pub fn eip55_checksum(addr: &[u8; 20]) -> String {
    let lower = hex::encode(addr);
    let hash = keccak256(lower.as_bytes());
    let mut out = String::with_capacity(42);
    out.push_str("0x");
    for (idx, ch) in lower.chars().enumerate() {
        let nibble = if idx % 2 == 0 {
            hash[idx / 2] >> 4
        } else {
            hash[idx / 2] & 0x0f
        };
        if ch.is_ascii_alphabetic() && nibble >= 8 {
            out.push(ch.to_ascii_uppercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn word_addr(addr: &[u8; 20]) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[12..32].copy_from_slice(addr);
    w
}

fn read_abi_address(word: &[u8]) -> Option<[u8; 20]> {
    if word.len() != 32 || word[..12].iter().any(|&b| b != 0) {
        return None;
    }
    let mut out = [0u8; 20];
    out.copy_from_slice(&word[12..32]);
    Some(out)
}

fn read_abi_u256(word: &[u8]) -> Option<U256> {
    let arr: [u8; 32] = word.try_into().ok()?;
    Some(U256::from_be_bytes(arr))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MultiSendSubcall {
    pub to: String,
    pub value_wei: String,
    pub data_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedEvmCall {
    pub protocol: String,
    pub action: String,
    pub summary: String,
    pub selector_hex: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterparty: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_atomic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_formatted: Option<String>,
    pub verified_descriptor: bool,
    pub blind_calldata_warning: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subcalls: Vec<DecodedEvmCall>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub risks: Vec<ReviewRisk>,
}

/// Decodes raw packed `MultiSendCallOnly` subcalls, strictly rejecting inner `op != 0` (DELEGATECALL).
pub fn decode_multisend_call_only_local(
    packed: &[u8],
) -> Result<Vec<MultiSendSubcall>, DecodeError> {
    if packed.is_empty() {
        return Err(DecodeError::MalformedMultiSend("empty payload".into()));
    }
    let mut i = 0usize;
    let mut calls = Vec::new();
    while i < packed.len() {
        if calls.len() >= MAX_MULTISEND_CALLS {
            return Err(DecodeError::MalformedMultiSend(
                "exceeds 32 subcalls".into(),
            ));
        }
        if i + 85 > packed.len() {
            return Err(DecodeError::MalformedMultiSend("truncated header".into()));
        }
        if packed[i] != 0 {
            return Err(DecodeError::DelegatecallForbidden);
        }
        let mut to_bytes = [0u8; 20];
        to_bytes.copy_from_slice(&packed[i + 1..i + 21]);
        if to_bytes == [0u8; 20] {
            return Err(DecodeError::MalformedMultiSend(
                "zero-address subcall target".into(),
            ));
        }
        let value = read_abi_u256(&packed[i + 21..i + 53])
            .ok_or_else(|| DecodeError::MalformedMultiSend("value word".into()))?;
        let data_len_u256 = read_abi_u256(&packed[i + 53..i + 85])
            .ok_or_else(|| DecodeError::MalformedMultiSend("len word".into()))?;
        let data_len = data_len_u256
            .to_u64_checked()
            .and_then(|v| usize::try_from(v).ok())
            .ok_or_else(|| DecodeError::MalformedMultiSend("length overflow".into()))?;
        if data_len > MAX_SUBCALL_DATA_BYTES || i + 85 + data_len > packed.len() {
            return Err(DecodeError::MalformedMultiSend("data out of bounds".into()));
        }
        let data_slice = &packed[i + 85..i + 85 + data_len];
        calls.push(MultiSendSubcall {
            to: eip55_checksum(&to_bytes),
            value_wei: value.to_dec_string(),
            data_hex: format!("0x{}", hex::encode(data_slice)),
        });
        i += 85 + data_len;
    }
    Ok(calls)
}

fn decode_abi_multisend_bytes(data: &[u8]) -> Result<&[u8], DecodeError> {
    if data.len() < 4 + 64 {
        return Err(DecodeError::MalformedMultiSend(
            "too short for ABI bytes".into(),
        ));
    }
    let offset = read_abi_u256(&data[4..36])
        .and_then(|v| v.to_u64_checked())
        .ok_or_else(|| DecodeError::MalformedMultiSend("bad ABI offset".into()))?
        as usize;
    if offset != 32 {
        return Err(DecodeError::MalformedMultiSend(
            "unexpected ABI offset".into(),
        ));
    }
    let len = read_abi_u256(&data[36..68])
        .and_then(|v| v.to_u64_checked())
        .ok_or_else(|| DecodeError::MalformedMultiSend("bad ABI len".into()))?
        as usize;
    let start = 68;
    if start + len > data.len() {
        return Err(DecodeError::MalformedMultiSend(
            "ABI bytes truncated".into(),
        ));
    }
    Ok(&data[start..start + len])
}

/// Pure local EVM calldata decoder for clear-signing review plans.
pub fn decode_evm_calldata_local(
    chain_id: u64,
    to_hex: &str,
    value_wei: U256,
    data: &[u8],
    token_symbol: Option<&str>,
    token_decimals: Option<u8>,
) -> Result<DecodedEvmCall, DecodeError> {
    decode_evm_calldata_depth(
        chain_id,
        to_hex,
        value_wei,
        data,
        token_symbol,
        token_decimals,
        0,
    )
}

fn decode_evm_calldata_depth(
    chain_id: u64,
    to_hex: &str,
    value_wei: U256,
    data: &[u8],
    token_symbol: Option<&str>,
    token_decimals: Option<u8>,
    depth: usize,
) -> Result<DecodedEvmCall, DecodeError> {
    if depth > MAX_MULTISEND_DEPTH {
        return Err(DecodeError::MaxDepthExceeded);
    }
    let to_bytes = parse_eip55_or_hex_address(to_hex)?;
    let target = eip55_checksum(&to_bytes);
    let selector_hex = format!("0x{}", hex::encode(&data[..data.len().min(4)]));
    let mut risks = Vec::new();
    if to_bytes == [0u8; 20] {
        risks.push(ReviewRisk {
            severity: RiskSeverity::Critical,
            code: RiskCode::ZeroAddressTarget,
            title: "Zero-address target".into(),
            detail: "Target is 0x0000...0000; funds sent here cannot be recovered.".into(),
            requires_ack: true,
        });
    }
    let sym = token_symbol.unwrap_or("ERC-20");
    let dec = token_decimals.unwrap_or(18);
    if token_decimals.is_none() && !data.is_empty() {
        risks.push(ReviewRisk {
            severity: RiskSeverity::Warning,
            code: RiskCode::UnverifiedTokenDecimals,
            title: "Unverified token decimals".into(),
            detail: "Decimals were not verified from a local registry; verify raw atomic units."
                .into(),
            requires_ack: false,
        });
    }

    if data.is_empty() {
        let native = if chain_id == 137 { "POL" } else { "ETH" };
        let formatted = format_exact_decimal(value_wei, 18, true);
        return Ok(DecodedEvmCall {
            protocol: "Native".into(),
            action: "Transfer".into(),
            summary: format!("Send {formatted} {native} to {target}"),
            selector_hex,
            target: target.clone(),
            counterparty: Some(target),
            amount_atomic: Some(value_wei.to_dec_string()),
            amount_formatted: Some(formatted),
            verified_descriptor: true,
            blind_calldata_warning: false,
            subcalls: Vec::new(),
            risks,
        });
    }

    if data.len() >= 4 {
        let sel: [u8; 4] = data[..4].try_into().expect("4 bytes");
        if sel == SEL_TRANSFER && data.len() == 68 {
            if let (Some(to_a), Some(amt)) =
                (read_abi_address(&data[4..36]), read_abi_u256(&data[36..68]))
            {
                let to_cs = eip55_checksum(&to_a);
                let fmt = format_exact_decimal(amt, dec, true);
                return Ok(DecodedEvmCall {
                    protocol: "ERC-20".into(),
                    action: "Transfer".into(),
                    summary: format!("Transfer {fmt} {sym} to {to_cs}"),
                    selector_hex,
                    target,
                    counterparty: Some(to_cs),
                    amount_atomic: Some(amt.to_dec_string()),
                    amount_formatted: Some(fmt),
                    verified_descriptor: true,
                    blind_calldata_warning: false,
                    subcalls: Vec::new(),
                    risks,
                });
            }
        } else if sel == SEL_APPROVE && data.len() == 68 {
            if let (Some(sp), Some(amt)) =
                (read_abi_address(&data[4..36]), read_abi_u256(&data[36..68]))
            {
                let sp_cs = eip55_checksum(&sp);
                let (act, fmt, sum) = if amt.is_zero() {
                    (
                        "Revoke approval",
                        "0".to_owned(),
                        format!("Revoke {sym} allowance for {sp_cs}"),
                    )
                } else if amt.is_unlimited_approval() {
                    risks.push(ReviewRisk {
                        severity: RiskSeverity::Critical,
                        code: RiskCode::UnlimitedApproval,
                        title: "Unlimited token approval".into(),
                        detail: format!(
                            "Grants {sp_cs} unlimited spending over {sym}. Prefer an exact amount."
                        ),
                        requires_ack: true,
                    });
                    (
                        "Approve spending",
                        "UNLIMITED (uint256.max)".to_owned(),
                        format!("Approve {sp_cs} to spend UNLIMITED (uint256.max) {sym}"),
                    )
                } else {
                    let f = format_exact_decimal(amt, dec, true);
                    (
                        "Approve spending",
                        f.clone(),
                        format!("Approve {sp_cs} to spend {f} {sym}"),
                    )
                };
                return Ok(DecodedEvmCall {
                    protocol: "ERC-20".into(),
                    action: act.into(),
                    summary: sum,
                    selector_hex,
                    target,
                    counterparty: Some(sp_cs),
                    amount_atomic: Some(amt.to_dec_string()),
                    amount_formatted: Some(fmt),
                    verified_descriptor: true,
                    blind_calldata_warning: false,
                    subcalls: Vec::new(),
                    risks,
                });
            }
        } else if sel == SEL_TRANSFER_FROM && data.len() == 100 {
            if let (Some(from_a), Some(to_a), Some(amt)) = (
                read_abi_address(&data[4..36]),
                read_abi_address(&data[36..68]),
                read_abi_u256(&data[68..100]),
            ) {
                let from_cs = eip55_checksum(&from_a);
                let to_cs = eip55_checksum(&to_a);
                let fmt = format_exact_decimal(amt, dec, true);
                return Ok(DecodedEvmCall {
                    protocol: "ERC-20".into(),
                    action: "Transfer from".into(),
                    summary: format!("Transfer {fmt} {sym} from {from_cs} to {to_cs}"),
                    selector_hex,
                    target,
                    counterparty: Some(to_cs),
                    amount_atomic: Some(amt.to_dec_string()),
                    amount_formatted: Some(fmt),
                    verified_descriptor: true,
                    blind_calldata_warning: false,
                    subcalls: Vec::new(),
                    risks,
                });
            }
        } else if sel == SEL_INCREASE_ALLOWANCE && data.len() == 68 {
            if let (Some(sp), Some(amt)) =
                (read_abi_address(&data[4..36]), read_abi_u256(&data[36..68]))
            {
                let sp_cs = eip55_checksum(&sp);
                if amt.is_unlimited_approval() {
                    risks.push(ReviewRisk {
                        severity: RiskSeverity::Critical,
                        code: RiskCode::UnlimitedApproval,
                        title: "Unlimited token approval".into(),
                        detail: format!("Increases {sp_cs} allowance to unlimited {sym}."),
                        requires_ack: true,
                    });
                }
                let fmt = format_exact_decimal(amt, dec, true);
                return Ok(DecodedEvmCall {
                    protocol: "ERC-20".into(),
                    action: "Increase allowance".into(),
                    summary: format!("Increase {sym} allowance for {sp_cs} by {fmt}"),
                    selector_hex,
                    target,
                    counterparty: Some(sp_cs),
                    amount_atomic: Some(amt.to_dec_string()),
                    amount_formatted: Some(fmt),
                    verified_descriptor: true,
                    blind_calldata_warning: false,
                    subcalls: Vec::new(),
                    risks,
                });
            }
        } else if sel == SEL_MULTISEND {
            let pinned = parse_eip55_or_hex_address(SAFE_MULTISEND_CALL_ONLY_V141_HEX)?;
            if to_bytes != pinned {
                return Err(DecodeError::DelegatecallForbidden);
            }
            let packed = decode_abi_multisend_bytes(data)?;
            let raw_calls = decode_multisend_call_only_local(packed)?;
            let mut decoded_subs = Vec::with_capacity(raw_calls.len());
            for sub in raw_calls {
                let sub_val = U256::from_canonical_dec_str(&sub.value_wei)?;
                let sub_bytes = parse_hex_bytes_strict(&sub.data_hex)?;
                let d = decode_evm_calldata_depth(
                    chain_id,
                    &sub.to,
                    sub_val,
                    &sub_bytes,
                    token_symbol,
                    token_decimals,
                    depth + 1,
                )?;
                risks.extend(d.risks.clone());
                decoded_subs.push(d);
            }
            let count = decoded_subs.len();
            return Ok(DecodedEvmCall {
                protocol: "Safe MultiSendCallOnly".into(),
                action: "Atomic batch".into(),
                summary: format!("Execute {count} ordered CALL-only Safe batch steps"),
                selector_hex,
                target,
                counterparty: None,
                amount_atomic: None,
                amount_formatted: None,
                verified_descriptor: decoded_subs.iter().all(|s| s.verified_descriptor),
                blind_calldata_warning: decoded_subs.iter().any(|s| s.blind_calldata_warning),
                subcalls: decoded_subs,
                risks,
            });
        }

        if matches!(
            sel,
            SEL_SET_APPROVAL_FOR_ALL
                | SEL_UPGRADE_TO
                | SEL_UPGRADE_TO_AND_CALL
                | SEL_TRANSFER_OWNERSHIP
                | SEL_ACCEPT_OWNERSHIP
        ) {
            risks.push(ReviewRisk {
                severity: RiskSeverity::Critical,
                code: RiskCode::DangerousSelector,
                title: "High-privilege contract method".into(),
                detail: format!(
                    "Selector {selector_hex} modifies ownership, proxy code, or full approvals."
                ),
                requires_ack: true,
            });
        }
    }

    risks.push(ReviewRisk {
        severity: RiskSeverity::High,
        code: RiskCode::BlindCalldata,
        title: "Unrecognized contract calldata".into(),
        detail: format!(
            "Selector {selector_hex} ({} bytes) has no local clear-signing descriptor.",
            data.len()
        ),
        requires_ack: true,
    });
    Ok(DecodedEvmCall {
        protocol: "Unknown".into(),
        action: "Contract call".into(),
        summary: format!(
            "Unrecognized call ({selector_hex}, {} bytes) to {target}",
            data.len()
        ),
        selector_hex,
        target,
        counterparty: None,
        amount_atomic: Some(value_wei.to_dec_string()),
        amount_formatted: Some(format_exact_decimal(value_wei, 18, true)),
        verified_descriptor: false,
        blind_calldata_warning: true,
        subcalls: Vec::new(),
        risks,
    })
}

/// Pure Safe v1.4.1 transaction input for local EIP-712 hashing & outer delegatecall validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeTxInputCore {
    pub chain_id: u64,
    pub safe_address: String,
    pub to: String,
    pub value_wei: String,
    pub data_hex: String,
    pub operation: u8,
    pub safe_tx_gas: String,
    pub base_gas: String,
    pub gas_price: String,
    pub gas_token: String,
    pub refund_receiver: String,
    pub nonce: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeTxHashesCore {
    pub domain_separator_hex: String,
    pub struct_hash_hex: String,
    pub safe_tx_hash_hex: String,
    pub pinned_multisend_call_only: bool,
}

/// Computes exact Gnosis Safe v1.4.1 EIP-712 `domain_separator`, `struct_hash`, and `safe_tx_hash`,
/// rejecting any outer `DELEGATECALL` (`operation == 1`) unless `to` is the pinned
/// `MultiSendCallOnly v1.4.1` contract (`0x9641d764fc13c8B624c04430C7356C1C7C8102e2`).
pub fn compute_safe_tx_hashes_pure(tx: &SafeTxInputCore) -> Result<SafeTxHashesCore, DecodeError> {
    if tx.operation > 1 {
        return Err(DecodeError::InvalidSafeOperation);
    }
    let safe_addr = parse_eip55_or_hex_address(&tx.safe_address)?;
    if safe_addr == [0u8; 20] {
        return Err(DecodeError::InvalidAddress(
            "Safe address cannot be zero".into(),
        ));
    }
    let to = parse_eip55_or_hex_address(&tx.to)?;
    let pinned_ms = parse_eip55_or_hex_address(SAFE_MULTISEND_CALL_ONLY_V141_HEX)?;
    let pinned_multisend_call_only = to == pinned_ms;
    if tx.operation == 1 && !pinned_multisend_call_only {
        return Err(DecodeError::DelegatecallForbidden);
    }
    let gas_token = parse_eip55_or_hex_address(&tx.gas_token)?;
    let refund = parse_eip55_or_hex_address(&tx.refund_receiver)?;
    let value = U256::from_canonical_dec_str(&tx.value_wei)?;
    let data = parse_hex_bytes_strict(&tx.data_hex)?;
    let stx_gas = U256::from_canonical_dec_str(&tx.safe_tx_gas)?;
    let base_gas = U256::from_canonical_dec_str(&tx.base_gas)?;
    let gas_price = U256::from_canonical_dec_str(&tx.gas_price)?;

    let mut dom_buf = [0u8; 96];
    dom_buf[0..32].copy_from_slice(&SAFE_DOMAIN_SEPARATOR_TYPEHASH);
    dom_buf[32..64].copy_from_slice(&U256::from_u64(tx.chain_id).to_be_bytes());
    dom_buf[64..96].copy_from_slice(&word_addr(&safe_addr));
    let domain = keccak256(&dom_buf);

    let data_hash = keccak256(&data);
    let mut enc = Vec::with_capacity(352);
    for w in [
        SAFE_TX_TYPEHASH,
        word_addr(&to),
        value.to_be_bytes(),
        data_hash,
        U256::from_u64(u64::from(tx.operation)).to_be_bytes(),
        stx_gas.to_be_bytes(),
        base_gas.to_be_bytes(),
        gas_price.to_be_bytes(),
        word_addr(&gas_token),
        word_addr(&refund),
        U256::from_u64(tx.nonce).to_be_bytes(),
    ] {
        enc.extend_from_slice(&w);
    }
    let struct_hash = keccak256(&enc);
    let mut eip712 = [0u8; 66];
    eip712[0] = 0x19;
    eip712[1] = 0x01;
    eip712[2..34].copy_from_slice(&domain);
    eip712[34..66].copy_from_slice(&struct_hash);
    let safe_tx_hash = keccak256(&eip712);

    Ok(SafeTxHashesCore {
        domain_separator_hex: format!("0x{}", hex::encode(domain)),
        struct_hash_hex: format!("0x{}", hex::encode(struct_hash)),
        safe_tx_hash_hex: format!("0x{}", hex::encode(safe_tx_hash)),
        pinned_multisend_call_only,
    })
}

/// Computes human-readable semantic diffs between two revisions of a `ReviewPlanV1`.
pub fn diff_review_plans(old: &ReviewPlanV1, new: &ReviewPlanV1) -> Vec<PlanChangeDiff> {
    let mut diffs = Vec::new();
    if old.revision != new.revision {
        diffs.push(PlanChangeDiff {
            field: "Revision".into(),
            before: format!("rev {}", old.revision),
            after: format!("rev {}", new.revision),
        });
    }
    if old.chain_context.caip2 != new.chain_context.caip2
        || old.chain_context.instance_generation != new.chain_context.instance_generation
    {
        diffs.push(PlanChangeDiff {
            field: "Network / Instance".into(),
            before: format!(
                "{} ({})",
                old.chain_context.caip2, old.chain_context.instance_generation
            ),
            after: format!(
                "{} ({})",
                new.chain_context.caip2, new.chain_context.instance_generation
            ),
        });
    }
    if old.signer_route != new.signer_route {
        diffs.push(PlanChangeDiff {
            field: "Signer".into(),
            before: format!(
                "{} ({})",
                old.signer_route.signer_label, old.signer_route.signer_address
            ),
            after: format!(
                "{} ({})",
                new.signer_route.signer_label, new.signer_route.signer_address
            ),
        });
    }
    match (&old.semantics, &new.semantics) {
        (
            ReviewSemantics::EvmTransfer {
                to_label: old_lbl,
                to_address: old_to,
                amount: old_amt,
                ..
            },
            ReviewSemantics::EvmTransfer {
                to_label: new_lbl,
                to_address: new_to,
                amount: new_amt,
                ..
            },
        ) => {
            if old_to != new_to || old_lbl != new_lbl {
                diffs.push(PlanChangeDiff {
                    field: "Recipient".into(),
                    before: format!("{old_lbl} ({old_to})"),
                    after: format!("{new_lbl} ({new_to})"),
                });
            }
            if old_amt != new_amt {
                let old_disp = old_amt
                    .format_exact()
                    .unwrap_or_else(|_| old_amt.atomic_decimal.clone());
                let new_disp = new_amt
                    .format_exact()
                    .unwrap_or_else(|_| new_amt.atomic_decimal.clone());
                let sym = new_amt
                    .display_symbol
                    .as_deref()
                    .unwrap_or(&new_amt.asset_id);
                diffs.push(PlanChangeDiff {
                    field: "Amount".into(),
                    before: format!("{old_disp} {sym} (atomic {})", old_amt.atomic_decimal),
                    after: format!("{new_disp} {sym} (atomic {})", new_amt.atomic_decimal),
                });
            }
        }
        (a, b) if a != b => {
            diffs.push(PlanChangeDiff {
                field: "Effects".into(),
                before: old.headline.clone(),
                after: new.headline.clone(),
            });
        }
        _ => {}
    }
    if old.max_fees != new.max_fees {
        let fmt_fees = |fees: &[crate::amount::AssetAmount]| {
            fees.iter()
                .map(|f| {
                    let qty = f
                        .format_exact()
                        .unwrap_or_else(|_| f.atomic_decimal.clone());
                    let sym = f.display_symbol.as_deref().unwrap_or(&f.asset_id);
                    format!("{qty} {sym}")
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        diffs.push(PlanChangeDiff {
            field: "Maximum fee".into(),
            before: fmt_fees(&old.max_fees),
            after: fmt_fees(&new.max_fees),
        });
    }
    if old.simulation != new.simulation {
        diffs.push(PlanChangeDiff {
            field: "Simulation".into(),
            before: old.simulation.label.clone(),
            after: new.simulation.label.clone(),
        });
    }
    if old.disclosure != new.disclosure {
        diffs.push(PlanChangeDiff {
            field: "Disclosure".into(),
            before: old.disclosure.becomes_public.clone(),
            after: new.disclosure.becomes_public.clone(),
        });
    }
    if old.risks != new.risks {
        diffs.push(PlanChangeDiff {
            field: "Risks".into(),
            before: format!("{} risk notice(s)", old.risks.len()),
            after: format!("{} risk notice(s)", new.risks.len()),
        });
    }
    diffs
}
