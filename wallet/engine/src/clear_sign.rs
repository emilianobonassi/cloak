//! EF ERC-7730 deterministic Clear-Signing decoder, Ambire post-review mutation guard
//! (bridging `cloak-lean-interop`), Tor/LocalOnly-gated simulation, ERC-20 allowance revoker,
//! and unified EIP-1559 live signing & broadcast (local testchain + Sepolia default, explicit
//! mainnet opt-in).

use crate::{
    action::{digits, hex_address},
    broadcast,
    chain::{self, Erc20, QuorumRpc},
    chains, hardware, http,
    protocol::{Code, Failure},
    safe_vault::{
        SAFE_L2_V141, SAFE_MULTISEND_CALL_ONLY_V141, SAFE_WEBAUTHN_SIGNER_FACTORY_V021,
        decode_multi_send_call_only,
    },
};
use alloy::{
    consensus::{SignableTransaction, TxEip1559, TxEnvelope},
    eips::{BlockId, eip2718::Encodable2718},
    primitives::{Address, B256, Bytes, Signature, TxKind, U256, address, keccak256},
    providers::Provider,
    rpc::types::TransactionRequest,
    signers::{SignerSync, local::PrivateKeySigner},
    sol,
    sol_types::SolCall,
};
use cloak_lean_interop::{
    CryptoPosture,
    clear_sign::{HumanReadableIntent, compute_local_clear_signing_digest},
};
use serde::{Deserialize, Serialize};

pub const MAX_MULTISEND_DEPTH: usize = 3;
const UNLIMITED_FLOOR: U256 = U256::from_limbs([0, 0, 0, 1u64 << 63]);

pub const LIDO_STETH: Address = address!("0xae7ab96520DE3A18E5e111B5EaAb095312D7fE84");
pub const LIDO_WSTETH: Address = address!("0x7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0");
pub const ROCKET_DEPOSIT_POOL: Address = address!("0xDD3f50F8A6CafbE9b31a427582963f465E745AF8");
pub const ROCKET_RETH: Address = address!("0xae78736Cd615f374D3085123A210448E74Fc6393");
pub const COMPOSABLE_COW: Address = address!("0xfdaFc9d1902f4e0b84f65F49f244b32b31013b74");
pub const COW_TWAP_HANDLER: Address = address!("0x6cF1e9cA41f7611dEf408122793c358a3d11E5a5");
pub const MORPHO_BLUE: Address = address!("0xBBBBBbbBBb9cC5e90e3b3Af64bdAF62C37EEFFCb");
pub const ENS_REVERSE_REGISTRAR_MAINNET: Address =
    address!("0xa58E81fe9b61B5c3fE2AFD33CF304c454AbFc7Cb");
pub const ENS_REVERSE_REGISTRAR_SEPOLIA: Address =
    address!("0xA0a1AbcDAe1a2a4A2EF8e9113Ff0e02DD81DC0C6");

sol! {
    interface IClearSignAbi {
        struct ExactInputSingle02 {
            address tokenIn;
            address tokenOut;
            uint24 fee;
            address recipient;
            uint256 amountIn;
            uint256 amountOutMinimum;
            uint160 sqrtPriceLimitX96;
        }
        struct ExactInputSingleV3 {
            address tokenIn;
            address tokenOut;
            uint24 fee;
            address recipient;
            uint256 deadline;
            uint256 amountIn;
            uint256 amountOutMinimum;
            uint160 sqrtPriceLimitX96;
        }
        struct ComposableOrder {
            address handler;
            bytes32 salt;
            bytes staticInput;
        }
        struct MarketParams {
            address loanToken;
            address collateralToken;
            address oracle;
            address irm;
            uint256 lltv;
        }
        function transferFrom(address from, address to, uint256 value) external returns (bool);
        function increaseAllowance(address spender, uint256 addedValue) external returns (bool);
        function permit(address owner, address spender, uint256 value, uint256 deadline, uint8 v, bytes32 r, bytes32 s) external;
        function deposit() external payable;
        function withdraw(uint256 wad) external;
        function submit(address _referral) external payable returns (uint256);
        function wrap(uint256 _stETHAmount) external returns (uint256);
        function unwrap(uint256 _wstETHAmount) external returns (uint256);
        function multiSend(bytes memory transactions) external payable;
        function exactInputSingle(ExactInputSingle02 calldata params) external payable returns (uint256);
        function exactInputSingle(ExactInputSingleV3 calldata params) external payable returns (uint256);
        function execute(bytes calldata commands, bytes[] calldata inputs, uint256 deadline) external payable;
        function setPreSignature(bytes calldata orderUid, bool signed) external;
        function create(ComposableOrder calldata params, bool dispatch) external returns (bytes32);
        function remove(bytes32 singleOrderHash) external;
        function deposit(uint256 assets, address receiver) external returns (uint256);
        function withdraw(uint256 assets, address receiver, address owner) external returns (uint256);
        function redeem(uint256 shares, address receiver, address owner) external returns (uint256);
        function supply(
            MarketParams calldata marketParams,
            uint256 assets,
            uint256 shares,
            address onBehalf,
            bytes calldata data
        ) external returns (uint256, uint256);
        function supplyCollateral(
            MarketParams calldata marketParams,
            uint256 assets,
            address onBehalf,
            bytes calldata data
        ) external;
        function borrow(
            MarketParams calldata marketParams,
            uint256 assets,
            uint256 shares,
            address onBehalf,
            address receiver
        ) external returns (uint256, uint256);
        function repay(
            MarketParams calldata marketParams,
            uint256 assets,
            uint256 shares,
            address onBehalf,
            bytes calldata data
        ) external returns (uint256, uint256);
        function withdrawCollateral(
            MarketParams calldata marketParams,
            uint256 assets,
            address onBehalf,
            address receiver
        ) external;
        function supply(address asset, uint256 amount, address onBehalfOf, uint16 referralCode) external;
        function withdraw(address asset, uint256 amount, address to) external returns (uint256);
        function setAddr(bytes32 node, address a) external;
        function setName(string memory name) external returns (bytes32);
        function setText(bytes32 node, string calldata key, string calldata value) external;
        function setApprovalForAll(address operator, bool approved) external;
        function upgradeTo(address newImplementation) external;
        function upgradeToAndCall(address newImplementation, bytes calldata data) external payable;
        function transferOwnership(address newOwner) external;
        function acceptOwnership() external;
    }
}

