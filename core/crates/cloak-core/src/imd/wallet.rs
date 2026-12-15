//! Dedicated sealed EVM wallet custody (`<data_dir>/imd/wallet.seal`), SSRF-checked &
//! privacy-gated Ethereum JSON-RPC transport, full-width 256-bit on-chain balance/allowance
//! inspection, and Permit2-lock-gated bounded EIP-1559 `approve(Permit2, cap)` / revoke
//! for Cloak Work → IMD (PR 4B / PR 5 paid-requester engine).

use std::path::{Path, PathBuf};
use std::time::Duration;

use k256::ecdsa::SigningKey;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::credentials::{WalletSigningKey, derive_eip55_address, to_eip55_checksum};
use crate::imd::client::{BoxFuture, ImdClientError, ImdNetworkPolicy};
use crate::imd::eip712::{
    IMD_MAINNET_CHAIN_ID, IMD_MAINNET_TOKEN, IMD_MAINNET_TOKEN_DECIMALS, IMD_MAINNET_TOKEN_SYMBOL,
    IMD_PERMIT2_CONTRACT, ImdPaymentError, PayerAccountKind, canonicalize_u256_decimal,
    encode_bounded_permit2_approve_calldata, format_atomic_units, parse_nonzero_address,
    parse_u256_be, u256_is_unlimited_approval, u256_is_zero, u256_to_decimal,
    validate_payer_code_hex,
};
use crate::imd::journal::{
    ImdJournalError, ImdOperationJournal, ImdTokenCapRule, validate_imd_secondary_rpc_url,
};
use crate::imd::models::MAX_RESPONSE_BODY_BYTES;
use crate::jcs::parse_strict_json_no_dups;
use crate::storage::{
    SecretBacking, SecretBackingStatus, SecretStore, StorageError, with_file_lock,
    write_owner_only_atomically,
};
use crate::surplus::decimal_uint256_from_bytes;
use crate::taskmarket::{EvmSecp256k1Signer, PaymentSigner as _, encode_signed_eip1559_tx};
use crate::taskmarket_tempo::TorSocksResolver;
use crate::vault::{VaultEntry, WalletKind};
use crate::work_http::{BoundedReadError, read_bounded_bytes};

pub const IMD_WALLET_AAD: &[u8] = b"cloak-imd-wallet-v1";
pub const DEFAULT_IMD_MAINNET_RPC_URL: &str = "https://ethereum-rpc.publicnode.com";
const MIN_ETH_GAS_WEI_DECIMAL: &str = "500000000000000"; // 0.0005 ETH
const PERMIT2_APPROVE_GAS_LIMIT: u64 = 100_000;
const MAX_PERMIT2_MAX_FEE_WEI: u128 = 500_000_000_000; // 500 gwei safety ceiling

