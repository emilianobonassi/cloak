//! Rail-agnostic native local DeFi modules (zero webview, zero `mkcert`):
//! 1. Morpho Earn & Borrow (ERC-4626 vaults + Morpho Blue + atomic Safe `MultiSendCallOnly`)
//! 2. Stake ETH (Lido `stETH`/`wstETH`, Rocket Pool `rETH`)
//! 3. CoW Standing Orders (ComposableCoW TWAP / daily DCA / stop-loss)
//! 4. ENS Manager (Tor-routed forward + reverse lookup & primary name / addr / text updates)

use crate::{
    action::hex_address,
    chain::{Erc20, QuorumRpc},
    chains,
    clear_sign::{
        COMPOSABLE_COW, COW_TWAP_HANDLER, ClearSignPreviewRequest, ClearSignPreviewResponse,
        DEFAULT_GAS_LIMIT, DEFAULT_MAX_FEE_WEI, DEFAULT_TIP_WEI, ENS_REVERSE_REGISTRAR_MAINNET,
        ENS_REVERSE_REGISTRAR_SEPOLIA, IClearSignAbi, LIDO_STETH, LIDO_WSTETH, MORPHO_BLUE,
        ROCKET_DEPOSIT_POOL, ROCKET_RETH, UnsignedEip1559Tx, enforce_rpc_privacy_gate,
        format_token_units, is_unlimited_approval, parse_u256_dec, populate_live_eip1559_fields,
        preview_clear_sign_with_rpc, req_addr,
    },
    protocol::Failure,
    safe_vault::{
        SAFE_MULTISEND_CALL_ONLY_V141, SafeTxInput, SafeTxPreviewRequest, SafeTxPreviewResponse,
        ZodiacDailyCapPolicy, build_exact_approve_and_deposit_batch, preview_safe_tx,
    },
    stealth::{
        ENS_REGISTRY_ADDRESS, IENSRegistry, ens_namehash, resolve_ens_over_tor,
        validate_resolvable_ens_name,
    },
};
use alloy::{
    eips::BlockId,
    primitives::{Address, B256, Bytes, U256, keccak256},
    sol,
    sol_types::{SolCall, SolValue},
};
use serde::{Deserialize, Serialize};