pub(crate) fn zero_str() -> String {
    "0".to_owned()
}
pub(crate) fn empty_hex() -> String {
    "0x".to_owned()
}
pub(crate) fn default_true() -> bool {
    true
}
pub(crate) const DEFAULT_GAS_LIMIT: u64 = 65_000;
pub(crate) const DEFAULT_MAX_FEE_WEI: &str = "2000000000";
pub(crate) const DEFAULT_TIP_WEI: &str = "100000000";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskSeverity {
    Info,
    Warning,
    High,
    Critical,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RiskFlag {
    pub severity: RiskSeverity,
    pub code: String,
    pub title: String,
    pub detail: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnsignedEip1559Tx {
    pub chain_id: u64,
    pub nonce: u64,
    pub max_priority_fee_per_gas_wei: String,
    pub max_fee_per_gas_wei: String,
    pub gas_limit: u64,
    pub to: String,
    #[serde(default = "zero_str")]
    pub value_wei: String,
    #[serde(default = "empty_hex")]
    pub data_hex: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ens_name: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedCallIntent {
    pub protocol: String,
    pub action: String,
    pub summary: String,
    pub selector_hex: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spender_or_recipient: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_symbol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_raw: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_formatted: Option<String>,
    pub verified_descriptor: bool,
    pub blind_calldata_warning: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subcalls: Vec<DecodedCallIntent>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClearSignReviewBinding {
    pub chain_id: u64,
    pub tx_signing_hash_hex: String,
    pub tx_fields_digest_hex: String,
    pub local_clear_signing_digest_hex: String,
    pub human_intent: HumanReadableIntent,
    #[serde(default)]
    pub requires_explicit_risk_ack: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulationReport {
    pub status: String,
    pub routed_via_tor: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient_is_contract: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ens_resolved_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revert_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_balance_raw: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_allowance_raw: Option<String>,
    pub outflow_summary: String,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClearSignPreviewRequest {
    pub tx: UnsignedEip1559Tx,
    #[serde(default)]
    pub simulate: bool,
    #[serde(default)]
    pub owner_balance_raw: Option<String>,
    #[serde(default)]
    pub security_profile: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClearSignPreviewResponse {
    pub decoded: DecodedCallIntent,
    pub risks: Vec<RiskFlag>,
    pub binding: ClearSignReviewBinding,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub simulation: Option<SimulationReport>,
    pub requires_explicit_risk_ack: bool,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowanceTargetSpec {
    pub token: String,
    pub spender: String,
    #[serde(default)]
    pub spender_label: Option<String>,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowanceScanRequest {
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub targets: Vec<AllowanceTargetSpec>,
    #[serde(default)]
    pub security_profile: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowanceEntry {
    pub chain_id: u64,
    pub token: String,
    pub token_symbol: String,
    pub token_decimals: u8,
    pub spender: String,
    pub spender_label: String,
    pub allowance_raw: String,
    pub allowance_formatted: String,
    pub is_unlimited: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_balance_raw: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowanceScanResponse {
    pub chain_id: u64,
    pub owner: String,
    pub routed_via_tor: bool,
    pub allowances: Vec<AllowanceEntry>,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowanceRevokeBuildRequest {
    pub chain_id: u64,
    pub token: String,
    pub spender: String,
    #[serde(default)]
    pub nonce: Option<u64>,
    #[serde(default)]
    pub gas_limit: Option<u64>,
    #[serde(default)]
    pub max_fee_per_gas_wei: Option<String>,
    #[serde(default)]
    pub max_priority_fee_per_gas_wei: Option<String>,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub simulate: bool,
    #[serde(default)]
    pub populate_live_params: bool,
    #[serde(default)]
    pub security_profile: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowanceRevokeBuildResponse {
    pub tx: UnsignedEip1559Tx,
    pub preview: ClearSignPreviewResponse,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Eip1559SignAndBroadcastRequest {
    pub tx: UnsignedEip1559Tx,
    pub binding: ClearSignReviewBinding,
    #[serde(default)]
    pub allow_mainnet: bool,
    #[serde(default)]
    pub risk_acknowledged: bool,
    #[serde(default)]
    pub hardware_signature_hex: Option<String>,
    #[serde(default)]
    pub hardware_signer_address: Option<String>,
    #[serde(default)]
    pub security_profile: Option<String>,
    #[serde(default)]
    pub secondary_rpc_url: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Eip1559SignAndBroadcastResponse {
    pub status: String,
    pub chain_id: u64,
    pub tx_hash: String,
    pub signer_address: String,
    pub signer_mode: String,
    pub routed_via_tor: bool,
    pub review_binding_digest_hex: String,
    pub action_summary: String,
}

pub(crate) fn req_addr(
    raw: &str,
    non_zero: bool,
    msg: &'static str,
    place: &'static str,
) -> Result<Address, Failure> {
    hex_address(raw)
        .filter(|a| !non_zero || *a != Address::ZERO)
        .ok_or_else(|| Failure::new(Code::InvalidAddress, msg, place))
}
pub fn parse_hex_bytes(raw: &str) -> Result<Bytes, Failure> {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("0x") {
        return Ok(Bytes::new());
    }
    let body = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .ok_or_else(|| {
            Failure::invalid_request("Hex payload must start with 0x.", "clear_sign hex")
        })?;
    Failure::reject_if(
        !body.len().is_multiple_of(2),
        "Hex payload must have even length.",
        "clear_sign hex_len",
    )?;
    hex::decode(body)
        .map(Bytes::from)
        .map_err(|_| Failure::invalid_request("Malformed hex payload.", "clear_sign hex_dec"))
}
pub fn parse_u256_dec(raw: &str, place: &'static str) -> Result<U256, Failure> {
    digits::<U256>(raw.trim())
        .ok_or_else(|| Failure::invalid_request("Expected base-10 uint256.", place))
}
pub fn enforce_broadcast_chain_gate(chain_id: u64, allow_mainnet: bool) -> Result<(), Failure> {
    match chain_id {
        31_337 | 11_155_111 => Ok(()),
        1 | 42_161 | 137 | 8_453 if allow_mainnet => Ok(()),
        1 | 42_161 | 137 | 8_453 => Err(Failure::rejected(
            "Mainnet broadcast is disabled by default. Enable mainnet opt-in and confirm Clear-Signing first.",
            "clear_sign mainnet_opt_in_required",
        )),
        _ => Err(Failure::invalid_request(
            "Unsupported chain ID for EIP-1559 broadcast.",
            "clear_sign unsupported_chain",
        )),
    }
}
pub fn to_alloy_eip1559(tx: &UnsignedEip1559Tx) -> Result<(TxEip1559, Address, Bytes), Failure> {
    Failure::reject_if(
        tx.chain_id == 0,
        "Chain ID must be greater than zero.",
        "clear_sign chain_id",
    )?;
    Failure::reject_if(
        tx.gas_limit < 21_000,
        "Gas limit must be at least 21,000.",
        "clear_sign gas_limit",
    )?;
    let (to, value, data) = (
        req_addr(
            &tx.to,
            false,
            "Invalid EIP-55 recipient address.",
            "clear_sign to",
        )?,
        parse_u256_dec(&tx.value_wei, "clear_sign value")?,
        parse_hex_bytes(&tx.data_hex)?,
    );
    let max_fee: u128 = parse_u256_dec(&tx.max_fee_per_gas_wei, "clear_sign max_fee")?
        .try_into()
        .map_err(|_| {
            Failure::invalid_request("maxFeePerGas overflows u128.", "clear_sign max_fee")
        })?;
    let tip: u128 = parse_u256_dec(&tx.max_priority_fee_per_gas_wei, "clear_sign tip")?
        .try_into()
        .map_err(|_| {
            Failure::invalid_request("maxPriorityFeePerGas overflows u128.", "clear_sign tip")
        })?;
    Failure::reject_if(
        tip > max_fee,
        "Priority fee exceeds max fee per gas.",
        "clear_sign fee_order",
    )?;
    Ok((
        TxEip1559 {
            chain_id: tx.chain_id,
            nonce: tx.nonce,
            gas_limit: tx.gas_limit,
            max_fee_per_gas: max_fee,
            max_priority_fee_per_gas: tip,
            to: TxKind::Call(to),
            value,
            access_list: Default::default(),
            input: data.clone(),
        },
        to,
        data,
    ))
}
pub fn encode_eip1559_for_signing(tx: &UnsignedEip1559Tx) -> Result<(Vec<u8>, B256), Failure> {
    let (b, _, _) = to_alloy_eip1559(tx)?;
    let mut p = Vec::new();
    b.encode_for_signing(&mut p);
    Ok((p, b.signature_hash()))
}
pub fn tx_fields_digest(tx: &UnsignedEip1559Tx) -> Result<B256, Failure> {
    let (b, to, data) = to_alloy_eip1559(tx)?;
    let mut pre = Vec::with_capacity(180);
    for s in [
        b"cloak/eip1559-fields/v1:".as_slice(),
        &b.chain_id.to_be_bytes(),
        &b.nonce.to_be_bytes(),
        &b.max_priority_fee_per_gas.to_be_bytes(),
        &b.max_fee_per_gas.to_be_bytes(),
        &b.gas_limit.to_be_bytes(),
        to.as_slice(),
        &b.value.to_be_bytes::<32>(),
        keccak256(&data).as_slice(),
    ] {
        pre.extend_from_slice(s);
    }
    Ok(keccak256(&pre))
}
pub fn is_unlimited_approval(amount: U256) -> bool {
    amount >= UNLIMITED_FLOOR
}
pub fn is_dangerous_selector(sel: [u8; 4]) -> bool {
    matches!(
        sel,
        IClearSignAbi::setApprovalForAllCall::SELECTOR
            | IClearSignAbi::upgradeToCall::SELECTOR
            | IClearSignAbi::upgradeToAndCallCall::SELECTOR
            | IClearSignAbi::transferOwnershipCall::SELECTOR
            | IClearSignAbi::acceptOwnershipCall::SELECTOR
    )
}
pub fn format_token_units(amount: U256, decimals: u8) -> String {
    if is_unlimited_approval(amount) {
        return "UNLIMITED (uint256.max)".to_owned();
    }
    if let Ok(u) = u128::try_from(amount) {
        return crate::phase3_swap_ai::format_units_decimal(u, decimals);
    }
    let (s, d) = (amount.to_string(), usize::from(decimals));
    if d == 0 || s.len() <= d {
        return s;
    }
    let (w, f) = s.split_at(s.len() - d);
    let f = f.trim_end_matches('0');
    if f.is_empty() {
        w.to_owned()
    } else {
        format!("{w}.{}", &f[..f.len().min(6)])
    }
}
const KNOWN_CONTRACTS: &[(Address, &str)] = &[
    (chains::COW_VAULT_RELAYER, "CoW VaultRelayer"),
    (COMPOSABLE_COW, "ComposableCoW"),
    (COW_TWAP_HANDLER, "CoW TWAP Handler"),
    (
        SAFE_MULTISEND_CALL_ONLY_V141,
        "Safe MultiSendCallOnly v1.4.1",
    ),
    (SAFE_L2_V141, "SafeL2 v1.4.1"),
    (
        SAFE_WEBAUTHN_SIGNER_FACTORY_V021,
        "SafeWebAuthnSignerFactory v0.2.1",
    ),
    (
        address!("0x000000000022D473030F116dDEE9F6B43aC78BA3"),
        "Uniswap Permit2",
    ),
    (
        address!("0x3fC91A3afd70395Cd496C647d5a6CC9D4B2b7FAD"),
        "Uniswap Universal Router",
    ),
    (MORPHO_BLUE, "Morpho Blue"),
    (
        address!("0x87870Bca3F3fD6335C3F4ce8392D69350B4fA4E2"),
        "Aave v3 Pool",
    ),
    (LIDO_STETH, "Lido stETH"),
    (LIDO_WSTETH, "Lido wstETH"),
    (ROCKET_DEPOSIT_POOL, "Rocket Pool Deposit"),
    (ROCKET_RETH, "Rocket Pool rETH"),
    (crate::stealth::ENS_REGISTRY_ADDRESS, "ENS Registry"),
    (ENS_REVERSE_REGISTRAR_MAINNET, "ENS Reverse Registrar"),
    (
        ENS_REVERSE_REGISTRAR_SEPOLIA,
        "ENS Reverse Registrar (Sepolia)",
    ),
    (chains::ARBITRUM_RELAY_ADAPT, "RAILGUN RelayAdapt"),
    (chains::POLYGON_RELAY_ADAPT, "RAILGUN RelayAdapt"),
];
pub fn token_meta(chain_id: u64, addr: Address) -> Option<(&'static str, u8)> {
    if chain_id == 1 {
        if addr == LIDO_STETH {
            return Some(("stETH", 18));
        }
        if addr == LIDO_WSTETH {
            return Some(("wstETH", 18));
        }
        if addr == ROCKET_RETH {
            return Some(("rETH", 18));
        }
    }
    ["USDC", "WETH", "WPOL"].into_iter().find_map(|sym| {
        crate::real_rails::canonical_token_address(chain_id, sym)
            .filter(|(a, _)| *a == addr)
            .map(|(_, d)| (sym, d))
    })
}
pub fn known_contract_label(chain_id: u64, addr: Address) -> Option<&'static str> {
    token_meta(chain_id, addr).map(|(s, _)| s).or_else(|| {
        KNOWN_CONTRACTS
            .iter()
            .find(|(a, _)| *a == addr)
            .map(|(_, l)| *l)
    })
}
fn risk(severity: RiskSeverity, code: &str, title: &str, detail: impl Into<String>) -> RiskFlag {
    RiskFlag {
        severity,
        code: code.to_owned(),
        title: title.to_owned(),
        detail: detail.into(),
    }
}
fn check_approval_risks(
    amount: U256,
    bal: Option<U256>,
    sym: &str,
    spender: Address,
    risks: &mut Vec<RiskFlag>,
) {
    if is_unlimited_approval(amount) {
        risks.push(risk(
            RiskSeverity::Critical,
            "unlimited_approval",
            "Unlimited token approval",
            format!(
                "Grants {} unlimited spending over your {sym}. Prefer an exact amount.",
                spender.to_checksum(None)
            ),
        ));
    } else if let Some(b) = bal
        && !b.is_zero()
        && amount > b.saturating_mul(U256::from(10u64))
    {
        risks.push(risk(
            RiskSeverity::High,
            "approval_exceeds_10x_balance",
            "Approval exceeds 10× balance",
            format!("Approved {sym} allowance is more than 10× your current balance."),
        ));
    }
}

struct DecodedArm {
    proto: &'static str,
    act: &'static str,
    sum: String,
    who: Option<Address>,
    tsym: Option<&'static str>,
    amt: Option<U256>,
    dec: u8,
}
fn arm(
    proto: &'static str,
    act: &'static str,
    sum: String,
    who: Option<Address>,
    tsym: Option<&'static str>,
    amt: Option<U256>,
    dec: u8,
) -> DecodedArm {
    DecodedArm {
        proto,
        act,
        sum,
        who,
        tsym,
        amt,
        dec,
    }
}

pub fn decode_calldata(
    chain_id: u64,
    to: Address,
    value: U256,
    data: &[u8],
    owner_balance: Option<U256>,
) -> Result<(DecodedCallIntent, Vec<RiskFlag>), Failure> {
    decode_depth(chain_id, to, value, data, owner_balance, 0)
}
fn decode_depth(
    chain_id: u64,
    to: Address,
    value: U256,
    data: &[u8],
    bal: Option<U256>,
    depth: usize,
) -> Result<(DecodedCallIntent, Vec<RiskFlag>), Failure> {
    use IClearSignAbi as Abi;
    let (mut risks, mut subcalls) = (Vec::new(), Vec::new());
    let (target, target_label, selector_hex) = (
        to.to_checksum(None),
        known_contract_label(chain_id, to).map(str::to_owned),
        format!("0x{}", hex::encode(&data[..data.len().min(4)])),
    );
    if to == Address::ZERO {
        risks.push(risk(
            RiskSeverity::Critical,
            "zero_address_target",
            "Zero-address recipient",
            "Target is 0x0000…0000; funds sent here are burned permanently.",
        ));
    }
    let (sym, dec) = token_meta(chain_id, to).unwrap_or(("ERC-20", 18));
    let cs = |a: Address| a.to_checksum(None);
    let fmt = |v: U256, d: u8| format_token_units(v, d);
    let lbl = |a: Address| {
        known_contract_label(chain_id, a)
            .map(str::to_owned)
            .unwrap_or_else(|| cs(a))
    };

    let decoded = if data.is_empty() {
        let native = if chain_id == 137 { "POL" } else { "ETH" };
        Some(arm(
            "Native",
            "Transfer",
            format!("Send {} {native} to {target}", fmt(value, 18)),
            Some(to),
            Some(native),
            Some(value),
            18,
        ))
    } else if data.len() >= 4 {
        match <[u8; 4]>::try_from(&data[..4]).expect("4 bytes") {
            Erc20::transferCall::SELECTOR if data.len() == 68 => {
                Erc20::transferCall::abi_decode_validate(data)
                    .ok()
                    .map(|c| {
                        arm(
                            "ERC-20",
                            "Transfer",
                            format!("Transfer {} {sym} to {}", fmt(c.value, dec), cs(c.to)),
                            Some(c.to),
                            Some(sym),
                            Some(c.value),
                            dec,
                        )
                    })
            }
            Abi::transferFromCall::SELECTOR if data.len() == 100 => {
                Abi::transferFromCall::abi_decode_validate(data)
                    .ok()
                    .map(|c| {
                        arm(
                            "ERC-20",
                            "Transfer from",
                            format!(
                                "Transfer {} {sym} from {} to {}",
                                fmt(c.value, dec),
                                cs(c.from),
                                cs(c.to)
                            ),
                            Some(c.to),
                            Some(sym),
                            Some(c.value),
                            dec,
                        )
                    })
            }
            Erc20::approveCall::SELECTOR if data.len() == 68 => {
                Erc20::approveCall::abi_decode_validate(data).ok().map(|c| {
                    if !c.value.is_zero() {
                        check_approval_risks(c.value, bal, sym, c.spender, &mut risks);
                    }
                    let sp = lbl(c.spender);
                    let (act, sum) = if c.value.is_zero() {
                        (
                            "Revoke approval",
                            format!("Revoke {sym} allowance for {sp}"),
                        )
                    } else {
                        (
                            "Approve spending",
                            format!("Approve {sp} to spend {} {sym}", fmt(c.value, dec)),
                        )
                    };
                    arm(
                        "ERC-20",
                        act,
                        sum,
                        Some(c.spender),
                        Some(sym),
                        Some(c.value),
                        dec,
                    )
                })
            }
            Abi::increaseAllowanceCall::SELECTOR if data.len() == 68 => {
                Abi::increaseAllowanceCall::abi_decode_validate(data)
                    .ok()
                    .map(|c| {
                        check_approval_risks(c.addedValue, bal, sym, c.spender, &mut risks);
                        arm(
                            "ERC-20",
                            "Increase allowance",
                            format!(
                                "Increase {sym} allowance for {} by {}",
                                cs(c.spender),
                                fmt(c.addedValue, dec)
                            ),
                            Some(c.spender),
                            Some(sym),
                            Some(c.addedValue),
                            dec,
                        )
                    })
            }
            Abi::permitCall::SELECTOR if data.len() == 228 => {
                Abi::permitCall::abi_decode_validate(data).ok().map(|c| {
                    check_approval_risks(c.value, bal, sym, c.spender, &mut risks);
                    arm(
                        "ERC-20 Permit",
                        "Permit spending",
                        format!(
                            "Permit {} to spend {} {sym} (deadline {})",
                            cs(c.spender),
                            fmt(c.value, dec),
                            c.deadline
                        ),
                        Some(c.spender),
                        Some(sym),
                        Some(c.value),
                        dec,
                    )
                })
            }
            Abi::deposit_0Call::SELECTOR if data.len() == 4 => {
                let (proto, act, sum, ts) = if to == ROCKET_DEPOSIT_POOL {
                    (
                        "Rocket Pool",
                        "Stake ETH",
                        format!("Stake {} ETH into Rocket Pool rETH", fmt(value, 18)),
                        "ETH",
                    )
                } else {
                    (
                        "WETH",
                        "Wrap ETH",
                        format!("Wrap {} ETH into WETH", fmt(value, 18)),
                        "WETH",
                    )
                };
                Some(arm(proto, act, sum, Some(to), Some(ts), Some(value), 18))
            }
            Abi::withdraw_0Call::SELECTOR if data.len() == 36 => {
                Abi::withdraw_0Call::abi_decode_validate(data)
                    .ok()
                    .map(|c| {
                        arm(
                            "WETH",
                            "Unwrap WETH",
                            format!("Unwrap {} WETH to ETH", fmt(c.wad, 18)),
                            Some(to),
                            Some("WETH"),
                            Some(c.wad),
                            18,
                        )
                    })
            }
            Abi::submitCall::SELECTOR if data.len() == 36 => {
                Abi::submitCall::abi_decode_validate(data).ok().map(|_| {
                    arm(
                        "Lido",
                        "Stake ETH",
                        format!("Stake {} ETH via Lido for stETH", fmt(value, 18)),
                        Some(to),
                        Some("ETH"),
                        Some(value),
                        18,
                    )
                })
            }
            Abi::wrapCall::SELECTOR if data.len() == 36 => {
                Abi::wrapCall::abi_decode_validate(data).ok().map(|c| {
                    arm(
                        "Lido",
                        "Wrap stETH",
                        format!("Wrap {} stETH into wstETH", fmt(c._stETHAmount, 18)),
                        Some(to),
                        Some("stETH"),
                        Some(c._stETHAmount),
                        18,
                    )
                })
            }
            Abi::unwrapCall::SELECTOR if data.len() == 36 => {
                Abi::unwrapCall::abi_decode_validate(data).ok().map(|c| {
                    arm(
                        "Lido",
                        "Unwrap wstETH",
                        format!("Unwrap {} wstETH to stETH", fmt(c._wstETHAmount, 18)),
                        Some(to),
                        Some("wstETH"),
                        Some(c._wstETHAmount),
                        18,
                    )
                })
            }
            Abi::multiSendCall::SELECTOR if to == SAFE_MULTISEND_CALL_ONLY_V141 => {
                Failure::reject_if(
                    depth >= MAX_MULTISEND_DEPTH,
                    "Nested MultiSend depth exceeds safety limit.",
                    "clear_sign multisend_depth",
                )?;
                let c = Abi::multiSendCall::abi_decode_validate(data).map_err(|_| {
                    Failure::rejected("Malformed MultiSendCallOnly payload.", "safe multisend_dec")
                })?;
                for e in decode_multi_send_call_only(&c.transactions)? {
                    let (sd, mut sr) =
                        decode_depth(chain_id, e.to, e.value, &e.data, bal, depth + 1)?;
                    subcalls.push(sd);
                    risks.append(&mut sr);
                }
                Some(arm(
                    "Safe MultiSendCallOnly",
                    "Atomic batch",
                    format!(
                        "Execute atomic batch of {} call(s) (CALL-only, zero delegatecall)",
                        subcalls.len()
                    ),
                    Some(to),
                    None,
                    None,
                    18,
                ))
            }
            Abi::exactInputSingle_0Call::SELECTOR => {
                Abi::exactInputSingle_0Call::abi_decode_validate(data)
                    .ok()
                    .map(|c| {
                        arm(
                            "Uniswap",
                            "Swap",
                            format!("Swap via Uniswap to {}", cs(c.params.recipient)),
                            Some(c.params.recipient),
                            None,
                            Some(c.params.amountIn),
                            18,
                        )
                    })
            }
            Abi::exactInputSingle_1Call::SELECTOR => {
                Abi::exactInputSingle_1Call::abi_decode_validate(data)
                    .ok()
                    .map(|c| {
                        arm(
                            "Uniswap v3",
                            "Swap",
                            format!("Swap via Uniswap v3 to {}", cs(c.params.recipient)),
                            Some(c.params.recipient),
                            None,
                            Some(c.params.amountIn),
                            18,
                        )
                    })
            }
            Abi::executeCall::SELECTOR => {
                Abi::executeCall::abi_decode_validate(data).ok().map(|c| {
                    arm(
                        "Uniswap Universal Router",
                        "Router execute",
                        format!(
                            "Execute {} Universal Router command(s) (deadline {})",
                            c.commands.len(),
                            c.deadline
                        ),
                        Some(to),
                        None,
                        Some(value),
                        18,
                    )
                })
            }
            Abi::setPreSignatureCall::SELECTOR => {
                Abi::setPreSignatureCall::abi_decode_validate(data)
                    .ok()
                    .map(|c| {
                        arm(
                            "CoW Protocol",
                            if c.signed {
                                "Enable CoW order"
                            } else {
                                "Cancel CoW order"
                            },
                            format!(
                                "{} CoW order pre-signature ({} bytes)",
                                if c.signed { "Enable" } else { "Disable" },
                                c.orderUid.len()
                            ),
                            Some(to),
                            None,
                            None,
                            18,
                        )
                    })
            }
            Abi::createCall::SELECTOR => Abi::createCall::abi_decode_validate(data).ok().map(|c| {
                arm(
                    "ComposableCoW",
                    "Standing order",
                    format!(
                        "Create CoW standing order via handler {}",
                        lbl(c.params.handler)
                    ),
                    Some(c.params.handler),
                    None,
                    None,
                    18,
                )
            }),
            Abi::removeCall::SELECTOR if data.len() == 36 => {
                Abi::removeCall::abi_decode_validate(data).ok().map(|c| {
                    arm(
                        "ComposableCoW",
                        "Cancel standing order",
                        format!(
                            "Cancel ComposableCoW standing order {:#x}",
                            c.singleOrderHash
                        ),
                        Some(to),
                        None,
                        None,
                        18,
                    )
                })
            }
            Abi::deposit_1Call::SELECTOR if data.len() == 68 => {
                Abi::deposit_1Call::abi_decode_validate(data).ok().map(|c| {
                    arm(
                        "Morpho / ERC-4626",
                        "Vault deposit",
                        format!(
                            "Deposit {} units into vault for {}",
                            c.assets,
                            cs(c.receiver)
                        ),
                        Some(c.receiver),
                        None,
                        Some(c.assets),
                        18,
                    )
                })
            }
            Abi::withdraw_1Call::SELECTOR if data.len() == 100 => {
                Abi::withdraw_1Call::abi_decode_validate(data)
                    .ok()
                    .map(|c| {
                        arm(
                            "Morpho / ERC-4626",
                            "Vault withdraw",
                            format!("Withdraw {} units to {}", c.assets, cs(c.receiver)),
                            Some(c.receiver),
                            None,
                            Some(c.assets),
                            18,
                        )
                    })
            }
            Abi::redeemCall::SELECTOR if data.len() == 100 => {
                Abi::redeemCall::abi_decode_validate(data).ok().map(|c| {
                    arm(
                        "Morpho / ERC-4626",
                        "Vault redeem",
                        format!("Redeem {} vault shares to {}", c.shares, cs(c.receiver)),
                        Some(c.receiver),
                        None,
                        Some(c.shares),
                        18,
                    )
                })
            }
            Abi::supply_0Call::SELECTOR => {
                Abi::supply_0Call::abi_decode_validate(data).ok().map(|c| {
                    arm(
                        "Morpho Blue",
                        "Market supply",
                        format!(
                            "Supply {} units into Morpho Blue for {}",
                            c.assets,
                            cs(c.onBehalf)
                        ),
                        Some(c.onBehalf),
                        None,
                        Some(c.assets),
                        18,
                    )
                })
            }
            Abi::supplyCollateralCall::SELECTOR => {
                Abi::supplyCollateralCall::abi_decode_validate(data)
                    .ok()
                    .map(|c| {
                        arm(
                            "Morpho Blue",
                            "Supply collateral",
                            format!(
                                "Supply {} collateral units to Morpho Blue for {}",
                                c.assets,
                                cs(c.onBehalf)
                            ),
                            Some(c.onBehalf),
                            None,
                            Some(c.assets),
                            18,
                        )
                    })
            }
            Abi::borrowCall::SELECTOR => Abi::borrowCall::abi_decode_validate(data).ok().map(|c| {
                arm(
                    "Morpho Blue",
                    "Borrow",
                    format!(
                        "Borrow {} loan units from Morpho Blue to {}",
                        c.assets,
                        cs(c.receiver)
                    ),
                    Some(c.receiver),
                    None,
                    Some(c.assets),
                    18,
                )
            }),
            Abi::repayCall::SELECTOR => Abi::repayCall::abi_decode_validate(data).ok().map(|c| {
                arm(
                    "Morpho Blue",
                    "Repay",
                    format!(
                        "Repay {} loan units to Morpho Blue for {}",
                        c.assets,
                        cs(c.onBehalf)
                    ),
                    Some(c.onBehalf),
                    None,
                    Some(c.assets),
                    18,
                )
            }),
            Abi::withdrawCollateralCall::SELECTOR => {
                Abi::withdrawCollateralCall::abi_decode_validate(data)
                    .ok()
                    .map(|c| {
                        arm(
                            "Morpho Blue",
                            "Withdraw collateral",
                            format!(
                                "Withdraw {} collateral units from Morpho Blue to {}",
                                c.assets,
                                cs(c.receiver)
                            ),
                            Some(c.receiver),
                            None,
                            Some(c.assets),
                            18,
                        )
                    })
            }
            Abi::supply_1Call::SELECTOR if data.len() == 132 => {
                Abi::supply_1Call::abi_decode_validate(data).ok().map(|c| {
                    arm(
                        "Aave v3",
                        "Supply",
                        format!(
                            "Supply {} units of {} to Aave v3 for {}",
                            c.amount,
                            cs(c.asset),
                            cs(c.onBehalfOf)
                        ),
                        Some(c.onBehalfOf),
                        None,
                        Some(c.amount),
                        18,
                    )
                })
            }
            Abi::withdraw_2Call::SELECTOR if data.len() == 100 => {
                Abi::withdraw_2Call::abi_decode_validate(data)
                    .ok()
                    .map(|c| {
                        arm(
                            "Aave v3",
                            "Withdraw",
                            format!(
                                "Withdraw {} units of {} from Aave v3 to {}",
                                c.amount,
                                cs(c.asset),
                                cs(c.to)
                            ),
                            Some(c.to),
                            None,
                            Some(c.amount),
                            18,
                        )
                    })
            }
            Abi::setAddrCall::SELECTOR if data.len() == 68 => {
                Abi::setAddrCall::abi_decode_validate(data).ok().map(|c| {
                    arm(
                        "ENS",
                        "Set address",
                        format!("Point ENS node to {}", cs(c.a)),
                        Some(c.a),
                        None,
                        None,
                        18,
                    )
                })
            }
            Abi::setNameCall::SELECTOR => {
                Abi::setNameCall::abi_decode_validate(data).ok().map(|c| {
                    arm(
                        "ENS",
                        "Set primary name",
                        format!("Set primary ENS reverse name to {}", c.name),
                        Some(to),
                        None,
                        None,
                        18,
                    )
                })
            }
            Abi::setTextCall::SELECTOR => {
                Abi::setTextCall::abi_decode_validate(data).ok().map(|c| {
                    arm(
                        "ENS",
                        "Set text record",
                        format!("Set ENS text '{}' = '{}'", c.key, c.value),
                        Some(to),
                        None,
                        None,
                        18,
                    )
                })
            }
            s if is_dangerous_selector(s) => {
                risks.push(risk(
                    RiskSeverity::Critical,
                    "dangerous_admin_or_proxy_call",
                    "High-risk proxy or ownership call",
                    format!("Selector {selector_hex} grants operator approval, upgrades a proxy, or transfers ownership."),
                ));
                Some(arm(
                    "Admin / Proxy",
                    "Privileged call",
                    format!("Privileged selector {selector_hex} on {target}"),
                    Some(to),
                    None,
                    None,
                    18,
                ))
            }
            _ => None,
        }
    } else {
        None
    };

    let (d, verified) = match decoded {
        Some(a) => (a, true),
        None => {
            risks.push(risk(
                RiskSeverity::Critical,
                "unverified_blind_calldata",
                "Unverified blind calldata",
                format!(
                    "Unknown or malformed selector {selector_hex} ({} bytes) for {target}. Verify source before signing.",
                    data.len()
                ),
            ));
            (
                arm(
                    "Unverified Contract",
                    "Blind calldata",
                    format!(
                        "Unverified call {selector_hex} ({} bytes) to {target}",
                        data.len()
                    ),
                    Some(to),
                    None,
                    (!value.is_zero()).then_some(value),
                    18,
                ),
                false,
            )
        }
    };
    Ok((
        DecodedCallIntent {
            protocol: d.proto.into(),
            action: d.act.into(),
            summary: d.sum,
            selector_hex,
            target,
            target_label,
            spender_or_recipient: d.who.map(cs),
            token_symbol: d.tsym.map(str::to_owned),
            amount_raw: d.amt.map(|v| v.to_string()),
            amount_formatted: d
                .amt
                .map(|v| format!("{} {}", fmt(v, d.dec), d.tsym.unwrap_or("units"))),
            verified_descriptor: verified,
            blind_calldata_warning: !verified,
            subcalls,
        },
        risks,
    ))
}

pub fn validate_secondary_rpc_url(
    chain_id: u64,
    raw: Option<&str>,
) -> Result<Option<String>, Failure> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if chain_id == 31_337 && trimmed.starts_with("http://127.0.0.1:") {
        return Ok(Some(trimmed.to_owned()));
    }
    let url = crate::stealth::validate_ccip_gateway_url(trimmed).map_err(|_| {
        Failure::rejected(
            "Secondary RPC URL must be a public HTTPS endpoint (loopback, private IPs, and HTTP are blocked).",
            "clear_sign secondary_rpc_ssrf",
        )
    })?;
    Ok(Some(url.to_string()))
}

impl ClearSignReviewBinding {
    pub fn bind_digest_with_risk(
        chain_id: u64,
        signing_hash: B256,
        fields_digest: B256,
        decoded: &DecodedCallIntent,
        max_fee_wei: String,
        profile: &str,
        requires_explicit_risk_ack: bool,
    ) -> Self {
        let profile_id = if requires_explicit_risk_ack {
            format!("{profile}+risk_ack")
        } else {
            profile.to_owned()
        };
        let intent = HumanReadableIntent {
            action_summary: decoded.summary.clone(),
            chain_id,
            recipient_display: decoded
                .spender_or_recipient
                .clone()
                .unwrap_or_else(|| decoded.target.clone()),
            asset_symbol: decoded
                .token_symbol
                .clone()
                .unwrap_or_else(|| "ETH".to_owned()),
            amount_decimal: decoded.amount_raw.clone().unwrap_or_else(zero_str),
            max_network_fee_wei: max_fee_wei,
            protocol_profile_id: profile_id.clone(),
            crypto_posture: CryptoPosture {
                account_authorization: "ecdsa-secp256k1 / safe-v1.4.1-p256 / usb-hid-hardware"
                    .into(),
                application_proof_and_wrapper: format!("{profile_id} + erc7730-clear-sign"),
                privacy_rail_spend_auth: "rail-agnostic (EOA / PPv2 / RAILGUN / SEAL)".into(),
                note_encryption: "none".into(),
                recovery_and_upgrade_authority: "keychain-hardware-or-safe".into(),
            },
        };
        let local_digest = compute_local_clear_signing_digest(&intent, signing_hash.as_ref());
        Self {
            chain_id,
            tx_signing_hash_hex: format!("{signing_hash:#x}"),
            tx_fields_digest_hex: format!("{fields_digest:#x}"),
            local_clear_signing_digest_hex: format!("0x{}", hex::encode(local_digest)),
            human_intent: intent,
            requires_explicit_risk_ack,
        }
    }
    pub fn bind_digest(
        chain_id: u64,
        signing_hash: B256,
        fields_digest: B256,
        decoded: &DecodedCallIntent,
        max_fee_wei: String,
        profile: &str,
    ) -> Self {
        Self::bind_digest_with_risk(
            chain_id,
            signing_hash,
            fields_digest,
            decoded,
            max_fee_wei,
            profile,
            false,
        )
    }
    pub fn bind_eip1559_with_risk(
        tx: &UnsignedEip1559Tx,
        decoded: &DecodedCallIntent,
        requires_explicit_risk_ack: bool,
    ) -> Result<Self, Failure> {
        let (b, _, _) = to_alloy_eip1559(tx)?;
        Ok(Self::bind_digest_with_risk(
            tx.chain_id,
            b.signature_hash(),
            tx_fields_digest(tx)?,
            decoded,
            U256::from(b.gas_limit)
                .saturating_mul(U256::from(b.max_fee_per_gas))
                .to_string(),
            "cloak-eip1559-erc7730/v1",
            requires_explicit_risk_ack,
        ))
    }
    pub fn bind_eip1559(
        tx: &UnsignedEip1559Tx,
        decoded: &DecodedCallIntent,
    ) -> Result<Self, Failure> {
        Self::bind_eip1559_with_risk(tx, decoded, false)
    }
    pub fn verify_digest_unmutated(
        &self,
        chain_id: u64,
        signing_hash: B256,
        fields_digest: B256,
    ) -> Result<(), Failure> {
        let expected_local = format!(
            "0x{}",
            hex::encode(compute_local_clear_signing_digest(
                &self.human_intent,
                signing_hash.as_ref()
            ))
        );
        let risk_flag_mismatch = self.human_intent.protocol_profile_id.ends_with("+risk_ack")
            != self.requires_explicit_risk_ack;
        let mutated = self.chain_id != chain_id
            || risk_flag_mismatch
            || !self
                .tx_signing_hash_hex
                .eq_ignore_ascii_case(&format!("{signing_hash:#x}"))
            || !self
                .tx_fields_digest_hex
                .eq_ignore_ascii_case(&format!("{fields_digest:#x}"))
            || !self
                .local_clear_signing_digest_hex
                .eq_ignore_ascii_case(&expected_local);
        Failure::reject_if(
            mutated,
            "Transaction mutated after clear-signing review; renewed confirmation required.",
            "clear_sign review_mutation_detected",
        )
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn verify_matches_decoded_intent(
        &self,
        base_profile: &str,
        signing_hash: B256,
        fields_digest: B256,
        decoded: &DecodedCallIntent,
        max_fee_wei: String,
        min_requires_risk_ack: bool,
        mismatch_msg: &'static str,
        mismatch_place: &'static str,
    ) -> Result<bool, Failure> {
        Failure::reject_if(
            min_requires_risk_ack && !self.requires_explicit_risk_ack,
            "Review binding omitted required risk acknowledgment.",
            mismatch_place,
        )?;
        let effective_risk_ack = min_requires_risk_ack || self.requires_explicit_risk_ack;
        let expected = Self::bind_digest_with_risk(
            self.chain_id,
            signing_hash,
            fields_digest,
            decoded,
            max_fee_wei,
            base_profile,
            effective_risk_ack,
        );
        Failure::reject_if(
            self.human_intent != expected.human_intent
                || !self
                    .local_clear_signing_digest_hex
                    .eq_ignore_ascii_case(&expected.local_clear_signing_digest_hex),
            mismatch_msg,
            mismatch_place,
        )?;
        Ok(effective_risk_ack)
    }
    pub fn verify_unmutated(&self, tx: &UnsignedEip1559Tx) -> Result<B256, Failure> {
        let (b, _, _) = to_alloy_eip1559(tx)?;
        let h = b.signature_hash();
        self.verify_digest_unmutated(tx.chain_id, h, tx_fields_digest(tx)?)?;
        Ok(h)
    }
}

pub fn enforce_rpc_privacy_gate(
    chain_id: u64,
    security_profile: Option<&str>,
) -> Result<bool, Failure> {
    let env_profile = std::env::var("CLOAK_SECURITY_PROFILE").ok();
    for raw in [security_profile, env_profile.as_deref()]
        .into_iter()
        .flatten()
    {
        Failure::reject_if(
            raw.trim().to_ascii_lowercase().replace(['-', '_'], "") == "localonly",
            "Local only blocks all RPC simulation, reads, and broadcast.",
            "clear_sign local_only_blocked",
        )?;
    }
    let tor_env_active = std::env::var("CLOAK_WALLET_TOR_ACTIVE")
        .ok()
        .is_some_and(|raw| {
            matches!(
                raw.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes"
            )
        });
    let via_tor = http::has_active_proxy() && tor_env_active;
    Failure::reject_if(
        chain_id != 31_337 && !via_tor,
        "Live RPC simulation, reads, and broadcasts require an active Tor proxy.",
        "clear_sign tor_required",
    )?;
    Ok(via_tor)
}

pub fn decode_revert_reason(data: &[u8]) -> String {
    if data.len() >= 68 && data[..4] == [0x08, 0xc3, 0x79, 0xa0] {
        let len: usize = U256::from_be_slice(&data[36..68]).try_into().unwrap_or(0);
        if 68 + len <= data.len() {
            return String::from_utf8_lossy(&data[68..68 + len]).into_owned();
        }
    }
    if data.len() >= 36 && data[..4] == [0x4e, 0x48, 0x7b, 0x71] {
        return format!("Solidity Panic(0x{:x})", U256::from_be_slice(&data[4..36]));
    }
    "Execution reverted without a readable reason.".to_owned()
}

pub(crate) async fn populate_live_eip1559_fields(
    tx: &mut UnsignedEip1559Tx,
    nonce_set: bool,
    gas_set: bool,
    fees_set: bool,
    default_from: Option<Address>,
    rpc: Option<&QuorumRpc>,
    security_profile: Option<&str>,
) -> Result<(), Failure> {
    let Some(rpc) = rpc else {
        return Ok(());
    };
    if nonce_set && gas_set && fees_set {
        return Ok(());
    }
    enforce_rpc_privacy_gate(tx.chain_id, security_profile)?;
    let from = tx.from.as_deref().and_then(hex_address).or(default_from);
    if !nonce_set && let Some(sender) = from {
        tx.nonce = chain::latest_nonce(rpc.primary(), sender).await?;
    }
    if !fees_set {
        let (max_fee, tip) = chain::fees(rpc.primary()).await?;
        tx.max_fee_per_gas_wei = max_fee.to_string();
        tx.max_priority_fee_per_gas_wei = tip.to_string();
    }
    if !gas_set {
        let (built, to, data) = to_alloy_eip1559(tx)?;
        let mut req = TransactionRequest::default()
            .to(to)
            .value(built.value)
            .input(data.into());
        if let Some(sender) = from {
            req = req.from(sender);
        }
        if let Ok(est) = chain::estimate_gas(rpc.primary(), req).await {
            tx.gas_limit = est.saturating_add(est / 5).max(tx.gas_limit);
        }
    }
    Ok(())
}

fn preview_decoded(
    req: &ClearSignPreviewRequest,
) -> Result<(ClearSignPreviewResponse, TxEip1559, Address, Bytes), Failure> {
    let (built, to, data) = to_alloy_eip1559(&req.tx)?;
    let bal = req
        .owner_balance_raw
        .as_deref()
        .map(|s| parse_u256_dec(s, "clear_sign balance"))
        .transpose()?;
    let (decoded, mut risks) = decode_calldata(req.tx.chain_id, to, built.value, &data, bal)?;
    if let Some(ens) = req.tx.ens_name.as_deref().filter(|s| !s.trim().is_empty())
        && crate::stealth::validate_resolvable_ens_name(ens).is_err()
    {
        risks.push(risk(
            RiskSeverity::High,
            "ens_name_invalid",
            "Malformed ENS name",
            format!("ENS name '{ens}' is not a valid resolvable domain."),
        ));
    }
    let requires_explicit_risk_ack =
        decoded.blind_calldata_warning || risks.iter().any(|r| r.severity >= RiskSeverity::High);
    let binding = ClearSignReviewBinding::bind_eip1559_with_risk(
        &req.tx,
        &decoded,
        requires_explicit_risk_ack,
    )?;
    Ok((
        ClearSignPreviewResponse {
            decoded,
            risks,
            binding,
            simulation: None,
            requires_explicit_risk_ack,
        },
        built,
        to,
        data,
    ))
}

pub fn preview_clear_sign_offline(
    req: &ClearSignPreviewRequest,
) -> Result<ClearSignPreviewResponse, Failure> {
    if req.simulate {
        enforce_rpc_privacy_gate(req.tx.chain_id, req.security_profile.as_deref())?;
    }
    Ok(preview_decoded(req)?.0)
}

pub async fn preview_clear_sign_with_rpc(
    req: &ClearSignPreviewRequest,
    rpc: Option<&QuorumRpc>,
) -> Result<ClearSignPreviewResponse, Failure> {
    let via_tor = if req.simulate {
        enforce_rpc_privacy_gate(req.tx.chain_id, req.security_profile.as_deref())?
    } else {
        false
    };
    let (mut resp, built, to, data) = preview_decoded(req)?;
    if !req.simulate {
        return Ok(resp);
    }
    let rpc = rpc.ok_or_else(|| {
        Failure::invalid_request(
            "Open a wallet session to run live RPC simulation.",
            "clear_sign no_rpc",
        )
    })?;
    let from = req.tx.from.as_deref().and_then(hex_address);
    let mut call_req = TransactionRequest::default()
        .to(to)
        .value(built.value)
        .input(data.clone().into());
    if let Some(f) = from {
        call_req = call_req.from(f);
    }
    let (status, revert_reason) = match rpc.primary().call(call_req).block(BlockId::latest()).await
    {
        Ok(_) => ("ok".to_owned(), None),
        Err(alloy::transports::RpcError::ErrorResp(e)) => {
            let r = e
                .as_revert_data()
                .map(|b| decode_revert_reason(&b))
                .unwrap_or_else(|| e.message.to_string());
            resp.risks.push(risk(
                RiskSeverity::High,
                "simulation_reverted",
                "Transaction simulation reverted",
                r.clone(),
            ));
            ("reverted".to_owned(), Some(r))
        }
        Err(_) => return Err(Failure::network("clear_sign eth_call")),
    };
    let recipient_is_contract = rpc
        .code_at(to, BlockId::latest())
        .await
        .ok()
        .map(|b| !b.is_empty());
    let mut ens_resolved_address = None;
    if let Some(ens) = req.tx.ens_name.as_deref().filter(|s| !s.trim().is_empty())
        && let Ok(rec) = crate::stealth::resolve_ens_over_tor(rpc, ens, None).await
    {
        ens_resolved_address = rec.address.clone();
        if rec.address.as_deref().is_some_and(|a| {
            !a.eq_ignore_ascii_case(
                resp.decoded
                    .spender_or_recipient
                    .as_deref()
                    .unwrap_or(&resp.decoded.target),
            )
        }) {
            resp.risks.push(risk(
                RiskSeverity::Critical,
                "ens_resolution_mismatch",
                "ENS address mismatch",
                format!("ENS {ens} resolved to a different address than the transaction target."),
            ));
        }
    }
    let (mut token_balance_raw, mut current_allowance_raw) = (None, None);
    if let Some(owner) = from
        && let Ok(c) = Erc20::approveCall::abi_decode_validate(&data)
    {
        if let Ok(bal) = rpc
            .read_required(to, Erc20::balanceOfCall { owner }, BlockId::latest())
            .await
        {
            token_balance_raw = Some(bal.to_string());
            if !c.value.is_zero() && !is_unlimited_approval(c.value) {
                check_approval_risks(
                    c.value,
                    Some(bal),
                    token_meta(req.tx.chain_id, to).map_or("ERC-20", |(s, _)| s),
                    c.spender,
                    &mut resp.risks,
                );
            }
        }
        current_allowance_raw = rpc
            .read_required(
                to,
                Erc20::allowanceCall {
                    owner,
                    spender: c.spender,
                },
                BlockId::latest(),
            )
            .await
            .ok()
            .map(|v| v.to_string());
    }
    resp.requires_explicit_risk_ack = resp.decoded.blind_calldata_warning
        || resp.risks.iter().any(|r| r.severity >= RiskSeverity::High);
    resp.binding = ClearSignReviewBinding::bind_eip1559_with_risk(
        &req.tx,
        &resp.decoded,
        resp.requires_explicit_risk_ack,
    )?;
    resp.simulation = Some(SimulationReport {
        status,
        routed_via_tor: via_tor,
        recipient_is_contract,
        ens_resolved_address,
        revert_reason,
        token_balance_raw,
        current_allowance_raw,
        outflow_summary: resp.decoded.summary.clone(),
    });
    Ok(resp)
}

pub fn default_allowance_targets(chain_id: u64) -> Vec<(Address, Address)> {
    let Some((usdc, _)) = crate::real_rails::canonical_token_address(chain_id, "USDC") else {
        return Vec::new();
    };
    vec![
        (usdc, chains::COW_VAULT_RELAYER),
        (usdc, address!("0x000000000022D473030F116dDEE9F6B43aC78BA3")),
        (usdc, address!("0x3fC91A3afd70395Cd496C647d5a6CC9D4B2b7FAD")),
        (usdc, MORPHO_BLUE),
    ]
}

pub async fn scan_allowances(
    chain_id: u64,
    default_owner: Option<Address>,
    rpc: &QuorumRpc,
    req: &AllowanceScanRequest,
) -> Result<AllowanceScanResponse, Failure> {
    let via_tor = enforce_rpc_privacy_gate(chain_id, req.security_profile.as_deref())?;
    let owner = req
        .owner
        .as_deref()
        .map(|r| {
            req_addr(
                r,
                false,
                "Invalid allowance owner address.",
                "allowance owner",
            )
        })
        .transpose()?
        .or(default_owner)
        .ok_or_else(|| Failure::invalid_request("Owner address is required.", "allowance owner"))?;
    let pairs: Vec<(Address, Address, Option<String>)> = if req.targets.is_empty() {
        default_allowance_targets(chain_id)
            .into_iter()
            .map(|(t, s)| (t, s, None))
            .collect()
    } else {
        req.targets
            .iter()
            .map(|t| {
                Ok((
                    req_addr(&t.token, false, "Invalid token address.", "allowance token")?,
                    req_addr(
                        &t.spender,
                        false,
                        "Invalid spender address.",
                        "allowance spender",
                    )?,
                    t.spender_label.clone(),
                ))
            })
            .collect::<Result<Vec<_>, Failure>>()?
    };
    let mut allowances = Vec::new();
    for (token, spender, label) in pairs {
        let allw = rpc
            .read_required(
                token,
                Erc20::allowanceCall { owner, spender },
                BlockId::latest(),
            )
            .await?;
        if allw.is_zero() {
            continue;
        }
        let owner_balance_raw = rpc
            .read_required(token, Erc20::balanceOfCall { owner }, BlockId::latest())
            .await
            .ok()
            .map(|b| b.to_string());
        let (sym, dec) = token_meta(chain_id, token).unwrap_or(("ERC-20", 18));
        allowances.push(AllowanceEntry {
            chain_id,
            token: token.to_checksum(None),
            token_symbol: sym.to_owned(),
            token_decimals: dec,
            spender: spender.to_checksum(None),
            spender_label: label
                .or_else(|| known_contract_label(chain_id, spender).map(str::to_owned))
                .unwrap_or_else(|| spender.to_checksum(None)),
            allowance_raw: allw.to_string(),
            allowance_formatted: format!("{} {sym}", format_token_units(allw, dec)),
            is_unlimited: is_unlimited_approval(allw),
            owner_balance_raw,
        });
    }
    Ok(AllowanceScanResponse {
        chain_id,
        owner: owner.to_checksum(None),
        routed_via_tor: via_tor,
        allowances,
    })
}

pub async fn build_allowance_revoke(
    req: &AllowanceRevokeBuildRequest,
    default_from: Option<Address>,
    rpc: Option<&QuorumRpc>,
) -> Result<AllowanceRevokeBuildResponse, Failure> {
    let (token, spender) = (
        req_addr(
            &req.token,
            true,
            "Valid non-zero token address required.",
            "revoke token",
        )?,
        req_addr(
            &req.spender,
            true,
            "Valid non-zero spender address required.",
            "revoke spender",
        )?,
    );
    let mut tx = UnsignedEip1559Tx {
        chain_id: req.chain_id,
        nonce: req.nonce.unwrap_or(0),
        max_priority_fee_per_gas_wei: req
            .max_priority_fee_per_gas_wei
            .clone()
            .unwrap_or_else(|| DEFAULT_TIP_WEI.to_owned()),
        max_fee_per_gas_wei: req
            .max_fee_per_gas_wei
            .clone()
            .unwrap_or_else(|| DEFAULT_MAX_FEE_WEI.to_owned()),
        gas_limit: req.gas_limit.unwrap_or(DEFAULT_GAS_LIMIT),
        to: token.to_checksum(None),
        value_wei: "0".to_owned(),
        data_hex: format!(
            "0x{}",
            hex::encode(
                Erc20::approveCall {
                    spender,
                    value: U256::ZERO
                }
                .abi_encode()
            )
        ),
        from: req
            .from
            .clone()
            .or_else(|| default_from.map(|a| a.to_checksum(None))),
        ens_name: None,
    };
    if req.simulate || req.populate_live_params {
        populate_live_eip1559_fields(
            &mut tx,
            req.nonce.is_some(),
            req.gas_limit.is_some(),
            req.max_fee_per_gas_wei.is_some() && req.max_priority_fee_per_gas_wei.is_some(),
            default_from,
            rpc,
            req.security_profile.as_deref(),
        )
        .await?;
    }
    let preview = preview_clear_sign_with_rpc(
        &ClearSignPreviewRequest {
            tx: tx.clone(),
            simulate: req.simulate,
            owner_balance_raw: None,
            security_profile: req.security_profile.clone(),
        },
        rpc,
    )
    .await?;
    Ok(AllowanceRevokeBuildResponse { tx, preview })
}

pub async fn sign_and_broadcast_eip1559(
    chain_id: u64,
    rpc: &QuorumRpc,
    local_signer: Option<&PrivateKeySigner>,
    req: &Eip1559SignAndBroadcastRequest,
) -> Result<Eip1559SignAndBroadcastResponse, Failure> {
    Failure::reject_if(
        req.tx.chain_id != chain_id,
        "Transaction chain ID does not match the active wallet network.",
        "clear_sign chain_mismatch",
    )?;
    let via_tor = enforce_rpc_privacy_gate(chain_id, req.security_profile.as_deref())?;
    enforce_broadcast_chain_gate(chain_id, req.allow_mainnet)?;
    let secondary_rpc = validate_secondary_rpc_url(chain_id, req.secondary_rpc_url.as_deref())?;
    let expected = preview_clear_sign_offline(&ClearSignPreviewRequest {
        tx: req.tx.clone(),
        simulate: false,
        owner_balance_raw: None,
        security_profile: None,
    })?;
    let signing_hash = req.binding.verify_unmutated(&req.tx)?;
    let (built, _, _) = to_alloy_eip1559(&req.tx)?;
    let max_fee_wei = U256::from(built.gas_limit)
        .saturating_mul(U256::from(built.max_fee_per_gas))
        .to_string();
    let effective_risk_ack = req.binding.verify_matches_decoded_intent(
        "cloak-eip1559-erc7730/v1",
        signing_hash,
        tx_fields_digest(&req.tx)?,
        &expected.decoded,
        max_fee_wei,
        expected.requires_explicit_risk_ack,
        "Broadcast review binding does not match decoded transaction intent.",
        "clear_sign review_intent_mismatch",
    )?;
    let mut requires_risk_ack = effective_risk_ack;
    if let Some(ens) = req.tx.ens_name.as_deref().filter(|s| !s.trim().is_empty())
        && let Ok(rec) = crate::stealth::resolve_ens_over_tor(rpc, ens, None).await
        && rec.address.as_deref().is_some_and(|a| {
            !a.eq_ignore_ascii_case(
                expected
                    .decoded
                    .spender_or_recipient
                    .as_deref()
                    .unwrap_or(&expected.decoded.target),
            )
        })
    {
        requires_risk_ack = true;
    }
    Failure::reject_if(
        requires_risk_ack && !req.risk_acknowledged,
        "High-risk transaction requires explicit risk acknowledgment before broadcast.",
        "clear_sign risk_ack_required",
    )?;
    let (sig, signer_address, signer_mode) =
        if let Some(sig_hex) = req.hardware_signature_hex.as_deref() {
            let hw_addr_raw = req.hardware_signer_address.as_deref().ok_or_else(|| {
                Failure::invalid_request(
                    "Hardware signer address is required with hardwareSignatureHex.",
                    "clear_sign hw_addr",
                )
            })?;
            let hw_addr = req_addr(
                hw_addr_raw,
                true,
                "Invalid hardware signer address.",
                "clear_sign hw_addr",
            )?;
            let raw = hardware::verify_ecdsa_sig_for_hash(
                hw_addr,
                &signing_hash,
                sig_hex,
                "clear_sign hw_signer_mismatch",
            )?;
            let sig = Signature::from_scalars_and_parity(
                B256::from_slice(&raw[..32]),
                B256::from_slice(&raw[32..64]),
                raw[64] == 28,
            );
            (sig, hw_addr, "usb_hardware")
        } else {
            let signer = local_signer.ok_or_else(|| {
                Failure::invalid_request(
                    "This wallet is read-only. Open a full wallet or provide a hardware signature.",
                    "clear_sign readonly",
                )
            })?;
            let sig = signer
                .sign_hash_sync(&signing_hash)
                .map_err(|_| Failure::internal("clear_sign eoa_sign"))?;
            (sig, signer.address(), "eoa")
        };
    let raw = TxEnvelope::Eip1559(built.into_signed(sig)).encoded_2718();
    let pending = rpc
        .primary()
        .send_raw_transaction(&raw)
        .await
        .map_err(|e| match e {
            alloy::transports::RpcError::ErrorResp(resp) => Failure::rejected(
                format!("The network refused the transaction: {}", resp.message),
                "clear_sign eth_sendRawTransaction",
            ),
            _ => Failure::network("clear_sign eth_sendRawTransaction"),
        })?;
    let tx_hash = *pending.tx_hash();
    let status = match broadcast::confirm_dual_receipt(rpc, secondary_rpc.as_deref(), tx_hash).await
    {
        Ok(_) => "confirmed",
        Err(f) if matches!(f.code, Code::Reverted) => "reverted",
        Err(_) => "submitted",
    };
    Ok(Eip1559SignAndBroadcastResponse {
        status: status.to_owned(),
        chain_id,
        tx_hash: format!("{tx_hash:#x}"),
        signer_address: signer_address.to_checksum(None),
        signer_mode: signer_mode.to_owned(),
        routed_via_tor: via_tor,
        review_binding_digest_hex: req.binding.local_clear_signing_digest_hex.clone(),
        action_summary: expected.decoded.summary,
    })
}

pub async fn broadcast_allowance_revoke(
    chain_id: u64,
    rpc: &QuorumRpc,
    local_signer: Option<&PrivateKeySigner>,
    req: &Eip1559SignAndBroadcastRequest,
) -> Result<Eip1559SignAndBroadcastResponse, Failure> {
    let data = parse_hex_bytes(&req.tx.data_hex)?;
    let call = Erc20::approveCall::abi_decode_validate(&data).map_err(|_| {
        Failure::rejected(
            "Allowance revoke broadcast only accepts ERC-20 approve(spender, 0) transactions.",
            "revoke non_approve_calldata",
        )
    })?;
    Failure::reject_if(
        !call.value.is_zero(),
        "Allowance revoke broadcast requires approve value == 0.",
        "revoke nonzero_amount",
    )?;
    sign_and_broadcast_eip1559(chain_id, rpc, local_signer, req).await
}