#[derive(Debug, Error)]
pub enum ImdWalletError {
    #[error("{0}")]
    Blocked(String),
    #[error("IMD wallet is already configured; refusing to overwrite sealed wallet")]
    WalletAlreadyExists,
    #[error("IMD wallet is corrupted or unreadable and blocked to protect funds: {0}")]
    CorruptedWallet(String),
    #[error("no dedicated IMD wallet is configured")]
    WalletNotConfigured,
    #[error("invalid secp256k1 private key: {0}")]
    InvalidPrivateKey(String),
    #[error("Ethereum RPC error: {0}")]
    Rpc(String),
    #[error("IMD payment error: {0}")]
    Payment(#[from] ImdPaymentError),
    #[error("IMD journal error: {0}")]
    Journal(#[from] ImdJournalError),
    #[error("IMD storage error: {0}")]
    Storage(String),
}

impl From<StorageError> for ImdWalletError {
    fn from(value: StorageError) -> Self {
        Self::Storage(value.to_string())
    }
}

impl From<std::io::Error> for ImdWalletError {
    fn from(value: std::io::Error) -> Self {
        Self::Storage(value.to_string())
    }
}

impl From<ImdClientError> for ImdWalletError {
    fn from(value: ImdClientError) -> Self {
        match value {
            ImdClientError::Blocked(m) => Self::Blocked(m),
            other => Self::Rpc(other.to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImdLocalWalletStatus {
    pub configured: bool,
    pub address: Option<String>,
    pub backing: SecretBackingStatus,
}

/// Dedicated recoverable EVM wallet custody in `<data_dir>/imd/wallet.seal`.
/// Enforces formal invariant `NoOverwriteExistingSealedWallet`.
pub struct ImdWalletCustody;

impl ImdWalletCustody {
    pub fn wallet_seal_path(data_dir: &Path) -> PathBuf {
        data_dir.join("imd").join("wallet.seal")
    }

    fn normalize_key_and_address(
        raw_hex: &str,
    ) -> Result<(Zeroizing<String>, String), ImdWalletError> {
        let trimmed = raw_hex.trim();
        let body = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))
            .unwrap_or(trimmed);
        if body.len() != 64 || !body.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ImdWalletError::InvalidPrivateKey(
                "expected 32-byte hex private key".into(),
            ));
        }
        let clean = Zeroizing::new(body.to_ascii_lowercase());
        let decoded = Zeroizing::new(
            hex::decode(clean.as_str())
                .map_err(|e| ImdWalletError::InvalidPrivateKey(e.to_string()))?,
        );
        let sk = SigningKey::from_slice(decoded.as_slice())
            .map_err(|e| ImdWalletError::InvalidPrivateKey(e.to_string()))?;
        Ok((clean, derive_eip55_address(&sk)))
    }

    fn unseal_key_unlocked(
        path: &Path,
        store: &SecretStore,
    ) -> Result<Option<(Zeroizing<String>, String)>, ImdWalletError> {
        if !path.exists() {
            return Ok(None);
        }
        let ct = std::fs::read(path)?;
        let pt = Zeroizing::new(
            store
                .unprotect(&ct, IMD_WALLET_AAD)
                .map_err(|e| ImdWalletError::CorruptedWallet(e.to_string()))?,
        );
        let text = Zeroizing::new(
            String::from_utf8(pt.to_vec())
                .map_err(|e| ImdWalletError::CorruptedWallet(e.to_string()))?,
        );
        let (clean, addr) = Self::normalize_key_and_address(&text)
            .map_err(|e| ImdWalletError::CorruptedWallet(e.to_string()))?;
        if SecretStore::envelope_backing(&ct) == Some(SecretBacking::LocalKeyFile)
            && store.backing().is_os_managed()
            && let Ok(re_sealed) = store.protect(clean.as_bytes(), IMD_WALLET_AAD)
        {
            let _ = write_owner_only_atomically(path, &re_sealed);
        }
        Ok(Some((clean, addr)))
    }

    fn status_for(addr: Option<String>, store: &SecretStore) -> ImdLocalWalletStatus {
        ImdLocalWalletStatus {
            configured: addr.is_some(),
            address: addr,
            backing: store.backing_status(),
        }
    }

    /// Idempotent creation: if `wallet.seal` already exists, returns its address WITHOUT
    /// overwriting; if unreadable, fails closed instead of clobbering existing funds.
    pub fn create_dedicated_wallet(
        data_dir: &Path,
        store: &SecretStore,
    ) -> Result<ImdLocalWalletStatus, ImdWalletError> {
        let path = Self::wallet_seal_path(data_dir);
        with_file_lock::<ImdLocalWalletStatus, ImdWalletError>(&path, || {
            if let Some((_, existing_addr)) = Self::unseal_key_unlocked(&path, store)? {
                return Ok(Self::status_for(Some(existing_addr), store));
            }
            let raw = Zeroizing::new(SigningKey::random(&mut OsRng).to_bytes());
            let clean = Zeroizing::new(hex::encode(*raw));
            let (_, addr) = Self::normalize_key_and_address(&clean)?;
            write_owner_only_atomically(&path, &store.protect(clean.as_bytes(), IMD_WALLET_AAD)?)?;
            Ok(Self::status_for(Some(addr), store))
        })
    }

    /// Imports a secp256k1 private key into `<data_dir>/imd/wallet.seal`.
    /// Refuses overwriting an existing sealed wallet unless `overwrite_existing == true`.
    pub fn import_dedicated_wallet(
        data_dir: &Path,
        store: &SecretStore,
        private_key_hex: &str,
        overwrite_existing: bool,
    ) -> Result<ImdLocalWalletStatus, ImdWalletError> {
        let (clean, addr) = Self::normalize_key_and_address(private_key_hex)?;
        let path = Self::wallet_seal_path(data_dir);
        with_file_lock::<ImdLocalWalletStatus, ImdWalletError>(&path, || {
            if path.exists() && !overwrite_existing {
                return Err(ImdWalletError::WalletAlreadyExists);
            }
            write_owner_only_atomically(&path, &store.protect(clean.as_bytes(), IMD_WALLET_AAD)?)?;
            Ok(Self::status_for(Some(addr), store))
        })
    }

    pub fn load_signing_key(
        data_dir: &Path,
        store: &SecretStore,
    ) -> Result<Option<(String, WalletSigningKey)>, ImdWalletError> {
        let path = Self::wallet_seal_path(data_dir);
        with_file_lock::<Option<(String, WalletSigningKey)>, ImdWalletError>(&path, || {
            Ok(Self::unseal_key_unlocked(&path, store)?.map(|(clean, addr)| (addr, clean)))
        })
    }

    pub fn wallet_status(
        data_dir: &Path,
        store: &SecretStore,
    ) -> Result<ImdLocalWalletStatus, ImdWalletError> {
        Ok(Self::status_for(
            Self::load_signing_key(data_dir, store)?.map(|(a, _)| a),
            store,
        ))
    }

    /// Exports `<data_dir>/imd/wallet.seal` as a `.cloakvault` `WalletKind::Imd` entry when present.
    pub fn export_wallet_entry_in(data_dir: &Path) -> Result<Option<VaultEntry>, ImdWalletError> {
        if !Self::wallet_seal_path(data_dir).is_file() {
            return Ok(None);
        }
        let store = SecretStore::new(data_dir);
        let Some((address, key)) = Self::load_signing_key(data_dir, &store)? else {
            return Ok(None);
        };
        let pk = format!(
            "0x{}",
            key.trim().trim_start_matches("0x").trim_start_matches("0X")
        );
        Ok(Some(VaultEntry {
            kind: WalletKind::Imd,
            address,
            private_key_hex: pk,
            chain_id: IMD_MAINNET_CHAIN_ID,
        }))
    }

    /// Restores a `.cloakvault` `WalletKind::Imd` entry without overwriting an existing sealed wallet.
    pub fn import_wallet_entry_in(
        data_dir: &Path,
        entry: &VaultEntry,
    ) -> Result<ImdLocalWalletStatus, ImdWalletError> {
        if entry.kind != WalletKind::Imd {
            return Err(ImdWalletError::InvalidPrivateKey(
                "vault entry kind is not imd".into(),
            ));
        }
        let store = SecretStore::new(data_dir);
        Self::import_dedicated_wallet(data_dir, &store, &entry.private_key_hex, false)
    }
}

/// Abstract Ethereum JSON-RPC transport for IMD on-chain balance/allowance/EOA/approve calls.
pub trait ImdEvmRpcTransport: Send + Sync {
    fn post_rpc<'a>(&'a self, payload: Value) -> BoxFuture<'a, Result<Vec<u8>, ImdWalletError>>;
}

/// Privacy-gated, SSRF-validated Ethereum JSON-RPC transport retaining its Tor bridge.
pub struct ReqwestImdEvmRpcTransport {
    _resolver: TorSocksResolver,
    client: reqwest::Client,
    rpc_url: String,
}

impl ReqwestImdEvmRpcTransport {
    pub fn new(
        chain_id: u64,
        rpc_url_override: Option<&str>,
        via_tor: bool,
        tor_proxy: Option<String>,
    ) -> Result<Self, ImdWalletError> {
        let raw_url = rpc_url_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_IMD_MAINNET_RPC_URL);
        let rpc_url = validate_imd_secondary_rpc_url(chain_id, Some(raw_url))?
            .ok_or_else(|| ImdWalletError::Rpc("missing Ethereum RPC URL".into()))?;
        let resolver = TorSocksResolver::new(tor_proxy);
        let client = resolver.build_http_client(
            via_tor,
            Duration::from_secs(20),
            Some("Regents-Cloak-IMD/1"),
            "Tor proxy unavailable. Start Tor to query or update Ethereum Permit2 state.",
            ImdWalletError::Blocked,
            ImdWalletError::Rpc,
        )?;
        Ok(Self {
            _resolver: resolver,
            client,
            rpc_url,
        })
    }
}