sol! {
    interface IMetaMorphoVault {
        function asset() external view returns (address);
        function balanceOf(address owner) external view returns (uint256);
        function convertToAssets(uint256 shares) external view returns (uint256);
        function previewDeposit(uint256 assets) external view returns (uint256);
    }
    interface IMorphoBlueRead {
        function position(bytes32 id, address user) external view returns (uint256 supplyShares, uint128 borrowShares, uint128 collateral);
    }
    interface ILidoRead {
        function getPooledEthByShares(uint256 _sharesAmount) external view returns (uint256);
    }
    interface IRocketEthRead {
        function getExchangeRate() external view returns (uint256);
    }
    interface IENSReverseResolver {
        function name(bytes32 node) external view returns (string memory);
    }
    struct TwapOrderData {
        address sellToken;
        address buyToken;
        address receiver;
        uint256 partSellAmount;
        uint256 minPartLimit;
        uint256 t0;
        uint256 n;
        uint256 t;
        uint256 span;
        bytes32 appData;
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DefiReadStateRequest {
    pub module: String,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub vault_address: Option<String>,
    #[serde(default)]
    pub morpho_market_id_hex: Option<String>,
    #[serde(default)]
    pub ens_name: Option<String>,
    #[serde(default)]
    pub ens_registry_override: Option<String>,
    #[serde(default)]
    pub security_profile: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DefiStateField {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DefiReadStateResponse {
    pub module: String,
    pub chain_id: u64,
    pub owner: String,
    pub routed_via_tor: bool,
    pub summary: String,
    pub fields: Vec<DefiStateField>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MorphoMarketInput {
    pub loan_token: String,
    pub collateral_token: String,
    pub oracle: String,
    pub irm: String,
    pub lltv_raw: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DefiBuildPlanRequest {
    pub module: String,
    pub action: String,
    pub chain_id: u64,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub receiver: Option<String>,
    #[serde(default)]
    pub safe_address: Option<String>,
    #[serde(default)]
    pub safe_nonce: u64,
    #[serde(default)]
    pub safe_policy: Option<ZodiacDailyCapPolicy>,
    #[serde(default)]
    pub reset_approval_after: bool,
    // Morpho fields
    #[serde(default)]
    pub vault_address: Option<String>,
    #[serde(default)]
    pub asset_token: Option<String>,
    #[serde(default)]
    pub amount_raw: Option<String>,
    #[serde(default)]
    pub market: Option<MorphoMarketInput>,
    // CoW standing order fields
    #[serde(default)]
    pub sell_token: Option<String>,
    #[serde(default)]
    pub buy_token: Option<String>,
    #[serde(default)]
    pub part_sell_amount_raw: Option<String>,
    #[serde(default)]
    pub min_part_limit_raw: Option<String>,
    #[serde(default)]
    pub start_time_unix: Option<u64>,
    #[serde(default)]
    pub num_parts: Option<u64>,
    #[serde(default)]
    pub frequency_seconds: Option<u64>,
    #[serde(default)]
    pub span_seconds: Option<u64>,
    #[serde(default)]
    pub order_hash_hex: Option<String>,
    // ENS fields
    #[serde(default)]
    pub ens_name: Option<String>,
    #[serde(default)]
    pub ens_resolver: Option<String>,
    #[serde(default)]
    pub ens_target_address: Option<String>,
    #[serde(default)]
    pub ens_text_key: Option<String>,
    #[serde(default)]
    pub ens_text_value: Option<String>,
    // Optional EIP-1559 overrides & simulation
    #[serde(default)]
    pub nonce: Option<u64>,
    #[serde(default)]
    pub gas_limit: Option<u64>,
    #[serde(default)]
    pub max_fee_per_gas_wei: Option<String>,
    #[serde(default)]
    pub max_priority_fee_per_gas_wei: Option<String>,
    #[serde(default)]
    pub simulate: bool,
    #[serde(default)]
    pub populate_live_params: bool,
    #[serde(default)]
    pub security_profile: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DefiBuildPlanResponse {
    pub module: String,
    pub action: String,
    pub execution_mode: String,
    pub atomic_batch: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx: Option<UnsignedEip1559Tx>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear_sign_preview: Option<ClearSignPreviewResponse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safe_tx: Option<SafeTxInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safe_preview: Option<SafeTxPreviewResponse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_hash_hex: Option<String>,
    pub notes: Vec<String>,
}

fn field(label: &str, value: impl Into<String>) -> DefiStateField {
    DefiStateField {
        label: label.to_owned(),
        value: value.into(),
    }
}

fn parse_b256(raw: &str, place: &'static str) -> Result<B256, Failure> {
    let bytes = crate::clear_sign::parse_hex_bytes(raw)?;
    Failure::reject_if(
        bytes.len() != 32,
        "Expected 32-byte 0x-prefixed hex value.",
        place,
    )?;
    Ok(B256::from_slice(&bytes))
}

fn require_pos_exact(raw: Option<&str>, place: &'static str) -> Result<U256, Failure> {
    let amt = parse_u256_dec(raw.unwrap_or(""), place)?;
    Failure::reject_if(amt.is_zero(), "Amount must be greater than zero.", place)?;
    Failure::reject_if(
        is_unlimited_approval(amt),
        "Unlimited amounts are rejected; enter an exact amount.",
        place,
    )?;
    Ok(amt)
}

fn parse_market(m: Option<&MorphoMarketInput>) -> Result<IClearSignAbi::MarketParams, Failure> {
    let m = m.ok_or_else(|| {
        Failure::invalid_request(
            "Morpho Blue market parameters are required.",
            "morpho market",
        )
    })?;
    Ok(IClearSignAbi::MarketParams {
        loanToken: req_addr(
            &m.loan_token,
            true,
            "Invalid Morpho loanToken.",
            "morpho loan",
        )?,
        collateralToken: req_addr(
            &m.collateral_token,
            true,
            "Invalid Morpho collateralToken.",
            "morpho collat",
        )?,
        oracle: req_addr(&m.oracle, true, "Invalid Morpho oracle.", "morpho oracle")?,
        irm: req_addr(&m.irm, true, "Invalid Morpho IRM.", "morpho irm")?,
        lltv: parse_u256_dec(&m.lltv_raw, "morpho lltv")?,
    })
}

pub async fn resolve_ens_reverse_name(
    rpc: &QuorumRpc,
    addr: Address,
    registry_override: Option<Address>,
) -> Option<String> {
    let reverse_domain = format!("{}.addr.reverse", hex::encode(addr.as_slice()));
    let node = ens_namehash(&reverse_domain).ok()?;
    let reg = registry_override.unwrap_or(ENS_REGISTRY_ADDRESS);
    let resolver = rpc
        .read_required(reg, IENSRegistry::resolverCall { node }, BlockId::latest())
        .await
        .ok()?;
    if resolver == Address::ZERO {
        return None;
    }
    let name = rpc
        .read_required(
            resolver,
            IENSReverseResolver::nameCall { node },
            BlockId::latest(),
        )
        .await
        .ok()?;
    (!name.trim().is_empty()).then_some(name)
}

pub async fn read_defi_state(
    chain_id: u64,
    default_owner: Option<Address>,
    rpc: &QuorumRpc,
    req: &DefiReadStateRequest,
) -> Result<DefiReadStateResponse, Failure> {
    let via_tor = enforce_rpc_privacy_gate(chain_id, req.security_profile.as_deref())?;
    let owner = req
        .owner
        .as_deref()
        .map(|s| req_addr(s, true, "Invalid owner address.", "defi owner"))
        .transpose()?
        .or(default_owner)
        .ok_or_else(|| Failure::invalid_request("Owner address is required.", "defi owner"))?;
    let at = BlockId::latest();
    let mut fields = Vec::new();
    let summary = match req.module.trim().to_ascii_lowercase().as_str() {
        "morpho" => {
            if let Some(v_raw) = req
                .vault_address
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                let vault = req_addr(
                    v_raw,
                    true,
                    "Invalid MetaMorpho vault address.",
                    "morpho vault",
                )?;
                let shares = rpc
                    .read_required(vault, IMetaMorphoVault::balanceOfCall { owner }, at)
                    .await?;
                let assets = rpc
                    .read_required(vault, IMetaMorphoVault::convertToAssetsCall { shares }, at)
                    .await
                    .unwrap_or(U256::ZERO);
                if let Ok(asset) = rpc
                    .read_required(vault, IMetaMorphoVault::assetCall {}, at)
                    .await
                {
                    fields.push(field("Vault asset", asset.to_checksum(None)));
                }
                fields.push(field("Vault shares", shares.to_string()));
                fields.push(field("Underlying assets (raw)", assets.to_string()));
                format!("Morpho vault position loaded ({shares} shares)")
            } else if let Some(id_hex) = req
                .morpho_market_id_hex
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                let id = parse_b256(id_hex, "morpho market_id")?;
                let pos = rpc
                    .read_required(
                        MORPHO_BLUE,
                        IMorphoBlueRead::positionCall { id, user: owner },
                        at,
                    )
                    .await?;
                fields.push(field("Supply shares", pos.supplyShares.to_string()));
                fields.push(field("Borrow shares", pos.borrowShares.to_string()));
                fields.push(field("Collateral (raw)", pos.collateral.to_string()));
                "Morpho Blue borrow/collateral position loaded".to_owned()
            } else {
                return Err(Failure::invalid_request(
                    "Provide vaultAddress or morphoMarketIdHex for Morpho read.",
                    "morpho read",
                ));
            }
        }
        "stake_eth" => {
            let eth_bal = rpc.eth_balance(owner, at).await?;
            fields.push(field(
                "ETH balance",
                format!("{} ETH", format_token_units(eth_bal, 18)),
            ));
            if chain_id == 1 {
                if let Ok(st) = rpc
                    .read_required(LIDO_STETH, Erc20::balanceOfCall { owner }, at)
                    .await
                {
                    fields.push(field(
                        "Lido stETH",
                        format!("{} stETH", format_token_units(st, 18)),
                    ));
                }
                if let Ok(wst) = rpc
                    .read_required(LIDO_WSTETH, Erc20::balanceOfCall { owner }, at)
                    .await
                {
                    fields.push(field(
                        "Lido wstETH",
                        format!("{} wstETH", format_token_units(wst, 18)),
                    ));
                }
                if let Ok(reth) = rpc
                    .read_required(ROCKET_RETH, Erc20::balanceOfCall { owner }, at)
                    .await
                {
                    fields.push(field(
                        "Rocket Pool rETH",
                        format!("{} rETH", format_token_units(reth, 18)),
                    ));
                }
                if let Ok(rate) = rpc
                    .read_required(
                        LIDO_STETH,
                        ILidoRead::getPooledEthBySharesCall {
                            _sharesAmount: U256::from(1_000_000_000_000_000_000u128),
                        },
                        at,
                    )
                    .await
                {
                    fields.push(field("1 wstETH ≈ stETH", format_token_units(rate, 18)));
                }
                if let Ok(rate) = rpc
                    .read_required(ROCKET_RETH, IRocketEthRead::getExchangeRateCall {}, at)
                    .await
                {
                    fields.push(field("1 rETH ≈ ETH", format_token_units(rate, 18)));
                }
            }
            if !matches!(chain_id, 1 | 31_337) {
                fields.push(field(
                    "Staking availability",
                    "Ethereum Mainnet (Chain 1) and Local Test Chain (31337) only",
                ));
            }
            format!(
                "Staking balances loaded ({} ETH available)",
                format_token_units(eth_bal, 18)
            )
        }
        "cow_orders" => {
            fields.push(field("ComposableCoW", COMPOSABLE_COW.to_checksum(None)));
            fields.push(field("TWAP Handler", COW_TWAP_HANDLER.to_checksum(None)));
            fields.push(field(
                "CoW VaultRelayer",
                chains::COW_VAULT_RELAYER.to_checksum(None),
            ));
            "CoW standing order contracts verified".to_owned()
        }
        "ens" => {
            let reg_override = req
                .ens_registry_override
                .as_deref()
                .map(|s| req_addr(s, true, "Invalid ENS registry override.", "ens registry"))
                .transpose()?;
            if let Some(name) = req.ens_name.as_deref().filter(|s| !s.trim().is_empty()) {
                let rec = resolve_ens_over_tor(rpc, name, reg_override).await?;
                fields.push(field("ENS name", rec.name.clone()));
                fields.push(field("Resolver", rec.resolver.clone()));
                fields.push(field(
                    "Resolved address",
                    rec.address.clone().unwrap_or_else(|| "Not set".into()),
                ));
                if let Some(st) = rec.stealth_meta_address {
                    fields.push(field("ERC-5564 stealth", st));
                }
            }
            let primary = resolve_ens_reverse_name(rpc, owner, reg_override).await;
            fields.push(field(
                "Primary reverse name",
                primary.clone().unwrap_or_else(|| "Not set".into()),
            ));
            primary.map_or_else(
                || "ENS lookup complete (no primary name set)".to_owned(),
                |n| format!("Primary ENS name: {n}"),
            )
        }
        _ => {
            return Err(Failure::invalid_request(
                "Unsupported DeFi module. Use morpho, stake_eth, cow_orders, or ens.",
                "defi module",
            ));
        }
    };
    Ok(DefiReadStateResponse {
        module: req.module.trim().to_ascii_lowercase(),
        chain_id,
        owner: owner.to_checksum(None),
        routed_via_tor: via_tor,
        summary,
        fields,
    })
}

pub async fn build_defi_plan(
    req: &DefiBuildPlanRequest,
    default_from: Option<Address>,
    rpc: Option<&QuorumRpc>,
) -> Result<DefiBuildPlanResponse, Failure> {
    let module = req.module.trim().to_ascii_lowercase();
    let action = req.action.trim().to_ascii_lowercase();
    let safe_addr = req
        .safe_address
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| req_addr(s, true, "Invalid Safe address.", "defi safe_addr"))
        .transpose()?;
    let actor = safe_addr
        .or_else(|| req.from.as_deref().and_then(hex_address))
        .or(default_from)
        .ok_or_else(|| {
            Failure::invalid_request(
                "Provide a wallet/from address or safeAddress.",
                "defi actor",
            )
        })?;
    let receiver = req
        .receiver
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| req_addr(s, true, "Invalid receiver address.", "defi receiver"))
        .transpose()?
        .unwrap_or(actor);

    let mut notes = Vec::new();
    let mut order_hash_hex = None;
    let mut approve_pair: Option<(Address, Address, U256)> = None;

    let (target, value_wei, calldata) = match (module.as_str(), action.as_str()) {
        ("morpho", "earn_deposit") => {
            let vault = req_addr(
                req.vault_address.as_deref().unwrap_or(""),
                true,
                "Valid Morpho vault address required.",
                "morpho vault",
            )?;
            let amt = require_pos_exact(req.amount_raw.as_deref(), "morpho amount")?;
            if let Some(tok_raw) = req.asset_token.as_deref().filter(|s| !s.trim().is_empty()) {
                let tok = req_addr(tok_raw, true, "Invalid Morpho asset token.", "morpho asset")?;
                approve_pair = Some((tok, vault, amt));
            }
            let cd = Bytes::from(
                IClearSignAbi::deposit_1Call {
                    assets: amt,
                    receiver,
                }
                .abi_encode(),
            );
            (vault, U256::ZERO, cd)
        }
        ("morpho", "earn_withdraw") => {
            let vault = req_addr(
                req.vault_address.as_deref().unwrap_or(""),
                true,
                "Valid Morpho vault address required.",
                "morpho vault",
            )?;
            let amt = require_pos_exact(req.amount_raw.as_deref(), "morpho amount")?;
            let cd = Bytes::from(
                IClearSignAbi::withdraw_1Call {
                    assets: amt,
                    receiver,
                    owner: actor,
                }
                .abi_encode(),
            );
            (vault, U256::ZERO, cd)
        }
        ("morpho", "blue_supply_collateral") => {
            let market = parse_market(req.market.as_ref())?;
            let amt = require_pos_exact(req.amount_raw.as_deref(), "morpho collateral")?;
            approve_pair = Some((market.collateralToken, MORPHO_BLUE, amt));
            let cd = Bytes::from(
                IClearSignAbi::supplyCollateralCall {
                    marketParams: market,
                    assets: amt,
                    onBehalf: receiver,
                    data: Bytes::new(),
                }
                .abi_encode(),
            );
            (MORPHO_BLUE, U256::ZERO, cd)
        }
        ("morpho", "blue_borrow") => {
            let market = parse_market(req.market.as_ref())?;
            let amt = require_pos_exact(req.amount_raw.as_deref(), "morpho borrow")?;
            let cd = Bytes::from(
                IClearSignAbi::borrowCall {
                    marketParams: market,
                    assets: amt,
                    shares: U256::ZERO,
                    onBehalf: actor,
                    receiver,
                }
                .abi_encode(),
            );
            (MORPHO_BLUE, U256::ZERO, cd)
        }
        ("morpho", "blue_repay") => {
            let market = parse_market(req.market.as_ref())?;
            let amt = require_pos_exact(req.amount_raw.as_deref(), "morpho repay")?;
            approve_pair = Some((market.loanToken, MORPHO_BLUE, amt));
            let cd = Bytes::from(
                IClearSignAbi::repayCall {
                    marketParams: market,
                    assets: amt,
                    shares: U256::ZERO,
                    onBehalf: receiver,
                    data: Bytes::new(),
                }
                .abi_encode(),
            );
            (MORPHO_BLUE, U256::ZERO, cd)
        }
        ("morpho", "blue_withdraw_collateral") => {
            let market = parse_market(req.market.as_ref())?;
            let amt = require_pos_exact(req.amount_raw.as_deref(), "morpho withdraw_collateral")?;
            let cd = Bytes::from(
                IClearSignAbi::withdrawCollateralCall {
                    marketParams: market,
                    assets: amt,
                    onBehalf: actor,
                    receiver,
                }
                .abi_encode(),
            );
            (MORPHO_BLUE, U256::ZERO, cd)
        }
        ("stake_eth", act) => {
            Failure::reject_if(
                !matches!(req.chain_id, 1 | 31_337),
                "Lido and Rocket Pool ETH staking is only available on Ethereum Mainnet (Chain 1) or Local Test Chain (31337). Switch networks before staking to avoid burning funds.",
                "stake unsupported_chain",
            )?;
            match act {
                "lido_stake" => {
                    let amt = require_pos_exact(req.amount_raw.as_deref(), "stake lido_amount")?;
                    let cd = Bytes::from(
                        IClearSignAbi::submitCall {
                            _referral: Address::ZERO,
                        }
                        .abi_encode(),
                    );
                    (LIDO_STETH, amt, cd)
                }
                "lido_wrap" => {
                    let amt = require_pos_exact(req.amount_raw.as_deref(), "stake wrap_amount")?;
                    approve_pair = Some((LIDO_STETH, LIDO_WSTETH, amt));
                    let cd =
                        Bytes::from(IClearSignAbi::wrapCall { _stETHAmount: amt }.abi_encode());
                    (LIDO_WSTETH, U256::ZERO, cd)
                }
                "lido_unwrap" => {
                    let amt = require_pos_exact(req.amount_raw.as_deref(), "stake unwrap_amount")?;
                    let cd =
                        Bytes::from(IClearSignAbi::unwrapCall { _wstETHAmount: amt }.abi_encode());
                    (LIDO_WSTETH, U256::ZERO, cd)
                }
                "rocketpool_stake" => {
                    let amt = require_pos_exact(req.amount_raw.as_deref(), "stake rp_amount")?;
                    let cd = Bytes::from(IClearSignAbi::deposit_0Call {}.abi_encode());
                    (ROCKET_DEPOSIT_POOL, amt, cd)
                }
                _ => {
                    return Err(Failure::invalid_request(
                        "Unsupported DeFi module/action combination.",
                        "defi action",
                    ));
                }
            }
        }
        ("cow_orders", "create_twap") => {
            Failure::reject_if(
                safe_addr.is_none(),
                "CoW standing orders require a Gnosis Safe vault (ERC-1271 smart wallet); plain EOAs cannot be filled by CoW solvers.",
                "cow safe_required",
            )?;
            let sell = req_addr(
                req.sell_token.as_deref().unwrap_or(""),
                true,
                "Valid sellToken required.",
                "cow sell",
            )?;
            let buy = req_addr(
                req.buy_token.as_deref().unwrap_or(""),
                true,
                "Valid buyToken required.",
                "cow buy",
            )?;
            Failure::reject_if(
                sell == buy,
                "sellToken and buyToken must differ.",
                "cow same_token",
            )?;
            let part_sell =
                require_pos_exact(req.part_sell_amount_raw.as_deref(), "cow part_sell")?;
            let min_part = require_pos_exact(req.min_part_limit_raw.as_deref(), "cow min_part")?;
            let n = req.num_parts.unwrap_or(0);
            let freq = req.frequency_seconds.unwrap_or(0);
            let span = req.span_seconds.unwrap_or(0);
            Failure::reject_if(
                n == 0 || n > 365,
                "Number of TWAP parts must be 1..=365.",
                "cow parts",
            )?;
            Failure::reject_if(
                freq < 60,
                "TWAP part interval must be at least 60 seconds.",
                "cow freq",
            )?;
            Failure::reject_if(
                span > freq,
                "TWAP order span cannot exceed the part interval (frequencySeconds).",
                "cow invalid_span",
            )?;
            let total_sell = part_sell
                .checked_mul(U256::from(n))
                .filter(|v| !is_unlimited_approval(*v))
                .ok_or_else(|| {
                    Failure::invalid_request("TWAP total sell amount overflowed.", "cow total")
                })?;
            let static_input = Bytes::from(
                TwapOrderData {
                    sellToken: sell,
                    buyToken: buy,
                    receiver,
                    partSellAmount: part_sell,
                    minPartLimit: min_part,
                    t0: U256::from(req.start_time_unix.unwrap_or(0)),
                    n: U256::from(n),
                    t: U256::from(freq),
                    span: U256::from(span),
                    appData: keccak256(b"cloak-composable-cow-twap/v1"),
                }
                .abi_encode(),
            );
            let salt = keccak256(&static_input);
            let order = IClearSignAbi::ComposableOrder {
                handler: COW_TWAP_HANDLER,
                salt,
                staticInput: static_input,
            };
            let hash = keccak256(order.abi_encode());
            order_hash_hex = Some(format!("{hash:#x}"));
            approve_pair = Some((sell, chains::COW_VAULT_RELAYER, total_sell));
            notes.push(format!("Standing order creates {n} part(s) every {freq}s; total exact sell budget = {total_sell} raw units."));
            let cd = Bytes::from(
                IClearSignAbi::createCall {
                    params: order,
                    dispatch: true,
                }
                .abi_encode(),
            );
            (COMPOSABLE_COW, U256::ZERO, cd)
        }
        ("cow_orders", "cancel_order") => {
            Failure::reject_if(
                safe_addr.is_none(),
                "CoW standing order cancellation requires the owning Gnosis Safe vault.",
                "cow safe_required",
            )?;
            let h = parse_b256(
                req.order_hash_hex.as_deref().unwrap_or(""),
                "cow cancel_hash",
            )?;
            order_hash_hex = Some(format!("{h:#x}"));
            let cd = Bytes::from(IClearSignAbi::removeCall { singleOrderHash: h }.abi_encode());
            (COMPOSABLE_COW, U256::ZERO, cd)
        }
        ("ens", "set_primary_name") => {
            let name = req.ens_name.as_deref().unwrap_or("").trim();
            let _ = validate_resolvable_ens_name(name)?;
            let registrar = match req.ens_resolver.as_deref().filter(|s| !s.trim().is_empty()) {
                Some(ov) => req_addr(ov, true, "Invalid ENS reverse registrar.", "ens registrar")?,
                None if req.chain_id == 1 => ENS_REVERSE_REGISTRAR_MAINNET,
                None if req.chain_id == 11_155_111 => ENS_REVERSE_REGISTRAR_SEPOLIA,
                None => {
                    return Err(Failure::invalid_request(
                        "Provide ensResolver (reverse registrar) on non-mainnet/Sepolia chains.",
                        "ens registrar",
                    ));
                }
            };
            let cd = Bytes::from(
                IClearSignAbi::setNameCall {
                    name: name.to_owned(),
                }
                .abi_encode(),
            );
            (registrar, U256::ZERO, cd)
        }
        ("ens", "set_addr") => {
            let name = req.ens_name.as_deref().unwrap_or("").trim();
            let node = validate_resolvable_ens_name(name)?;
            let resolver = req_addr(
                req.ens_resolver.as_deref().unwrap_or(""),
                true,
                "Valid ENS resolver address required.",
                "ens resolver",
            )?;
            let addr = req_addr(
                req.ens_target_address.as_deref().unwrap_or(""),
                true,
                "Valid non-zero target address required.",
                "ens target",
            )?;
            let cd = Bytes::from(IClearSignAbi::setAddrCall { node, a: addr }.abi_encode());
            (resolver, U256::ZERO, cd)
        }
        ("ens", "set_text") => {
            let name = req.ens_name.as_deref().unwrap_or("").trim();
            let node = validate_resolvable_ens_name(name)?;
            let resolver = req_addr(
                req.ens_resolver.as_deref().unwrap_or(""),
                true,
                "Valid ENS resolver address required.",
                "ens resolver",
            )?;
            let key = req.ens_text_key.as_deref().unwrap_or("").trim();
            let val = req.ens_text_value.as_deref().unwrap_or("").trim();
            Failure::reject_if(
                key.is_empty() || key.len() > 64,
                "ENS text key must be 1..=64 chars.",
                "ens text_key",
            )?;
            Failure::reject_if(
                val.len() > 512,
                "ENS text value exceeds 512 chars.",
                "ens text_val",
            )?;
            let cd = Bytes::from(
                IClearSignAbi::setTextCall {
                    node,
                    key: key.to_owned(),
                    value: val.to_owned(),
                }
                .abi_encode(),
            );
            (resolver, U256::ZERO, cd)
        }
        _ => {
            return Err(Failure::invalid_request(
                "Unsupported DeFi module/action combination.",
                "defi action",
            ));
        }
    };

    if let Some(safe) = safe_addr {
        let (safe_to, safe_op, safe_val, safe_data, atomic_batch) = if let Some((
            tok,
            spender,
            exact,
        )) = approve_pair
        {
            let batch = build_exact_approve_and_deposit_batch(
                tok,
                spender,
                exact,
                target,
                value_wei,
                calldata,
                req.reset_approval_after,
            )?;
            notes.push("Atomic Safe MultiSendCallOnly batch: exact-amount approve + action (zero unlimited approvals, zero inner delegatecall).".to_owned());
            (SAFE_MULTISEND_CALL_ONLY_V141, 1u8, U256::ZERO, batch, true)
        } else {
            (target, 0u8, value_wei, calldata, false)
        };
        let safe_tx = SafeTxInput {
            chain_id: req.chain_id,
            safe_address: safe.to_checksum(None),
            to: safe_to.to_checksum(None),
            value_wei: safe_val.to_string(),
            data_hex: format!("0x{}", hex::encode(&safe_data)),
            operation: safe_op,
            safe_tx_gas: "0".to_owned(),
            base_gas: "0".to_owned(),
            gas_price: "0".to_owned(),
            gas_token: Address::ZERO.to_checksum(None),
            refund_receiver: Address::ZERO.to_checksum(None),
            nonce: req.safe_nonce,
        };
        let safe_preview = preview_safe_tx(&SafeTxPreviewRequest {
            safe_tx: safe_tx.clone(),
            policy: req.safe_policy.clone(),
            recovery: None,
        })?;
        return Ok(DefiBuildPlanResponse {
            module,
            action,
            execution_mode: "safe_vault".to_owned(),
            atomic_batch,
            tx: None,
            clear_sign_preview: None,
            safe_tx: Some(safe_tx),
            safe_preview: Some(safe_preview),
            order_hash_hex,
            notes,
        });
    }

    if let Some((tok, spender, exact)) = approve_pair {
        notes.push(format!(
            "EOA mode executes this call directly; ensure exact allowance of {exact} raw units on {} for {} (or use Safe Vault mode for 1-click atomic approve + execute).",
            tok.to_checksum(None),
            spender.to_checksum(None)
        ));
    }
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
        gas_limit: req.gas_limit.unwrap_or(DEFAULT_GAS_LIMIT.max(220_000)),
        to: target.to_checksum(None),
        value_wei: value_wei.to_string(),
        data_hex: format!("0x{}", hex::encode(&calldata)),
        from: req
            .from
            .clone()
            .or_else(|| default_from.map(|a| a.to_checksum(None))),
        ens_name: req.ens_name.clone(),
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
    Ok(DefiBuildPlanResponse {
        module,
        action,
        execution_mode: "eoa".to_owned(),
        atomic_batch: false,
        tx: Some(tx),
        clear_sign_preview: Some(preview),
        safe_tx: None,
        safe_preview: None,
        order_hash_hex,
        notes,
    })
}
