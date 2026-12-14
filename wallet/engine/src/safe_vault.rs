//! Gnosis Safe v1.4.1 (`SafeL2` / `MultiSendCallOnly` / `SafeWebAuthnSigner`),
//! canonical EIP-712 `safeTxHash`, Zodiac Roles v2 `SafePolicyGuard`, social recovery config,
//! atomic exact-amount `approve + deposit` batch builder, and live `execTransaction` execution.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    action::hex_address,
    broadcast,
    chain::{self, Erc20, QuorumRpc},
    clear_sign::{
        ClearSignReviewBinding, DecodedCallIntent, IClearSignAbi, RiskFlag, RiskSeverity,
        decode_calldata, default_true, empty_hex, enforce_broadcast_chain_gate,
        enforce_rpc_privacy_gate, is_unlimited_approval, parse_hex_bytes, parse_u256_dec, req_addr,
        zero_str,
    },
    hardware,
    protocol::{Code, Failure},
};
use alloy::{
    eips::BlockId,
    network::TransactionBuilder,
    primitives::{Address, B256, Bytes, U256, address, b256, keccak256},
    providers::Provider,
    rpc::types::TransactionRequest,
    signers::{SignerSync, local::PrivateKeySigner},
    sol,
    sol_types::SolCall,
};
use serde::{Deserialize, Serialize};

pub const SAFE_L2_V141: Address = address!("0x29fcB43b46531BcA003ddC8FCB67FFE91900C762");
pub const SAFE_MULTISEND_CALL_ONLY_V141: Address =
    address!("0x9641d764fc13c8B624c04430C7356C1C7C8102e2");
pub const SAFE_WEBAUTHN_SIGNER_FACTORY_V021: Address =
    address!("0x1d31F259eE307358a26dFb23EB365939E8641195");
pub const SAFE_DOMAIN_SEPARATOR_TYPEHASH: B256 =
    b256!("0x47e79534a245952e8b16893a336b85a3d9ea9fa8c573f3d803afb92a79469218");
pub const SAFE_TX_TYPEHASH: B256 =
    b256!("0xbb8310d486368db6bd6f849402fdd73ad53d316b5a4b2644ad6efe0f941286d8");
pub const MIN_RECOVERY_DELAY_SECS: u64 = 7 * 86_400;
const MAX_MULTISEND_CALLS: usize = 32;
const MAX_SUBCALL_DATA_BYTES: usize = 128 * 1024;

sol! {
    interface ISafeL2 {
        function nonce() external view returns (uint256);
        function getThreshold() external view returns (uint256);
        function getOwners() external view returns (address[] memory);
        function isOwner(address owner) external view returns (bool);
        function execTransaction(
            address to,
            uint256 value,
            bytes calldata data,
            uint8 operation,
            uint256 safeTxGas,
            uint256 baseGas,
            uint256 gasPrice,
            address gasToken,
            address payable refundReceiver,
            bytes memory signatures
        ) external payable returns (bool success);
    }
}