impl ImdEvmRpcTransport for ReqwestImdEvmRpcTransport {
    fn post_rpc<'a>(&'a self, payload: Value) -> BoxFuture<'a, Result<Vec<u8>, ImdWalletError>> {
        Box::pin(async move {
            let mut resp = self
                .client
                .post(&self.rpc_url)
                .json(&payload)
                .send()
                .await
                .map_err(|e| ImdWalletError::Rpc(format!("Ethereum RPC request failed: {e}")))?;
            if !resp.status().is_success() {
                return Err(ImdWalletError::Rpc(format!(
                    "Ethereum RPC HTTP {}",
                    resp.status().as_u16()
                )));
            }
            read_bounded_bytes(&mut resp, MAX_RESPONSE_BODY_BYTES)
                .await
                .map_err(|e| match e {
                    BoundedReadError::Oversized => {
                        ImdWalletError::Rpc("Ethereum RPC response exceeds 4 MiB cap".into())
                    }
                    BoundedReadError::Transport => {
                        ImdWalletError::Rpc("failed reading Ethereum RPC response body".into())
                    }
                })
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImdOnChainQuery<'a> {
    pub chain_id: u64,
    pub token_address: &'a str,
    pub token_decimals: u8,
    pub token_symbol: &'a str,
    pub payer_address: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImdOnChainWalletStatus {
    pub chain_id: u64,
    pub payer_address: String,
    pub payer_kind: PayerAccountKind,
    pub token_address: String,
    pub token_symbol: String,
    pub token_decimals: u8,
    pub token_balance_atomic: String,
    pub token_balance_display: String,
    pub permit2_allowance_atomic: String,
    pub permit2_allowance_display: String,
    pub unlimited_allowance_detected: bool,
    pub eth_balance_wei: String,
    pub eth_balance_display: String,
    pub has_minimum_gas: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImdPermit2ApproveParams {
    pub chain_id: u64,
    pub token_address: String,
    pub expected_payer: String,
    pub amount_atomic: String,
    pub mainnet_opt_in: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImdPermit2TxReceipt {
    pub tx_hash: String,
    pub chain_id: u64,
    pub payer: String,
    pub token_address: String,
    pub spender: String,
    pub amount_atomic: String,
    pub is_revoke: bool,
}

fn rpc_call(id: u64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

fn check_live_policy<F: Fn() -> ImdNetworkPolicy>(
    initial: &ImdNetworkPolicy,
    live_policy: &F,
) -> Result<(), ImdWalletError> {
    initial.check_allowed()?;
    let current = live_policy();
    if current != *initial {
        return Err(ImdWalletError::Blocked(
            "Connection settings changed during Ethereum RPC call. Retry.".into(),
        ));
    }
    current.check_allowed()?;
    Ok(())
}

async fn post_rpc_strict_json<F: Fn() -> ImdNetworkPolicy + Send + Sync>(
    transport: &dyn ImdEvmRpcTransport,
    payload: Value,
    initial: &ImdNetworkPolicy,
    live_policy: &F,
    label: &str,
) -> Result<Value, ImdWalletError> {
    check_live_policy(initial, live_policy)?;
    let raw = transport.post_rpc(payload).await?;
    check_live_policy(initial, live_policy)?;
    parse_strict_json_no_dups(&raw)
        .map_err(|e| ImdWalletError::Rpc(format!("invalid {label} JSON: {e}")))
}

fn rpc_result_hex<'a>(item: &'a Value, label: &str) -> Result<&'a str, ImdWalletError> {
    if let Some(err) = item.get("error")
        && !err.is_null()
    {
        return Err(ImdWalletError::Rpc(format!("{label} error: {err}")));
    }
    item.get("result")
        .and_then(Value::as_str)
        .ok_or_else(|| ImdWalletError::Rpc(format!("{label} missing hex result")))
}

fn parse_rpc_batch_hex(arr: &[Value], id: u64) -> Result<&str, ImdWalletError> {
    let item = arr
        .iter()
        .find(|v| v.get("id").and_then(Value::as_u64) == Some(id))
        .ok_or_else(|| ImdWalletError::Rpc(format!("Ethereum RPC batch missing id={id}")))?;
    rpc_result_hex(item, &format!("Ethereum RPC id={id}"))
}

fn strip_hex_clean<'a>(raw_hex: &'a str, label: &str) -> Result<&'a str, ImdWalletError> {
    let t = raw_hex.trim();
    let clean = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .ok_or_else(|| ImdWalletError::Rpc(format!("{label} missing 0x prefix")))?;
    if clean.is_empty() || !clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ImdWalletError::Rpc(format!("{label} invalid hex")));
    }
    Ok(clean)
}

fn rpc_hex_to_u256_be(raw_hex: &str, label: &str) -> Result<[u8; 32], ImdWalletError> {
    let clean = strip_hex_clean(raw_hex, label)?;
    if clean.len() > 64 {
        return Err(ImdWalletError::Rpc(format!("{label} exceeds 32 bytes")));
    }
    let padded = if !clean.len().is_multiple_of(2) {
        format!("0{clean}")
    } else {
        clean.to_string()
    };
    let bytes = hex::decode(padded)
        .map_err(|e| ImdWalletError::Rpc(format!("{label} hex decode failed: {e}")))?;
    let mut word = [0u8; 32];
    word[32 - bytes.len()..].copy_from_slice(&bytes);
    Ok(word)
}

fn rpc_hex_to_u128(raw_hex: &str, label: &str) -> Result<u128, ImdWalletError> {
    u128::from_str_radix(strip_hex_clean(raw_hex, label)?, 16)
        .map_err(|e| ImdWalletError::Rpc(format!("{label} integer overflow: {e}")))
}

/// Fetches EOA/EIP-7702 status via `eth_getCode(payer)` strictly through IMD's privacy gate.
pub async fn fetch_payer_account_kind<F>(
    transport: &dyn ImdEvmRpcTransport,
    payer_address: &str,
    initial_policy: &ImdNetworkPolicy,
    live_policy: F,
) -> Result<PayerAccountKind, ImdWalletError>
where
    F: Fn() -> ImdNetworkPolicy + Send + Sync,
{
    let payer = to_eip55_checksum(&parse_nonzero_address(payer_address)?);
    let parsed = post_rpc_strict_json(
        transport,
        rpc_call(1, "eth_getCode", json!([payer, "latest"])),
        initial_policy,
        &live_policy,
        "eth_getCode",
    )
    .await?;
    Ok(validate_payer_code_hex(rpc_result_hex(
        &parsed,
        "eth_getCode",
    )?)?)
}