fn zero_addr() -> String {
    Address::ZERO.to_checksum(None)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultiSendCall {
    pub to: Address,
    pub value: U256,
    pub data: Bytes,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafeTxHashes {
    pub domain: B256,
    pub struct_hash: B256,
    pub safe_tx_hash: B256,
    pub safe_addr: Address,
    pub to: Address,
    pub value: U256,
    pub data: Bytes,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeTxInput {
    pub chain_id: u64,
    pub safe_address: String,
    pub to: String,
    #[serde(default = "zero_str")]
    pub value_wei: String,
    #[serde(default = "empty_hex")]
    pub data_hex: String,
    #[serde(default)]
    pub operation: u8,
    #[serde(default = "zero_str")]
    pub safe_tx_gas: String,
    #[serde(default = "zero_str")]
    pub base_gas: String,
    #[serde(default = "zero_str")]
    pub gas_price: String,
    #[serde(default = "zero_addr")]
    pub gas_token: String,
    #[serde(default = "zero_addr")]
    pub refund_receiver: String,
    pub nonce: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowedTargetSelector {
    pub target: String,
    pub selector_hex: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZodiacDailyCapPolicy {
    pub token: String,
    pub daily_limit_raw: String,
    pub spent_today_raw: String,
    #[serde(default)]
    pub allowed_targets: Vec<AllowedTargetSelector>,
    #[serde(default = "default_true")]
    pub forbid_delegatecall: bool,
    #[serde(default = "default_true")]
    pub forbid_unlimited_approval: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeWebAuthnSignerConfig {
    pub secure_enclave_p256_qx_hex: String,
    pub secure_enclave_p256_qy_hex: String,
    pub factory_address: String,
    pub eip1271_contract_signature_v: u8,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SocialRecoveryConfig {
    pub guardians: Vec<String>,
    pub threshold: u32,
    pub delay_seconds: u64,
}
impl SocialRecoveryConfig {
    pub fn validate(&self) -> Result<(), Failure> {
        Failure::reject_if(
            self.delay_seconds < MIN_RECOVERY_DELAY_SECS,
            "Social recovery cancel window must be at least 7 days.",
            "safe recovery_delay",
        )?;
        Failure::reject_if(
            self.guardians.is_empty()
                || self.threshold == 0
                || (self.threshold as usize) > self.guardians.len(),
            "Invalid social recovery guardian threshold.",
            "safe recovery_threshold",
        )?;
        let mut seen = BTreeSet::new();
        for g in &self.guardians {
            Failure::reject_if(
                !seen.insert(req_addr(
                    g,
                    true,
                    "Invalid or zero social recovery guardian address.",
                    "safe recovery_guardian",
                )?),
                "Duplicate social recovery guardian address.",
                "safe recovery_dup",
            )?;
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafePolicyDecision {
    pub allowed_within_daily_cap: bool,
    pub requires_owner_quorum: bool,
    pub blocked: bool,
    pub signer_tier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeTxPreviewRequest {
    pub safe_tx: SafeTxInput,
    #[serde(default)]
    pub policy: Option<ZodiacDailyCapPolicy>,
    #[serde(default)]
    pub recovery: Option<SocialRecoveryConfig>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeTxPreviewResponse {
    pub domain_separator_hex: String,
    pub struct_hash_hex: String,
    pub safe_tx_hash_hex: String,
    pub decoded: DecodedCallIntent,
    pub risks: Vec<RiskFlag>,
    pub binding: ClearSignReviewBinding,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_decision: Option<SafePolicyDecision>,
    pub requires_explicit_risk_ack: bool,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeStateRequest {
    pub safe_address: String,
    #[serde(default)]
    pub security_profile: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeStateResponse {
    pub chain_id: u64,
    pub safe_address: String,
    pub nonce: u64,
    pub threshold: u64,
    pub owners: Vec<String>,
    pub routed_via_tor: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SafeSignatureInput {
    LocalWallet,
    #[serde(rename_all = "camelCase")]
    Eoa {
        signer: String,
        signature_hex: String,
    },
    #[serde(rename_all = "camelCase")]
    ContractEip1271 {
        signer: String,
        signature_data_hex: String,
    },
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeTxExecuteRequest {
    pub safe_tx: SafeTxInput,
    pub binding: ClearSignReviewBinding,
    #[serde(default)]
    pub signatures: Vec<SafeSignatureInput>,
    #[serde(default)]
    pub policy: Option<ZodiacDailyCapPolicy>,
    #[serde(default)]
    pub allow_mainnet: bool,
    #[serde(default)]
    pub risk_acknowledged: bool,
    #[serde(default)]
    pub security_profile: Option<String>,
    #[serde(default)]
    pub secondary_rpc_url: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeTxExecuteResponse {
    pub status: String,
    pub chain_id: u64,
    pub safe_address: String,
    pub safe_tx_hash_hex: String,
    pub tx_hash: String,
    pub nonce: u64,
    pub signers: Vec<String>,
    pub routed_via_tor: bool,
    pub action_summary: String,
}

fn word_addr(a: Address) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[12..32].copy_from_slice(a.as_slice());
    w
}
pub fn safe_domain_separator(chain_id: u64, safe_address: Address) -> B256 {
    let mut buf = [0u8; 96];
    buf[0..32].copy_from_slice(SAFE_DOMAIN_SEPARATOR_TYPEHASH.as_slice());
    buf[32..64].copy_from_slice(&U256::from(chain_id).to_be_bytes::<32>());
    buf[64..96].copy_from_slice(&word_addr(safe_address));
    keccak256(buf)
}
pub fn compute_safe_tx_hashes(tx: &SafeTxInput) -> Result<SafeTxHashes, Failure> {
    let safe_addr = req_addr(
        &tx.safe_address,
        true,
        "Invalid Safe address.",
        "safe address",
    )?;
    let to = req_addr(&tx.to, false, "Invalid Safe tx target address.", "safe to")?;
    let gas_token = req_addr(
        &tx.gas_token,
        false,
        "Invalid Safe gasToken address.",
        "safe gas_token",
    )?;
    let refund = req_addr(
        &tx.refund_receiver,
        false,
        "Invalid Safe refundReceiver address.",
        "safe refund",
    )?;
    Failure::reject_if(
        tx.operation > 1,
        "Safe operation must be 0 (CALL) or 1 (DELEGATECALL).",
        "safe operation",
    )?;
    let (value, data) = (
        parse_u256_dec(&tx.value_wei, "safe value")?,
        parse_hex_bytes(&tx.data_hex)?,
    );
    let (stx_gas, base_gas, gas_price) = (
        parse_u256_dec(&tx.safe_tx_gas, "safe tx_gas")?,
        parse_u256_dec(&tx.base_gas, "safe base_gas")?,
        parse_u256_dec(&tx.gas_price, "safe gas_price")?,
    );
    let domain = safe_domain_separator(tx.chain_id, safe_addr);
    let mut enc = Vec::with_capacity(352);
    for w in [
        *SAFE_TX_TYPEHASH,
        word_addr(to),
        value.to_be_bytes::<32>(),
        *keccak256(&data),
        U256::from(tx.operation).to_be_bytes::<32>(),
        stx_gas.to_be_bytes::<32>(),
        base_gas.to_be_bytes::<32>(),
        gas_price.to_be_bytes::<32>(),
        word_addr(gas_token),
        word_addr(refund),
        U256::from(tx.nonce).to_be_bytes::<32>(),
    ] {
        enc.extend_from_slice(&w);
    }
    let struct_hash = keccak256(&enc);
    let mut eip712 = [0u8; 66];
    eip712[0] = 0x19;
    eip712[1] = 0x01;
    eip712[2..34].copy_from_slice(domain.as_slice());
    eip712[34..66].copy_from_slice(struct_hash.as_slice());
    Ok(SafeTxHashes {
        domain,
        struct_hash,
        safe_tx_hash: keccak256(eip712),
        safe_addr,
        to,
        value,
        data,
    })
}

pub fn encode_multi_send_call_only(calls: &[MultiSendCall]) -> Result<Bytes, Failure> {
    Failure::reject_if(
        calls.is_empty() || calls.len() > MAX_MULTISEND_CALLS,
        "MultiSendCallOnly batch must contain 1..=32 calls.",
        "safe multisend_count",
    )?;
    let mut packed = Vec::new();
    for c in calls {
        Failure::reject_if(
            c.to == Address::ZERO,
            "MultiSendCallOnly forbids zero-address targets.",
            "safe multisend_zero_to",
        )?;
        Failure::reject_if(
            c.data.len() > MAX_SUBCALL_DATA_BYTES,
            "MultiSendCallOnly subcall data exceeds safety limit.",
            "safe multisend_data_len",
        )?;
        packed.push(0u8);
        packed.extend_from_slice(c.to.as_slice());
        packed.extend_from_slice(&c.value.to_be_bytes::<32>());
        packed.extend_from_slice(&U256::from(c.data.len()).to_be_bytes::<32>());
        packed.extend_from_slice(&c.data);
    }
    Ok(Bytes::from(
        IClearSignAbi::multiSendCall {
            transactions: Bytes::from(packed),
        }
        .abi_encode(),
    ))
}

pub fn decode_multi_send_call_only(packed: &[u8]) -> Result<Vec<MultiSendCall>, Failure> {
    Failure::reject_if(
        packed.is_empty(),
        "Empty MultiSendCallOnly payload.",
        "safe multisend_empty",
    )?;
    let (mut i, mut calls) = (0usize, Vec::new());
    while i < packed.len() {
        Failure::reject_if(
            calls.len() >= MAX_MULTISEND_CALLS,
            "MultiSendCallOnly batch exceeds 32 subcalls.",
            "safe multisend_count",
        )?;
        Failure::reject_if(
            i + 85 > packed.len(),
            "Truncated MultiSendCallOnly header.",
            "safe multisend_truncated",
        )?;
        Failure::reject_if(
            packed[i] != 0,
            "DELEGATECALL (operation != 0) is strictly forbidden inside MultiSendCallOnly batches.",
            "safe delegatecall_forbidden",
        )?;
        let len: usize = U256::from_be_slice(&packed[i + 53..i + 85])
            .try_into()
            .map_err(|_| {
                Failure::rejected(
                    "Invalid MultiSendCallOnly data length.",
                    "safe multisend_len",
                )
            })?;
        Failure::reject_if(
            len > MAX_SUBCALL_DATA_BYTES || i + 85 + len > packed.len(),
            "Truncated or oversized MultiSendCallOnly subcall data.",
            "safe multisend_data",
        )?;
        calls.push(MultiSendCall {
            to: Address::from_slice(&packed[i + 1..i + 21]),
            value: U256::from_be_slice(&packed[i + 21..i + 53]),
            data: Bytes::copy_from_slice(&packed[i + 85..i + 85 + len]),
        });
        i += 85 + len;
    }
    Ok(calls)
}

pub fn build_exact_approve_and_deposit_batch(
    token: Address,
    spender: Address,
    exact_amount: U256,
    deposit_target: Address,
    deposit_value: U256,
    deposit_calldata: Bytes,
    reset_approval_after: bool,
) -> Result<Bytes, Failure> {
    Failure::reject_any(&[
        (
            token == Address::ZERO || spender == Address::ZERO || deposit_target == Address::ZERO,
            "Approve+deposit batch requires non-zero token, spender, and target.",
            "safe batch_zero_addr",
        ),
        (
            exact_amount.is_zero(),
            "Approve+deposit exact amount must be greater than zero.",
            "safe batch_zero_amount",
        ),
        (
            is_unlimited_approval(exact_amount),
            "Unlimited ERC-20 approvals (uint256.max) are strictly forbidden in atomic batches.",
            "safe batch_unlimited_approval",
        ),
    ])?;
    let mut calls = vec![
        MultiSendCall {
            to: token,
            value: U256::ZERO,
            data: Bytes::from(
                Erc20::approveCall {
                    spender,
                    value: exact_amount,
                }
                .abi_encode(),
            ),
        },
        MultiSendCall {
            to: deposit_target,
            value: deposit_value,
            data: deposit_calldata,
        },
    ];
    if reset_approval_after {
        calls.push(MultiSendCall {
            to: token,
            value: U256::ZERO,
            data: Bytes::from(
                Erc20::approveCall {
                    spender,
                    value: U256::ZERO,
                }
                .abi_encode(),
            ),
        });
    }
    encode_multi_send_call_only(&calls)
}

fn is_pinned_multisend(op: u8, to: Address, data: &[u8]) -> Option<Bytes> {
    (op == 1 && to == SAFE_MULTISEND_CALL_ONLY_V141)
        .then(|| {
            IClearSignAbi::multiSendCall::abi_decode_validate(data)
                .ok()
                .map(|c| c.transactions)
        })
        .flatten()
}

fn flatten_multisend_calls(
    calls: Vec<MultiSendCall>,
    depth: usize,
    out: &mut Vec<MultiSendCall>,
) -> Result<(), Failure> {
    Failure::reject_if(
        depth > crate::clear_sign::MAX_MULTISEND_DEPTH,
        "Nested MultiSend depth exceeds safety limit.",
        "safe multisend_depth",
    )?;
    for c in calls {
        if c.to == SAFE_MULTISEND_CALL_ONLY_V141
            && c.data.len() >= 4
            && c.data[..4] == IClearSignAbi::multiSendCall::SELECTOR
        {
            Failure::reject_if(
                !c.value.is_zero(),
                "Nested MultiSendCallOnly container cannot carry ETH value.",
                "safe nested_multisend_value",
            )?;
            let nested =
                IClearSignAbi::multiSendCall::abi_decode_validate(&c.data).map_err(|_| {
                    Failure::rejected(
                        "Malformed nested MultiSendCallOnly payload.",
                        "safe multisend_dec",
                    )
                })?;
            flatten_multisend_calls(
                decode_multi_send_call_only(&nested.transactions)?,
                depth + 1,
                out,
            )?;
        } else {
            Failure::reject_if(
                out.len() >= MAX_MULTISEND_CALLS,
                "Flattened MultiSendCallOnly batch exceeds 32 subcalls.",
                "safe multisend_count",
            )?;
            out.push(c);
        }
    }
    Ok(())
}

enum Erc20SpendAction {
    DirectTransfer(U256),
    Approve(Address, U256),
    IncreaseAllowance(Address, U256),
}

fn decode_erc20_spend_action(data: &[u8]) -> Option<Erc20SpendAction> {
    if let Ok(a) = Erc20::approveCall::abi_decode_validate(data) {
        return Some(Erc20SpendAction::Approve(a.spender, a.value));
    }
    if let Ok(t) = Erc20::transferCall::abi_decode_validate(data) {
        return Some(Erc20SpendAction::DirectTransfer(t.value));
    }
    if let Ok(t) = IClearSignAbi::transferFromCall::abi_decode_validate(data) {
        return Some(Erc20SpendAction::DirectTransfer(t.value));
    }
    if let Ok(ia) = IClearSignAbi::increaseAllowanceCall::abi_decode_validate(data) {
        return Some(Erc20SpendAction::IncreaseAllowance(
            ia.spender,
            ia.addedValue,
        ));
    }
    if let Ok(p) = IClearSignAbi::permitCall::abi_decode_validate(data) {
        return Some(Erc20SpendAction::Approve(p.spender, p.value));
    }
    None
}

fn decode_vault_deposit_amount(data: &[u8]) -> Option<U256> {
    if let Ok(d) = IClearSignAbi::deposit_1Call::abi_decode_validate(data) {
        return Some(d.assets);
    }
    if let Ok(s) = IClearSignAbi::supply_0Call::abi_decode_validate(data) {
        return Some(s.assets);
    }
    if let Ok(s) = IClearSignAbi::supplyCollateralCall::abi_decode_validate(data) {
        return Some(s.assets);
    }
    if let Ok(r) = IClearSignAbi::repayCall::abi_decode_validate(data) {
        return Some(r.assets);
    }
    if let Ok(s) = IClearSignAbi::supply_1Call::abi_decode_validate(data) {
        return Some(s.amount);
    }
    None
}

pub struct SafePolicyGuard;
impl SafePolicyGuard {
    pub fn evaluate(
        h: &SafeTxHashes,
        op: u8,
        decoded: &DecodedCallIntent,
        risks: &[RiskFlag],
        policy: &ZodiacDailyCapPolicy,
    ) -> Result<SafePolicyDecision, Failure> {
        let policy_tok = req_addr(
            &policy.token,
            false,
            "Invalid policy token address.",
            "safe policy_token",
        )?;
        let (daily_limit, spent_today) = (
            parse_u256_dec(&policy.daily_limit_raw, "safe daily_limit")?,
            parse_u256_dec(&policy.spent_today_raw, "safe spent_today")?,
        );
        let deny = |blocked, tier: &str, reason: String| {
            Ok(SafePolicyDecision {
                allowed_within_daily_cap: false,
                requires_owner_quorum: true,
                blocked,
                signer_tier: tier.into(),
                reason: Some(reason),
            })
        };
        let ms = is_pinned_multisend(op, h.to, &h.data);
        if op != 0 && ms.is_none() {
            return deny(true, "blocked_delegatecall", "Arbitrary DELEGATECALL is blocked; only pinned MultiSendCallOnly batches are permitted.".into());
        }
        if policy.forbid_unlimited_approval && risks.iter().any(|r| r.code == "unlimited_approval")
        {
            return deny(
                true,
                "blocked_unlimited_approval",
                "Unlimited ERC-20 approvals are blocked by Zodiac Roles policy.".into(),
            );
        }
        if risks
            .iter()
            .any(|r| r.code == "dangerous_admin_or_proxy_call")
        {
            return deny(true, "blocked_admin_or_proxy_call", "Privileged proxy, ownership, or operator-approval calls are blocked from Touch ID daily-cap execution.".into());
        }
        if decoded.blind_calldata_warning || risks.iter().any(|r| r.severity >= RiskSeverity::High)
        {
            return deny(
                false,
                "owner_quorum_required",
                "High-risk or unverified calldata requires full Safe owner quorum.".into(),
            );
        }
        if policy.allowed_targets.is_empty() {
            return deny(false, "owner_quorum_required", "Zodiac Roles daily cap requires an explicit target and selector allowlist; full Safe owner quorum required.".into());
        }
        if ms.is_some() && !h.value.is_zero() {
            return deny(false, "owner_quorum_required", "Non-zero ETH value on MultiSendCallOnly container requires full Safe owner quorum.".into());
        }
        let initial_depth = usize::from(ms.is_some());
        let initial_calls = match ms {
            Some(packed) => decode_multi_send_call_only(&packed)?,
            None => vec![MultiSendCall {
                to: h.to,
                value: h.value,
                data: h.data.clone(),
            }],
        };
        let mut flat_calls = Vec::new();
        flatten_multisend_calls(initial_calls, initial_depth, &mut flat_calls)?;

        let mut direct_transfers = U256::ZERO;
        let mut approvals_by_spender: BTreeMap<Address, U256> = BTreeMap::new();
        let mut vault_spends_by_target: BTreeMap<Address, U256> = BTreeMap::new();
        for c in &flat_calls {
            let sel = if c.data.len() >= 4 {
                format!("0x{}", hex::encode(&c.data[..4]))
            } else {
                "0x".to_owned()
            };
            if !policy.allowed_targets.iter().any(|a| {
                hex_address(&a.target) == Some(c.to) && a.selector_hex.eq_ignore_ascii_case(&sel)
            }) {
                return deny(
                    false,
                    "owner_quorum_required",
                    format!(
                        "Target {} selector {sel} is outside the Zodiac Roles daily allowlist.",
                        c.to.to_checksum(None)
                    ),
                );
            }
            if policy_tok == Address::ZERO {
                if decode_erc20_spend_action(&c.data).is_some() {
                    return deny(
                        false,
                        "owner_quorum_required",
                        "ERC-20 token spend is outside an ETH-only Zodiac Roles daily cap.".into(),
                    );
                }
                direct_transfers = direct_transfers.saturating_add(c.value);
            } else {
                if !c.value.is_zero() {
                    return deny(
                        false,
                        "owner_quorum_required",
                        "Non-zero native ETH value is outside an ERC-20 Zodiac Roles daily cap."
                            .into(),
                    );
                }
                if c.to == policy_tok {
                    match decode_erc20_spend_action(&c.data) {
                        Some(Erc20SpendAction::DirectTransfer(amt)) => {
                            direct_transfers = direct_transfers.saturating_add(amt);
                        }
                        Some(Erc20SpendAction::Approve(spender, amt)) => {
                            approvals_by_spender
                                .entry(spender)
                                .and_modify(|prev| *prev = (*prev).max(amt))
                                .or_insert(amt);
                        }
                        Some(Erc20SpendAction::IncreaseAllowance(spender, delta)) => {
                            approvals_by_spender
                                .entry(spender)
                                .and_modify(|prev| *prev = prev.saturating_add(delta))
                                .or_insert(delta);
                        }
                        None => {
                            return deny(
                                false,
                                "owner_quorum_required",
                                "Unaccounted call on policy token requires full Safe owner quorum."
                                    .into(),
                            );
                        }
                    }
                } else if decode_erc20_spend_action(&c.data).is_some() {
                    return deny(
                        false,
                        "owner_quorum_required",
                        "ERC-20 spend on a different token is outside this Zodiac Roles daily cap."
                            .into(),
                    );
                } else if let Some(amt) = decode_vault_deposit_amount(&c.data) {
                    vault_spends_by_target
                        .entry(c.to)
                        .and_modify(|prev| *prev = prev.saturating_add(amt))
                        .or_insert(amt);
                } else {
                    return deny(
                        false,
                        "owner_quorum_required",
                        format!(
                            "Unaccounted contract call to {} ({sel}) requires full Safe owner quorum.",
                            c.to.to_checksum(None)
                        ),
                    );
                }
            }
        }
        // Only deduplicate an ERC-20 approve against a vault deposit targeting the SAME spender/vault address.
        // Direct transfers and distinct-spender approvals/vault deposits ALWAYS sum so mixed batches cannot bypass daily caps.
        let mut spenders_and_vaults: BTreeSet<Address> =
            approvals_by_spender.keys().copied().collect();
        spenders_and_vaults.extend(vault_spends_by_target.keys().copied());
        let paired_spend = spenders_and_vaults
            .into_iter()
            .fold(U256::ZERO, |acc, addr| {
                let a = approvals_by_spender
                    .get(&addr)
                    .copied()
                    .unwrap_or(U256::ZERO);
                let v = vault_spends_by_target
                    .get(&addr)
                    .copied()
                    .unwrap_or(U256::ZERO);
                acc.saturating_add(a.max(v))
            });
        let tx_spend = direct_transfers.saturating_add(paired_spend);
        let projected = spent_today.checked_add(tx_spend).unwrap_or(U256::MAX);
        if projected > daily_limit {
            return deny(
                false,
                "owner_quorum_required",
                format!(
                    "Projected daily spend ({projected}) exceeds Zodiac Roles daily cap ({daily_limit}); full owner / hardware quorum required."
                ),
            );
        }
        Ok(SafePolicyDecision {
            allowed_within_daily_cap: true,
            requires_owner_quorum: false,
            blocked: false,
            signer_tier: "touch_id_daily_cap".into(),
            reason: None,
        })
    }
}

pub fn preview_safe_tx(req: &SafeTxPreviewRequest) -> Result<SafeTxPreviewResponse, Failure> {
    if let Some(rec) = &req.recovery {
        rec.validate()?;
    }
    let h = compute_safe_tx_hashes(&req.safe_tx)?;
    Failure::reject_if(
        req.safe_tx.operation != 0
            && is_pinned_multisend(req.safe_tx.operation, h.to, &h.data).is_none(),
        "DELEGATECALL is strictly forbidden except to pinned Safe MultiSendCallOnly v1.4.1.",
        "safe delegatecall_forbidden",
    )?;
    let (decoded, risks) = decode_calldata(req.safe_tx.chain_id, h.to, h.value, &h.data, None)?;
    let policy_decision = req
        .policy
        .as_ref()
        .map(|p| SafePolicyGuard::evaluate(&h, req.safe_tx.operation, &decoded, &risks, p))
        .transpose()?;
    let binding = ClearSignReviewBinding::bind_digest(
        req.safe_tx.chain_id,
        h.safe_tx_hash,
        h.struct_hash,
        &decoded,
        "0".into(),
        "cloak-safe-v1.4.1/v1",
    );
    let requires_explicit_risk_ack = decoded.blind_calldata_warning
        || risks.iter().any(|r| r.severity >= RiskSeverity::High)
        || policy_decision
            .as_ref()
            .is_some_and(|d| d.blocked || d.requires_owner_quorum);
    Ok(SafeTxPreviewResponse {
        domain_separator_hex: format!("{:#x}", h.domain),
        struct_hash_hex: format!("{:#x}", h.struct_hash),
        safe_tx_hash_hex: format!("{:#x}", h.safe_tx_hash),
        decoded,
        risks,
        binding,
        policy_decision,
        requires_explicit_risk_ack,
    })
}

enum PackedEntry {
    Eoa([u8; 65]),
    ContractEip1271(Bytes),
}

/// Packs Gnosis Safe v1.4.1 signatures sorted strictly ascending by owner address.
/// Supports local EOA, external EOA/hardware ECDSA (verified via `ecrecover`), and EIP-1271
/// `SafeWebAuthnSigner` P-256 contract signatures (`v = 0` + dynamic length-prefixed payload).
pub fn pack_safe_signatures(
    safe_tx_hash: B256,
    inputs: &[SafeSignatureInput],
    local_signer: Option<&PrivateKeySigner>,
) -> Result<(Bytes, Vec<Address>), Failure> {
    Failure::reject_if(
        inputs.is_empty(),
        "At least one Safe owner signature is required.",
        "safe no_signatures",
    )?;
    let mut entries: BTreeMap<Address, PackedEntry> = BTreeMap::new();
    for input in inputs {
        let (addr, entry) = match input {
            SafeSignatureInput::LocalWallet => {
                let signer = local_signer.ok_or_else(|| {
                    Failure::invalid_request(
                        "Open a full wallet to sign Safe transactions locally.",
                        "safe readonly",
                    )
                })?;
                let sig = signer
                    .sign_hash_sync(&safe_tx_hash)
                    .map_err(|_| Failure::internal("safe eoa_sign"))?;
                let mut raw = sig.as_bytes();
                if raw[64] < 27 {
                    raw[64] = raw[64].saturating_add(27);
                }
                (signer.address(), PackedEntry::Eoa(raw))
            }
            SafeSignatureInput::Eoa {
                signer,
                signature_hex,
            } => {
                let addr = req_addr(
                    signer,
                    true,
                    "Invalid Safe EOA signer address.",
                    "safe signer_addr",
                )?;
                let raw = hardware::verify_ecdsa_sig_for_hash(
                    addr,
                    &safe_tx_hash,
                    signature_hex,
                    "safe sig_mismatch",
                )?;
                (addr, PackedEntry::Eoa(raw))
            }
            SafeSignatureInput::ContractEip1271 {
                signer,
                signature_data_hex,
            } => {
                let addr = req_addr(
                    signer,
                    true,
                    "Invalid Safe EIP-1271 contract signer address.",
                    "safe eip1271_addr",
                )?;
                let data = parse_hex_bytes(signature_data_hex)?;
                Failure::reject_if(
                    data.is_empty() || data.len() > 4096,
                    "EIP-1271 contract signature payload must be 1..=4096 bytes.",
                    "safe eip1271_len",
                )?;
                (addr, PackedEntry::ContractEip1271(data))
            }
        };
        Failure::reject_if(
            entries.insert(addr, entry).is_some(),
            "Duplicate Safe owner signature detected.",
            "safe duplicate_signer",
        )?;
    }
    let static_len = entries.len() * 65;
    let mut head = Vec::with_capacity(static_len);
    let mut tail = Vec::new();
    let mut signers = Vec::with_capacity(entries.len());
    for (addr, entry) in entries {
        signers.push(addr);
        match entry {
            PackedEntry::Eoa(raw) => head.extend_from_slice(&raw),
            PackedEntry::ContractEip1271(data) => {
                let offset = static_len + tail.len();
                head.extend_from_slice(&word_addr(addr));
                head.extend_from_slice(&U256::from(offset).to_be_bytes::<32>());
                head.push(0u8); // v == 0 -> EIP-1271 contract signature (SafeWebAuthnSigner P-256)
                tail.extend_from_slice(&U256::from(data.len()).to_be_bytes::<32>());
                tail.extend_from_slice(&data);
            }
        }
    }
    head.extend_from_slice(&tail);
    Ok((Bytes::from(head), signers))
}

pub async fn fetch_safe_state(
    chain_id: u64,
    rpc: &QuorumRpc,
    req: &SafeStateRequest,
) -> Result<SafeStateResponse, Failure> {
    let via_tor = enforce_rpc_privacy_gate(chain_id, req.security_profile.as_deref())?;
    let safe_addr = req_addr(
        &req.safe_address,
        true,
        "Invalid Safe address.",
        "safe state_addr",
    )?;
    let at = BlockId::latest();
    let nonce_u256 = rpc
        .read_required(safe_addr, ISafeL2::nonceCall {}, at)
        .await?;
    let thresh_u256 = rpc
        .read_required(safe_addr, ISafeL2::getThresholdCall {}, at)
        .await?;
    let owners = rpc
        .read_required(safe_addr, ISafeL2::getOwnersCall {}, at)
        .await?;
    let nonce: u64 = nonce_u256
        .try_into()
        .map_err(|_| Failure::new(Code::Network, "Safe nonce overflowed u64.", "safe nonce"))?;
    let threshold: u64 = thresh_u256.try_into().map_err(|_| {
        Failure::new(
            Code::Network,
            "Safe threshold overflowed u64.",
            "safe threshold",
        )
    })?;
    Ok(SafeStateResponse {
        chain_id,
        safe_address: safe_addr.to_checksum(None),
        nonce,
        threshold,
        owners: owners.into_iter().map(|a| a.to_checksum(None)).collect(),
        routed_via_tor: via_tor,
    })
}

pub async fn execute_safe_tx(
    chain_id: u64,
    rpc: &QuorumRpc,
    executor_signer: &PrivateKeySigner,
    req: &SafeTxExecuteRequest,
) -> Result<SafeTxExecuteResponse, Failure> {
    Failure::reject_if(
        req.safe_tx.chain_id != chain_id,
        "Safe transaction chain ID does not match active wallet network.",
        "safe chain_mismatch",
    )?;
    let via_tor = enforce_rpc_privacy_gate(chain_id, req.security_profile.as_deref())?;
    enforce_broadcast_chain_gate(chain_id, req.allow_mainnet)?;
    let expected = preview_safe_tx(&SafeTxPreviewRequest {
        safe_tx: req.safe_tx.clone(),
        policy: req.policy.clone(),
        recovery: None,
    })?;
    let h = compute_safe_tx_hashes(&req.safe_tx)?;
    req.binding
        .verify_digest_unmutated(chain_id, h.safe_tx_hash, h.struct_hash)?;
    Failure::reject_if(
        req.binding.human_intent != expected.binding.human_intent
            || !req
                .binding
                .local_clear_signing_digest_hex
                .eq_ignore_ascii_case(&expected.binding.local_clear_signing_digest_hex),
        "Safe execution review binding does not match decoded transaction intent.",
        "safe review_intent_mismatch",
    )?;
    if let Some(dec) = &expected.policy_decision {
        Failure::reject_if(
            dec.blocked,
            "Safe transaction is hard-blocked by Zodiac Roles policy.",
            "safe policy_blocked",
        )?;
    }
    Failure::reject_if(
        expected.requires_explicit_risk_ack && !req.risk_acknowledged,
        "Safe transaction requires explicit risk acknowledgment before execution.",
        "safe risk_ack_required",
    )?;
    let state = fetch_safe_state(
        chain_id,
        rpc,
        &SafeStateRequest {
            safe_address: req.safe_tx.safe_address.clone(),
            security_profile: req.security_profile.clone(),
        },
    )
    .await?;
    Failure::reject_if(
        req.safe_tx.nonce != state.nonce,
        format!(
            "Safe nonce mismatch: tx nonce {} != on-chain nonce {}.",
            req.safe_tx.nonce, state.nonce
        ),
        "safe nonce_mismatch",
    )?;
    let sig_inputs = if req.signatures.is_empty() {
        vec![SafeSignatureInput::LocalWallet]
    } else {
        req.signatures.clone()
    };
    let (packed_sigs, signers) =
        pack_safe_signatures(h.safe_tx_hash, &sig_inputs, Some(executor_signer))?;
    let owner_set: BTreeSet<Address> = state.owners.iter().filter_map(|s| hex_address(s)).collect();
    for s in &signers {
        Failure::reject_if(
            !owner_set.contains(s),
            format!(
                "Signer {} is not an owner of Safe {}.",
                s.to_checksum(None),
                state.safe_address
            ),
            "safe non_owner_signer",
        )?;
    }
    Failure::reject_if(
        (signers.len() as u64) < state.threshold,
        format!(
            "Safe threshold requires {} owner signature(s), got {}.",
            state.threshold,
            signers.len()
        ),
        "safe threshold_not_met",
    )?;
    let call = ISafeL2::execTransactionCall {
        to: h.to,
        value: h.value,
        data: h.data,
        operation: req.safe_tx.operation,
        safeTxGas: parse_u256_dec(&req.safe_tx.safe_tx_gas, "safe tx_gas")?,
        baseGas: parse_u256_dec(&req.safe_tx.base_gas, "safe base_gas")?,
        gasPrice: parse_u256_dec(&req.safe_tx.gas_price, "safe gas_price")?,
        gasToken: req_addr(
            &req.safe_tx.gas_token,
            false,
            "Invalid gasToken.",
            "safe gas_token",
        )?,
        refundReceiver: req_addr(
            &req.safe_tx.refund_receiver,
            false,
            "Invalid refundReceiver.",
            "safe refund",
        )?,
        signatures: packed_sigs,
    };
    let encoded = Bytes::from(call.abi_encode());
    let sim_req = TransactionRequest::default()
        .from(executor_signer.address())
        .to(h.safe_addr)
        .input(encoded.clone().into());
    let sim_out = rpc
        .primary()
        .call(sim_req.clone())
        .block(BlockId::latest())
        .await
        .map_err(|e| match e {
            alloy::transports::RpcError::ErrorResp(resp) => {
                let reason = resp
                    .as_revert_data()
                    .map(|b| crate::clear_sign::decode_revert_reason(&b))
                    .unwrap_or_else(|| resp.message.to_string());
                Failure::rejected(
                    format!("Safe execTransaction simulation reverted: {reason}"),
                    "safe exec_sim_revert",
                )
            }
            _ => Failure::network("safe exec_sim"),
        })?;
    let sim_ok = ISafeL2::execTransactionCall::abi_decode_returns(&sim_out).unwrap_or(false);
    Failure::reject_if(
        !sim_ok,
        "Safe execTransaction simulation returned false; aborting broadcast.",
        "safe exec_sim_false",
    )?;
    let gas_est = chain::estimate_gas(rpc.primary(), sim_req).await?;
    let (max_fee, tip) = chain::fees(rpc.primary()).await?;
    let tx_req = TransactionRequest::default()
        .to(h.safe_addr)
        .input(encoded.into())
        .with_gas_limit(gas_est.saturating_add(gas_est / 4).max(120_000))
        .with_max_fee_per_gas(max_fee)
        .with_max_priority_fee_per_gas(tip);
    let (_, mut pending) =
        chain::broadcast_at_nonce(rpc.primary(), executor_signer, chain_id, vec![tx_req], None)
            .await?;
    let sent = pending
        .pop()
        .ok_or_else(|| Failure::internal("safe broadcast_empty"))?;
    let tx_hash = *sent.tx_hash();
    let status =
        match broadcast::confirm_dual_receipt(rpc, req.secondary_rpc_url.as_deref(), tx_hash).await
        {
            Ok(_) => "confirmed",
            Err(f) if matches!(f.code, Code::Reverted) => "reverted",
            Err(_) => "submitted",
        };
    Ok(SafeTxExecuteResponse {
        status: status.to_owned(),
        chain_id,
        safe_address: state.safe_address,
        safe_tx_hash_hex: format!("{:#x}", h.safe_tx_hash),
        tx_hash: format!("{tx_hash:#x}"),
        nonce: req.safe_tx.nonce,
        signers: signers.into_iter().map(|a| a.to_checksum(None)).collect(),
        routed_via_tor: via_tor,
        action_summary: expected.decoded.summary,
    })
}