/// Queries Ethereum `balanceOf`, `allowance(Permit2)`, `eth_getBalance`, and `eth_getCode` in
/// one batch using full-width `[u8; 32]` arithmetic and rejecting contract/Safe wallets.
pub async fn fetch_imd_onchain_status<F>(
    transport: &dyn ImdEvmRpcTransport,
    query: &ImdOnChainQuery<'_>,
    initial_policy: &ImdNetworkPolicy,
    live_policy: F,
) -> Result<ImdOnChainWalletStatus, ImdWalletError>
where
    F: Fn() -> ImdNetworkPolicy + Send + Sync,
{
    let payer_bytes = parse_nonzero_address(query.payer_address)?;
    let payer = to_eip55_checksum(&payer_bytes);
    let token = to_eip55_checksum(&parse_nonzero_address(query.token_address)?);
    let payer_hex = hex::encode(payer_bytes);
    let permit2_hex = hex::encode(parse_nonzero_address(IMD_PERMIT2_CONTRACT)?);
    let bal_data = format!("0x70a08231{:0>64}", payer_hex);
    let allow_data = format!("0xdd62ed3e{:0>64}{:0>64}", payer_hex, permit2_hex);
    let batch = json!([
        rpc_call(
            1,
            "eth_call",
            json!([{ "to": token, "data": bal_data }, "latest"])
        ),
        rpc_call(
            2,
            "eth_call",
            json!([{ "to": token, "data": allow_data }, "latest"])
        ),
        rpc_call(3, "eth_getBalance", json!([payer, "latest"])),
        rpc_call(4, "eth_getCode", json!([payer, "latest"])),
    ]);
    let parsed =
        post_rpc_strict_json(transport, batch, initial_policy, &live_policy, "RPC batch").await?;
    let arr = parsed
        .as_array()
        .ok_or_else(|| ImdWalletError::Rpc("expected JSON-RPC batch array".into()))?;

    let payer_kind = validate_payer_code_hex(parse_rpc_batch_hex(arr, 4)?)?;
    let bal_word = rpc_hex_to_u256_be(parse_rpc_batch_hex(arr, 1)?, "balanceOf")?;
    let allow_word = rpc_hex_to_u256_be(parse_rpc_batch_hex(arr, 2)?, "allowance")?;
    let eth_word = rpc_hex_to_u256_be(parse_rpc_batch_hex(arr, 3)?, "eth_getBalance")?;
    let min_gas_word = parse_u256_be(MIN_ETH_GAS_WEI_DECIMAL)?;

    let token_bal_dec = decimal_uint256_from_bytes(&bal_word);
    let allow_dec = decimal_uint256_from_bytes(&allow_word);
    let eth_dec = decimal_uint256_from_bytes(&eth_word);
    let sym = if query.token_symbol.trim().is_empty() {
        IMD_MAINNET_TOKEN_SYMBOL
    } else {
        query.token_symbol.trim()
    };
    Ok(ImdOnChainWalletStatus {
        chain_id: query.chain_id,
        payer_address: payer,
        payer_kind,
        token_address: token,
        token_symbol: sym.to_string(),
        token_decimals: query.token_decimals,
        token_balance_display: format_atomic_units(&token_bal_dec, query.token_decimals, sym)?,
        token_balance_atomic: token_bal_dec,
        permit2_allowance_display: format_atomic_units(&allow_dec, query.token_decimals, sym)?,
        permit2_allowance_atomic: allow_dec,
        unlimited_allowance_detected: u256_is_unlimited_approval(&allow_word),
        eth_balance_display: format_atomic_units(&eth_dec, 18, "ETH")?,
        eth_balance_wei: eth_dec,
        has_minimum_gas: eth_word >= min_gas_word,
    })
}

/// Convenience wrapper for Ethereum Mainnet `IMD` (`eip155:1`, 18 decimals).
pub async fn fetch_mainnet_imd_status<F>(
    transport: &dyn ImdEvmRpcTransport,
    payer_address: &str,
    initial_policy: &ImdNetworkPolicy,
    live_policy: F,
) -> Result<ImdOnChainWalletStatus, ImdWalletError>
where
    F: Fn() -> ImdNetworkPolicy + Send + Sync,
{
    let query = ImdOnChainQuery {
        chain_id: IMD_MAINNET_CHAIN_ID,
        token_address: IMD_MAINNET_TOKEN,
        token_decimals: IMD_MAINNET_TOKEN_DECIMALS,
        token_symbol: IMD_MAINNET_TOKEN_SYMBOL,
        payer_address,
    };
    fetch_imd_onchain_status(transport, &query, initial_policy, live_policy).await
}

/// Signs and broadcasts a bounded EIP-1559 `approve(Permit2, cap)` or revoke (`cap = 0`) tx.
/// Blocks while any IMD payment is `SignedPending`/`Uncertain`, enforces `mainnet_opt_in`,
/// rejects `>= 2^255` caps, caps non-revoke grants by the configured cumulative token cap,
/// enforces a 500 gwei gas ceiling, and rejects Safe/contract payers before broadcasting.
pub async fn send_bounded_imd_permit2_approve<F>(
    data_dir: &Path,
    transport: &dyn ImdEvmRpcTransport,
    wallet_key: &WalletSigningKey,
    params: &ImdPermit2ApproveParams,
    initial_policy: &ImdNetworkPolicy,
    live_policy: F,
) -> Result<ImdPermit2TxReceipt, ImdWalletError>
where
    F: Fn() -> ImdNetworkPolicy + Send + Sync,
{
    check_live_policy(initial_policy, &live_policy)?;
    ImdOperationJournal::ensure_permit2_change_allowed(data_dir)?;
    let state = ImdOperationJournal::load_state(data_dir)?;
    let token = to_eip55_checksum(&parse_nonzero_address(&params.token_address)?);
    let expected_payer = to_eip55_checksum(&parse_nonzero_address(&params.expected_payer)?);
    let amount_word = parse_u256_be(&params.amount_atomic)?;
    let amount_canon = canonicalize_u256_decimal(&params.amount_atomic)?;
    let is_revoke = u256_is_zero(&amount_word);
    // Revoking Permit2 allowance to 0 strictly reduces spend exposure, so only non-zero
    // Ethereum Mainnet approvals require the explicit spend opt-in toggle.
    if !is_revoke
        && params.chain_id == IMD_MAINNET_CHAIN_ID
        && state.policy.mainnet_opt_in_required
        && !params.mainnet_opt_in
    {
        return Err(ImdJournalError::MainnetOptInRequired.into());
    }
    if !state.policy.allowed_chains.contains(&params.chain_id) {
        return Err(ImdJournalError::DisallowedChain(params.chain_id).into());
    }
    let calldata = encode_bounded_permit2_approve_calldata(&amount_canon)?;

    if !is_revoke {
        let key = ImdTokenCapRule::key(params.chain_id, &token);
        let rule =
            state
                .policy
                .rules
                .get(&key)
                .ok_or_else(|| ImdJournalError::DisallowedToken {
                    chain_id: params.chain_id,
                    token: token.clone(),
                })?;
        if amount_word > parse_u256_be(&rule.cumulative_cap_atomic)? {
            return Err(ImdJournalError::ExceedsCumulativeCap {
                projected: u256_to_decimal(&amount_word),
                cap: rule.cumulative_cap_atomic.clone(),
            }
            .into());
        }
    }

    let signer = EvmSecp256k1Signer::from_private_key_hex(wallet_key.to_string())
        .map_err(|e| ImdWalletError::InvalidPrivateKey(e.to_string()))?;
    if !signer.payer_address().eq_ignore_ascii_case(&expected_payer) {
        return Err(ImdPaymentError::Signing(
            "wallet signing key does not match expected payer".into(),
        )
        .into());
    }

    let prep_batch = json!([
        rpc_call(1, "eth_getCode", json!([expected_payer, "latest"])),
        rpc_call(
            2,
            "eth_getTransactionCount",
            json!([expected_payer, "pending"])
        ),
        rpc_call(3, "eth_gasPrice", json!([])),
    ]);
    let prep_val = post_rpc_strict_json(
        transport,
        prep_batch,
        initial_policy,
        &live_policy,
        "RPC prep",
    )
    .await?;
    let prep_arr = prep_val
        .as_array()
        .ok_or_else(|| ImdWalletError::Rpc("expected RPC prep batch array".into()))?;

    let _payer_kind = validate_payer_code_hex(parse_rpc_batch_hex(prep_arr, 1)?)?;
    let nonce = u64::try_from(rpc_hex_to_u128(parse_rpc_batch_hex(prep_arr, 2)?, "nonce")?)
        .map_err(|_| ImdWalletError::Rpc("nonce exceeds u64".into()))?;
    let base_gas = rpc_hex_to_u128(parse_rpc_batch_hex(prep_arr, 3)?, "gasPrice")?;
    let max_fee = base_gas
        .saturating_mul(12)
        .saturating_div(10)
        .max(1_000_000_000);
    if max_fee > MAX_PERMIT2_MAX_FEE_WEI {
        return Err(ImdWalletError::Rpc(
            "Ethereum gas price exceeds 500 gwei safety ceiling; aborting Permit2 approve tx"
                .into(),
        ));
    }
    let priority_fee = (max_fee / 10).max(100_000_000).min(max_fee);
    let signed_tx = encode_signed_eip1559_tx(
        &signer,
        params.chain_id,
        nonce,
        priority_fee,
        max_fee,
        PERMIT2_APPROVE_GAS_LIMIT,
        &token,
        0,
        &calldata,
    )
    .map_err(|e| ImdPaymentError::Signing(e.to_string()))?;

    // Re-check Permit2 lock & live policy immediately before broadcast; once broadcast, never
    // mask the returned tx hash if settings change during response receipt.
    ImdOperationJournal::ensure_permit2_change_allowed(data_dir)?;
    check_live_policy(initial_policy, &live_policy)?;
    let send_raw = transport
        .post_rpc(rpc_call(
            4,
            "eth_sendRawTransaction",
            json!([format!("0x{}", hex::encode(signed_tx))]),
        ))
        .await?;
    let send_val = parse_strict_json_no_dups(&send_raw)
        .map_err(|e| ImdWalletError::Rpc(format!("invalid eth_sendRawTransaction JSON: {e}")))?;
    let raw_hash = rpc_result_hex(&send_val, "Permit2 approval tx")?;
    let clean_hash = strip_hex_clean(raw_hash, "tx hash")?;
    if clean_hash.len() != 64 {
        return Err(ImdWalletError::Rpc(
            "eth_sendRawTransaction returned invalid tx hash".into(),
        ));
    }
    Ok(ImdPermit2TxReceipt {
        tx_hash: format!("0x{}", clean_hash.to_ascii_lowercase()),
        chain_id: params.chain_id,
        payer: expected_payer,
        token_address: token,
        spender: IMD_PERMIT2_CONTRACT.to_string(),
        amount_atomic: amount_canon,
        is_revoke,
    })
}
