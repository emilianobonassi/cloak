//! Supervised POIDH v3 EOA wallet, transaction preparation, simulation, JCS intent binding,
//! pre-dispatch atomic op journaling (`0600`), and read-only receipt reconciliation.
//!
//! Security invariants:
//! - Dedicated recoverable EOA (`WalletKind::Poidh`, sealed at `data_dir/poidh/wallet.seal`),
//!   never overwriting an existing sealed wallet.
//! - Strict v3 contract & M3 ABI selector allowlist (`createClaim`, `joinOpenBounty`, `withdraw`).
//! - EOA-only enforcement (`eth_getCode == "0x"`) and live on-chain precondition & `eth_call`
//!   simulation before any signature is produced.
//! - RFC 8785 JCS `reviewedIntentHash` must match between human review and signing.
//! - Atomic `0600` pre-dispatch op journal (`Prepared -> Dispatching -> Submitted -> Confirmed/Reverted`)
//!   persisted before `eth_sendRawTransaction` so recovery never re-signs or double-submits.
//! - Zero MCP signing: invoked strictly from foreground human UI after biometric/owner auth.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{DateTime, Duration, Utc};
use k256::ecdsa::SigningKey;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::credentials::keccak256;
use crate::jcs::canonical_jcs_bytes;
use crate::poidh::rpc::{
    ZERO_ADDRESS, decode_bool_word, decode_claim_tuple, decode_hex_result,
    decode_participants_count_abi, decode_voting_tracker, extract_result_hex, send_rpc_batch,
    verify_rpc_chain_id, word_to_u64,
};
use crate::poidh::{
    PoidhCanonicalId, PoidhError, PoidhNetwork, PoidhRpcPolicy, decode_bounty_tuple,
    decode_uint256_word, encode_address_call, encode_empty_call, encode_uint256_call,
    evaluate_poidh_egress, format_wei_exact, function_selector, validate_proof_url,
};
use crate::storage::{self, SecretStore, write_owner_only_atomically};
use crate::surplus::parse_decimal_uint256_be;
use crate::taskmarket::{
    EvmSecp256k1Signer, PaymentSigner, collect_private_corpus_from_data_dir,
    encode_signed_eip1559_tx, scan_for_disclosure,
};
use crate::vault::{VaultEntry, WalletKind, is_valid_evm_address};

const POIDH_DIR: &str = "poidh";
const WALLET_SEAL_FILE: &str = "wallet.seal";
const OPS_JOURNAL_FILE: &str = "ops.json";
const DRAFTS_FILE: &str = "drafts.json";
const WALLET_SEAL_AAD: &[u8] = b"regents-cloak-poidh-wallet-v1";
const PREPARED_TTL_MINUTES: i64 = 15;
const MAX_JOURNAL_ENTRIES: usize = 200;
const MAX_DRAFTS: usize = 50;
const MAX_CLAIM_NAME_CHARS: usize = 200;
const MAX_CLAIM_DESC_CHARS: usize = 4_000;
const MAX_WALLET_SEAL_BYTES: u64 = 64 * 1024;
const MAX_DRAFTS_FILE_BYTES: u64 = 1024 * 1024;
const MAX_JOURNAL_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_PRIVATE_KEY_HEX_LEN: usize = 128;
const MIN_GAS_LIMIT: u64 = 21_000;
const MAX_GAS_LIMIT: u64 = 5_000_000;
const MIN_PRIORITY_FEE_WEI: u128 = 100_000;

static POIDH_STATE_LOCKS: storage::PathKeyedCache<Mutex<()>> = storage::PathKeyedCache::new();
static POIDH_SHIELD_TX_LOCKS: storage::PathKeyedCache<tokio::sync::Mutex<()>> =
    storage::PathKeyedCache::new();

pub const SIG_CREATE_CLAIM: &str = "createClaim(uint256,string,string,string)";
pub const SIG_JOIN_OPEN_BOUNTY: &str = "joinOpenBounty(uint256)";
pub const SIG_WITHDRAW: &str = "withdraw()";
pub const SIG_CREATE_SOLO_BOUNTY: &str = "createSoloBounty(string,string)";
pub const SIG_CREATE_OPEN_BOUNTY: &str = "createOpenBounty(string,string)";
pub const SIG_WITHDRAW_FROM_OPEN_BOUNTY: &str = "withdrawFromOpenBounty(uint256)";
pub const SIG_CANCEL_SOLO_BOUNTY: &str = "cancelSoloBounty(uint256)";
pub const SIG_CANCEL_OPEN_BOUNTY: &str = "cancelOpenBounty(uint256)";
pub const SIG_CLAIM_REFUND_CANCELLED: &str = "claimRefundFromCancelledOpenBounty(uint256)";
pub const SIG_ACCEPT_CLAIM: &str = "acceptClaim(uint256,uint256)";
pub const SIG_SUBMIT_CLAIM_FOR_VOTE: &str = "submitClaimForVote(uint256,uint256)";
pub const SIG_VOTE_CLAIM: &str = "voteClaim(uint256,bool)";
pub const SIG_RESOLVE_VOTE: &str = "resolveVote(uint256)";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoidhWalletStatus {
    pub configured: bool,
    pub wallet_address: Option<String>,
    pub key_stored_in_vault: bool,
    pub secret_backing: String,
    pub secret_backing_os_managed: bool,
    #[serde(default)]
    pub live_policy_epoch: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoidhChainBalance {
    pub network: PoidhNetwork,
    pub chain_id: u64,
    pub address: String,
    pub balance_wei: String,
    pub balance_eth: String,
    pub pending_withdrawal_wei: String,
    pub pending_withdrawal_eth: String,
    pub has_withdrawable: bool,
    pub is_eoa: bool,
    pub rpc_endpoint: String,
    pub verified_via_tor: bool,
    pub checked_at_utc: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoidhLocalDraft {
    pub draft_id: String,
    pub network: PoidhNetwork,
    pub is_open: bool,
    pub name: String,
    pub description: String,
    pub amount_wei: String,
    pub amount_eth: String,
    pub created_at_utc: String,
    pub updated_at_utc: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PoidhTxAction {
    CreateClaim {
        #[serde(rename = "bountyUrl")]
        bounty_url: String,
        name: String,
        description: String,
        #[serde(rename = "proofUrl")]
        proof_url: String,
    },
    JoinOpenBounty {
        #[serde(rename = "bountyUrl")]
        bounty_url: String,
        #[serde(rename = "amountWei")]
        amount_wei: String,
    },
    Withdraw {
        network: PoidhNetwork,
    },
    CreateSoloBounty {
        network: PoidhNetwork,
        name: String,
        description: String,
        #[serde(rename = "amountWei")]
        amount_wei: String,
    },
    CreateOpenBounty {
        network: PoidhNetwork,
        name: String,
        description: String,
        #[serde(rename = "amountWei")]
        amount_wei: String,
    },
    WithdrawFromOpenBounty {
        #[serde(rename = "bountyUrl")]
        bounty_url: String,
    },
    CancelSoloBounty {
        #[serde(rename = "bountyUrl")]
        bounty_url: String,
    },
    CancelOpenBounty {
        #[serde(rename = "bountyUrl")]
        bounty_url: String,
    },
    ClaimRefundFromCancelledOpenBounty {
        #[serde(rename = "bountyUrl")]
        bounty_url: String,
    },
    AcceptClaim {
        #[serde(rename = "bountyUrl")]
        bounty_url: String,
        #[serde(rename = "claimId")]
        claim_id: u64,
    },
    SubmitClaimForVote {
        #[serde(rename = "bountyUrl")]
        bounty_url: String,
        #[serde(rename = "claimId")]
        claim_id: u64,
    },
    VoteClaim {
        #[serde(rename = "bountyUrl")]
        bounty_url: String,
        #[serde(rename = "voteYes")]
        vote_yes: bool,
    },
    ResolveVote {
        #[serde(rename = "bountyUrl")]
        bounty_url: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PoidhOpStatus {
    Prepared,
    Dispatching,
    Submitted,
    Confirmed,
    Reverted,
    FailedPreSend,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoidhOpRecord {
    pub op_id: String,
    pub status: PoidhOpStatus,
    pub action_kind: String,
    pub action_label: String,
    pub network: PoidhNetwork,
    pub chain_id: u64,
    pub contract_address: String,
    pub payer_address: String,
    pub canonical_bounty_url: Option<String>,
    pub selector: String,
    pub calldata_hex: String,
    pub value_wei: String,
    pub value_eth: String,
    pub nonce: u64,
    pub gas_limit: u64,
    pub max_priority_fee_per_gas_wei: String,
    pub max_fee_per_gas_wei: String,
    pub estimated_max_fee_wei: String,
    pub estimated_max_fee_eth: String,
    pub summary_lines: Vec<String>,
    pub reviewed_intent_hash: String,
    pub rpc_endpoint: String,
    pub verified_via_tor: bool,
    pub created_at_utc: String,
    pub expires_at_utc: String,
    pub updated_at_utc: String,
    pub tx_hash: Option<String>,
    pub block_number: Option<u64>,
    pub last_error: Option<String>,
    #[serde(default)]
    pub proposed_by: Option<String>,
    #[serde(default)]
    pub proposal_rationale: Option<String>,
    #[serde(default)]
    pub policy_epoch: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoidhShieldTransferReceipt {
    pub tx_hash: String,
    pub from_address: String,
    pub to_address: String,
    pub amount_wei: String,
    pub amount_eth: String,
    pub verified_via_tor: bool,
}

#[derive(Debug, Clone)]
pub struct PoidhPrepareTxRequest<'a> {
    pub data_dir: &'a Path,
    pub action: PoidhTxAction,
    pub policy: &'a PoidhRpcPolicy,
    pub private_terms: &'a [String],
    pub private_corpus: &'a [(String, String)],
}

#[derive(Debug, Clone)]
pub struct PoidhExecuteTxRequest<'a> {
    pub data_dir: &'a Path,
    pub op_id: &'a str,
    pub reviewed_intent_hash: &'a str,
    pub human_approved: bool,
    pub policy: &'a PoidhRpcPolicy,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CanonicalPoidhIntent<'a> {
    version: &'static str,
    action_kind: &'a str,
    chain_id: u64,
    contract_address: String,
    payer_address: String,
    selector: String,
    calldata_keccak256: String,
    canonical_bounty_url: Option<&'a str>,
    value_wei: &'a str,
    nonce: String,
    gas_limit: String,
    max_fee_per_gas_wei: &'a str,
    max_priority_fee_per_gas_wei: &'a str,
}

struct PreparedAction {
    network: PoidhNetwork,
    canonical_id: Option<PoidhCanonicalId>,
    action_kind: &'static str,
    action_label: &'static str,
    calldata: Vec<u8>,
    value_wei: u128,
    summary_lines: Vec<String>,
}

fn with_poidh_lock<T>(data_dir: &Path, f: impl FnOnce() -> T) -> T {
    let lock = POIDH_STATE_LOCKS.get_or_init(&poidh_dir(data_dir), || Mutex::new(()));
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    f()
}

pub(crate) fn poidh_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(POIDH_DIR)
}

fn wallet_seal_path(data_dir: &Path) -> PathBuf {
    poidh_dir(data_dir).join(WALLET_SEAL_FILE)
}

fn ops_journal_path(data_dir: &Path) -> PathBuf {
    poidh_dir(data_dir).join(OPS_JOURNAL_FILE)
}

fn drafts_path(data_dir: &Path) -> PathBuf {
    poidh_dir(data_dir).join(DRAFTS_FILE)
}

pub(crate) fn read_bounded_poidh_file_if_present(
    path: &Path,
    max_bytes: u64,
    label: &str,
) -> Result<Option<Vec<u8>>, PoidhError> {
    use std::io::Read;

    crate::app_platform::reject_symlink_path(path)
        .map_err(|e| PoidhError::Journal(format!("Refused symlinked {label}: {e}")))?;
    let lmeta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(PoidhError::Journal(format!(
                "Could not inspect {label}: {e}"
            )));
        }
    };
    if lmeta.file_type().is_symlink() {
        return Err(PoidhError::Journal(format!("Refused symlinked {label}.")));
    }
    if !lmeta.file_type().is_file() {
        return Err(PoidhError::Journal(format!(
            "{label} is not a regular file."
        )));
    }
    if lmeta.len() > max_bytes {
        return Err(PoidhError::Journal(format!(
            "{label} exceeds the {max_bytes}-byte safety limit."
        )));
    }
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = match opts.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(PoidhError::Journal(format!("Could not read {label}: {e}")));
        }
    };
    let meta = file
        .metadata()
        .map_err(|e| PoidhError::Journal(format!("Could not inspect {label}: {e}")))?;
    if !meta.file_type().is_file() {
        return Err(PoidhError::Journal(format!(
            "{label} is not a regular file."
        )));
    }
    if meta.len() > max_bytes {
        return Err(PoidhError::Journal(format!(
            "{label} exceeds the {max_bytes}-byte safety limit."
        )));
    }
    let mut raw = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut raw)
        .map_err(|e| PoidhError::Journal(format!("Could not read {label}: {e}")))?;
    if raw.len() as u64 > max_bytes {
        return Err(PoidhError::Journal(format!(
            "{label} exceeds the {max_bytes}-byte safety limit."
        )));
    }
    Ok(Some(raw))
}

fn load_drafts(data_dir: &Path) -> Result<Vec<PoidhLocalDraft>, PoidhError> {
    let path = drafts_path(data_dir);
    let Some(raw) =
        read_bounded_poidh_file_if_present(&path, MAX_DRAFTS_FILE_BYTES, "POIDH local drafts")?
    else {
        return Ok(Vec::new());
    };
    serde_json::from_slice(&raw).map_err(|e| {
        let q = storage::quarantine_corrupt_file(&path, &raw, "poidh-drafts")
            .map(|p| format!(" (quarantined to {})", p.display()))
            .unwrap_or_default();
        PoidhError::Journal(format!(
            "POIDH drafts corrupted ({e}){q}; stopped to protect your saved data."
        ))
    })
}

pub fn list_poidh_drafts(data_dir: &Path) -> Result<Vec<PoidhLocalDraft>, PoidhError> {
    let mut drafts = with_poidh_lock(data_dir, || load_drafts(data_dir))?;
    drafts.reverse();
    Ok(drafts)
}

/// Saves or updates a private local POIDH bounty draft (`0600` on disk, zero network traffic).
pub fn save_poidh_draft(
    data_dir: &Path,
    draft_id: Option<&str>,
    network: PoidhNetwork,
    is_open: bool,
    name: &str,
    description: &str,
    amount_wei: &str,
) -> Result<PoidhLocalDraft, PoidhError> {
    let (clean_name, clean_desc) = validate_title_and_desc(name, description, "Bounty")?;
    let wei = parse_decimal_u128(amount_wei, "Bounty reward")?;
    if wei == 0 {
        return Err(PoidhError::TxRejected(
            "Bounty reward must be positive.".into(),
        ));
    }
    let wei_str = wei.to_string();
    let now = Utc::now().to_rfc3339();
    with_poidh_lock(data_dir, || {
        let mut drafts = load_drafts(data_dir)?;
        let saved = if let Some(id) = draft_id.map(str::trim).filter(|s| !s.is_empty())
            && let Some(existing) = drafts.iter_mut().find(|d| d.draft_id == id)
        {
            existing.network = network;
            existing.is_open = is_open;
            existing.name = clean_name.to_string();
            existing.description = clean_desc.to_string();
            existing.amount_eth = format_wei_exact(&wei_str);
            existing.amount_wei = wei_str;
            existing.updated_at_utc = now;
            existing.clone()
        } else {
            let item = PoidhLocalDraft {
                draft_id: Uuid::new_v4().to_string(),
                network,
                is_open,
                name: clean_name.to_string(),
                description: clean_desc.to_string(),
                amount_eth: format_wei_exact(&wei_str),
                amount_wei: wei_str,
                created_at_utc: now.clone(),
                updated_at_utc: now,
            };
            drafts.push(item.clone());
            if drafts.len() > MAX_DRAFTS {
                drafts = drafts.split_off(drafts.len() - MAX_DRAFTS);
            }
            item
        };
        let bytes = serde_json::to_vec_pretty(&drafts)
            .map_err(|e| PoidhError::Journal(format!("Could not serialize POIDH drafts: {e}")))?;
        write_owner_only_atomically(&drafts_path(data_dir), &bytes)
            .map_err(|e| PoidhError::Journal(format!("Could not persist POIDH drafts: {e}")))?;
        Ok(saved)
    })
}

pub fn delete_poidh_draft(data_dir: &Path, draft_id: &str) -> Result<bool, PoidhError> {
    with_poidh_lock(data_dir, || {
        let mut drafts = load_drafts(data_dir)?;
        let before = drafts.len();
        drafts.retain(|d| d.draft_id != draft_id);
        let removed = drafts.len() != before;
        if removed {
            let bytes = serde_json::to_vec_pretty(&drafts).map_err(|e| {
                PoidhError::Journal(format!("Could not serialize POIDH drafts: {e}"))
            })?;
            write_owner_only_atomically(&drafts_path(data_dir), &bytes)
                .map_err(|e| PoidhError::Journal(format!("Could not persist POIDH drafts: {e}")))?;
        }
        Ok(removed)
    })
}

fn unseal_wallet_key_hex(data_dir: &Path) -> Result<Option<Zeroizing<String>>, PoidhError> {
    let seal_path = wallet_seal_path(data_dir);
    let Some(ct) = read_bounded_poidh_file_if_present(
        &seal_path,
        MAX_WALLET_SEAL_BYTES,
        "sealed POIDH wallet",
    )
    .map_err(|e| PoidhError::Wallet(e.to_string()))?
    else {
        return Ok(None);
    };
    let dir = poidh_dir(data_dir);
    let store = SecretStore::new(&dir);
    let pt = Zeroizing::new(
        store
            .unprotect(&ct, WALLET_SEAL_AAD)
            .map_err(|e| PoidhError::Wallet(format!("Could not unlock POIDH wallet: {e}")))?,
    );
    if SecretStore::envelope_backing(&ct) == Some(storage::SecretBacking::LocalKeyFile)
        && store.backing().is_os_managed()
        && let Ok(re_sealed) = store.protect(&pt, WALLET_SEAL_AAD)
        && write_owner_only_atomically(&seal_path, &re_sealed).is_ok()
    {
        let _ = fs::remove_file(store.legacy_local_key_path());
    }
    let key_hex = Zeroizing::new(
        String::from_utf8(pt.to_vec())
            .map_err(|e| PoidhError::Wallet(format!("Corrupt sealed POIDH wallet key: {e}")))?,
    );
    Ok(Some(key_hex))
}

fn load_poidh_signer(data_dir: &Path) -> Result<Option<EvmSecp256k1Signer>, PoidhError> {
    let Some(key_hex) = unseal_wallet_key_hex(data_dir)? else {
        return Ok(None);
    };
    EvmSecp256k1Signer::from_private_key_hex(key_hex.to_string())
        .map(Some)
        .map_err(|e| PoidhError::Wallet(format!("Invalid sealed POIDH wallet key: {e}")))
}

fn seal_wallet_key_hex(
    data_dir: &Path,
    key_hex: Zeroizing<String>,
) -> Result<PoidhWalletStatus, PoidhError> {
    let _signer = EvmSecp256k1Signer::from_private_key_hex(key_hex.to_string())
        .map_err(|e| PoidhError::Wallet(format!("Invalid POIDH EVM private key: {e}")))?;
    let clean = Zeroizing::new(
        key_hex
            .trim()
            .trim_start_matches("0x")
            .trim_start_matches("0X")
            .to_ascii_lowercase(),
    );
    let dir = poidh_dir(data_dir);
    let sealed = SecretStore::new(&dir)
        .protect(clean.as_bytes(), WALLET_SEAL_AAD)
        .map_err(|e| PoidhError::Wallet(format!("Could not seal POIDH wallet key: {e}")))?;
    write_owner_only_atomically(&wallet_seal_path(data_dir), &sealed)
        .map_err(|e| PoidhError::Wallet(format!("Could not write sealed POIDH wallet: {e}")))?;
    Ok(poidh_wallet_status(data_dir))
}

pub fn poidh_wallet_status(data_dir: &Path) -> PoidhWalletStatus {
    let seal_path = wallet_seal_path(data_dir);
    let key_stored = crate::app_platform::reject_symlink_path(&seal_path).is_ok()
        && fs::symlink_metadata(&seal_path)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false);
    let wallet_address = key_stored
        .then(|| load_poidh_signer(data_dir).ok().flatten())
        .flatten()
        .map(|s| s.payer_address().to_string());
    let dir = poidh_dir(data_dir);
    let backing = key_stored
        .then(|| SecretStore::file_backing(&seal_path))
        .flatten()
        .unwrap_or_else(|| SecretStore::new(&dir).backing());
    let live_policy_epoch = crate::agent_home::PolicyEpochStore::open(data_dir)
        .current(Utc::now())
        .ok()
        .flatten()
        .map(|s| s.policy_epoch)
        .filter(|&e| e > 0);
    PoidhWalletStatus {
        configured: wallet_address.is_some(),
        wallet_address,
        key_stored_in_vault: key_stored,
        secret_backing: backing.label().to_string(),
        secret_backing_os_managed: backing.is_os_managed(),
        live_policy_epoch,
    }
}

/// Creates a dedicated recoverable POIDH EOA wallet idempotently.
/// Fails closed without overwriting if `wallet.seal` exists and cannot be unlocked.
pub fn create_poidh_wallet(data_dir: &Path) -> Result<PoidhWalletStatus, PoidhError> {
    with_poidh_lock(data_dir, || {
        let seal_path = wallet_seal_path(data_dir);
        crate::app_platform::reject_symlink_path(&seal_path).map_err(|e| {
            PoidhError::Wallet(format!("Refused symlinked sealed POIDH wallet: {e}"))
        })?;
        match fs::symlink_metadata(&seal_path) {
            Ok(_) => {
                if load_poidh_signer(data_dir)?.is_some() {
                    return Ok(poidh_wallet_status(data_dir));
                }
                return Err(PoidhError::Wallet(
                    "An unreadable sealed POIDH wallet already exists; refusing to overwrite."
                        .into(),
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(PoidhError::Wallet(format!(
                    "Could not inspect sealed POIDH wallet: {e}"
                )));
            }
        }
        let raw = Zeroizing::new(SigningKey::random(&mut OsRng).to_bytes());
        seal_wallet_key_hex(data_dir, Zeroizing::new(hex::encode(*raw)))
    })
}

/// Imports a POIDH EOA key, refusing to replace a different existing POIDH wallet.
pub fn import_poidh_wallet(
    data_dir: &Path,
    private_key_hex: &str,
) -> Result<PoidhWalletStatus, PoidhError> {
    if private_key_hex.len() > MAX_PRIVATE_KEY_HEX_LEN {
        return Err(PoidhError::Wallet(
            "POIDH private key input exceeds maximum length.".into(),
        ));
    }
    with_poidh_lock(data_dir, || {
        let incoming = EvmSecp256k1Signer::from_private_key_hex(private_key_hex.to_string())
            .map_err(|e| PoidhError::Wallet(format!("Invalid POIDH EVM private key: {e}")))?;
        let seal_path = wallet_seal_path(data_dir);
        crate::app_platform::reject_symlink_path(&seal_path).map_err(|e| {
            PoidhError::Wallet(format!("Refused symlinked sealed POIDH wallet: {e}"))
        })?;
        match fs::symlink_metadata(&seal_path) {
            Ok(_) => {
                let existing = load_poidh_signer(data_dir)?.ok_or_else(|| {
                    PoidhError::Wallet(
                        "An unreadable sealed POIDH wallet already exists; refusing to overwrite."
                            .into(),
                    )
                })?;
                if existing
                    .payer_address()
                    .eq_ignore_ascii_case(incoming.payer_address())
                {
                    return Ok(poidh_wallet_status(data_dir));
                }
                return Err(PoidhError::Wallet(
                    "A different POIDH Work Wallet already exists on this Mac; refusing to replace it."
                        .into(),
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(PoidhError::Wallet(format!(
                    "Could not inspect sealed POIDH wallet: {e}"
                )));
            }
        }
        seal_wallet_key_hex(data_dir, Zeroizing::new(private_key_hex.to_string()))
    })
}

pub fn export_poidh_wallet_entry(data_dir: &Path) -> Result<Option<VaultEntry>, PoidhError> {
    let Some(key_hex) = unseal_wallet_key_hex(data_dir)? else {
        return Ok(None);
    };
    let signer = EvmSecp256k1Signer::from_private_key_hex(key_hex.to_string())
        .map_err(|e| PoidhError::Wallet(format!("Invalid sealed POIDH wallet key: {e}")))?;
    let trimmed = key_hex
        .trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X");
    Ok(Some(VaultEntry::new(
        WalletKind::Poidh,
        signer.payer_address().to_string(),
        format!("0x{trimmed}"),
    )))
}

pub fn import_poidh_wallet_entry(
    data_dir: &Path,
    entry: &VaultEntry,
) -> Result<PoidhWalletStatus, PoidhError> {
    if entry.kind != WalletKind::Poidh {
        return Err(PoidhError::Wallet(
            "Vault entry is not a POIDH wallet.".into(),
        ));
    }
    let signer = EvmSecp256k1Signer::from_private_key_hex(entry.private_key_hex.clone())
        .map_err(|e| PoidhError::Wallet(format!("Invalid POIDH vault key: {e}")))?;
    if !signer.payer_address().eq_ignore_ascii_case(&entry.address) {
        return Err(PoidhError::Wallet(
            "POIDH vault entry private key does not match its address.".into(),
        ));
    }
    import_poidh_wallet(data_dir, &entry.private_key_hex)
}

pub fn is_allowed_m3_selector(selector: [u8; 4]) -> bool {
    selector == function_selector(SIG_CREATE_CLAIM)
        || selector == function_selector(SIG_JOIN_OPEN_BOUNTY)
        || selector == function_selector(SIG_WITHDRAW)
}

pub fn is_allowed_v3_selector(selector: [u8; 4]) -> bool {
    const ALLOWED_SIGS: &[&str] = &[
        SIG_CREATE_CLAIM,
        SIG_JOIN_OPEN_BOUNTY,
        SIG_WITHDRAW,
        SIG_CREATE_SOLO_BOUNTY,
        SIG_CREATE_OPEN_BOUNTY,
        SIG_WITHDRAW_FROM_OPEN_BOUNTY,
        SIG_CANCEL_SOLO_BOUNTY,
        SIG_CANCEL_OPEN_BOUNTY,
        SIG_CLAIM_REFUND_CANCELLED,
        SIG_ACCEPT_CLAIM,
        SIG_SUBMIT_CLAIM_FOR_VOTE,
        SIG_VOTE_CLAIM,
        SIG_RESOLVE_VOTE,
    ];
    ALLOWED_SIGS
        .iter()
        .any(|sig| selector == function_selector(sig))
}

fn pad_u64_word(v: u64) -> [u8; 32] {
    let mut out = [0u8; 32];
    out[24..32].copy_from_slice(&v.to_be_bytes());
    out
}

fn encode_abi_string_tail(value: &str) -> Vec<u8> {
    let bytes = value.as_bytes();
    let padded_len = bytes.len().div_ceil(32) * 32;
    let mut out = Vec::with_capacity(32 + padded_len);
    out.extend_from_slice(&pad_u64_word(bytes.len() as u64));
    out.extend_from_slice(bytes);
    out.resize(32 + padded_len, 0);
    out
}

pub fn encode_create_claim_calldata(
    bounty_id: u64,
    name: &str,
    description: &str,
    proof_uri: &str,
) -> Vec<u8> {
    let (name_tail, desc_tail, uri_tail) = (
        encode_abi_string_tail(name),
        encode_abi_string_tail(description),
        encode_abi_string_tail(proof_uri),
    );
    let name_off = 4u64 * 32;
    let desc_off = name_off + name_tail.len() as u64;
    let uri_off = desc_off + desc_tail.len() as u64;
    let mut out = Vec::with_capacity(4 + 128 + name_tail.len() + desc_tail.len() + uri_tail.len());
    out.extend_from_slice(&function_selector(SIG_CREATE_CLAIM));
    for word in [bounty_id, name_off, desc_off, uri_off] {
        out.extend_from_slice(&pad_u64_word(word));
    }
    out.extend_from_slice(&name_tail);
    out.extend_from_slice(&desc_tail);
    out.extend_from_slice(&uri_tail);
    out
}

pub fn encode_join_open_bounty_calldata(bounty_id: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(36);
    out.extend_from_slice(&function_selector(SIG_JOIN_OPEN_BOUNTY));
    out.extend_from_slice(&pad_u64_word(bounty_id));
    out
}

pub fn encode_withdraw_calldata() -> Vec<u8> {
    function_selector(SIG_WITHDRAW).to_vec()
}

pub fn encode_create_bounty_calldata(is_open: bool, name: &str, description: &str) -> Vec<u8> {
    let sig = if is_open {
        SIG_CREATE_OPEN_BOUNTY
    } else {
        SIG_CREATE_SOLO_BOUNTY
    };
    let (name_tail, desc_tail) = (
        encode_abi_string_tail(name),
        encode_abi_string_tail(description),
    );
    let name_off = 2u64 * 32;
    let desc_off = name_off + name_tail.len() as u64;
    let mut out = Vec::with_capacity(4 + 64 + name_tail.len() + desc_tail.len());
    out.extend_from_slice(&function_selector(sig));
    out.extend_from_slice(&pad_u64_word(name_off));
    out.extend_from_slice(&pad_u64_word(desc_off));
    out.extend_from_slice(&name_tail);
    out.extend_from_slice(&desc_tail);
    out
}

pub fn encode_single_uint256_calldata(signature: &str, value: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(36);
    out.extend_from_slice(&function_selector(signature));
    out.extend_from_slice(&pad_u64_word(value));
    out
}

pub fn encode_two_uint256_calldata(signature: &str, a: u64, b: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(68);
    out.extend_from_slice(&function_selector(signature));
    out.extend_from_slice(&pad_u64_word(a));
    out.extend_from_slice(&pad_u64_word(b));
    out
}

pub fn encode_vote_claim_calldata(bounty_id: u64, vote_yes: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(68);
    out.extend_from_slice(&function_selector(SIG_VOTE_CLAIM));
    out.extend_from_slice(&pad_u64_word(bounty_id));
    out.extend_from_slice(&pad_u64_word(u64::from(vote_yes)));
    out
}

fn parse_rpc_quantity_u128(raw: &str, label: &str) -> Result<u128, PoidhError> {
    let hex_part = raw
        .trim()
        .strip_prefix("0x")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| PoidhError::RpcDecode(format!("Invalid hex quantity for {label}.")))?;
    u128::from_str_radix(hex_part, 16)
        .map_err(|_| PoidhError::RpcDecode(format!("Unparseable hex quantity for {label}.")))
}

fn parse_rpc_quantity_u64(raw: &str, label: &str) -> Result<u64, PoidhError> {
    u64::try_from(parse_rpc_quantity_u128(raw, label)?)
        .map_err(|_| PoidhError::RpcDecode(format!("Hex quantity overflows u64 for {label}.")))
}

fn parse_decimal_u128(raw: &str, label: &str) -> Result<u128, PoidhError> {
    let trimmed = raw.trim();
    parse_decimal_uint256_be(trimmed)
        .map_err(|_| PoidhError::TxRejected(format!("{label} must be a non-negative integer.")))?;
    if trimmed.len() > 1 && trimmed.starts_with('0') {
        return Err(PoidhError::TxRejected(format!(
            "{label} must not have leading zeros."
        )));
    }
    trimmed
        .parse::<u128>()
        .map_err(|_| PoidhError::TxRejected(format!("{label} exceeds supported ETH range.")))
}

fn parse_is_eoa_code(raw: &str) -> Result<bool, PoidhError> {
    let stripped = raw
        .trim()
        .strip_prefix("0x")
        .ok_or_else(|| PoidhError::RpcDecode("eth_getCode result missing 0x prefix.".into()))?;
    if !stripped.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(PoidhError::RpcDecode(
            "eth_getCode returned invalid hex.".into(),
        ));
    }
    Ok(stripped.is_empty())
}

fn decode_poidh_revert_message(err_obj: &Value) -> String {
    const KNOWN: &[(&str, &str)] = &[
        (
            "IssuerCannotClaim()",
            "The bounty issuer cannot submit a claim on their own bounty.",
        ),
        (
            "IssuerCannotWithdraw()",
            "The bounty issuer cannot withdraw from an open bounty directly.",
        ),
        (
            "WrongCaller()",
            "This wallet is not permitted to perform this action on this bounty.",
        ),
        (
            "MinimumBountyNotMet()",
            "Bounty reward is below the contract minimum.",
        ),
        (
            "MinimumContributionNotMet()",
            "Contribution is below the contract minimum.",
        ),
        (
            "NothingToWithdraw()",
            "No withdrawable ETH is currently available for this wallet.",
        ),
        (
            "NotOpenBounty()",
            "Only open multiplayer bounties support this action.",
        ),
        (
            "NotSoloBounty()",
            "Open bounties with external contributors must use contributor voting.",
        ),
        (
            "NotCancelledOpenBounty()",
            "Refund claims are only available after an open bounty is canceled.",
        ),
        (
            "NotActiveParticipant()",
            "Your POIDH wallet is not an active contributor on this bounty.",
        ),
        (
            "AlreadyVoted()",
            "Your POIDH wallet already voted in this round.",
        ),
        (
            "VotingOngoing()",
            "A claim vote is currently in progress on this bounty.",
        ),
        (
            "VotingEnded()",
            "The voting deadline for this round has already passed.",
        ),
        (
            "NoVotingPeriodSet()",
            "No active vote round exists on this bounty.",
        ),
        ("ClaimNotFound()", "Claim ID was not found on this bounty."),
        ("ClaimAlreadyAccepted()", "This claim was already accepted."),
        (
            "MaxParticipantsReached()",
            "This open bounty has reached its maximum contributor limit.",
        ),
        (
            "ContractsCannotCreateBounties()",
            "Contract wallets are not supported by POIDH v3.",
        ),
    ];
    let raw_msg = err_obj
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("Execution reverted");
    if let Some(data_hex) = err_obj
        .get("data")
        .and_then(Value::as_str)
        .and_then(|s| s.strip_prefix("0x"))
        && data_hex.len() >= 8
        && let Ok(sel_bytes) = hex::decode(&data_hex[..8])
        && let Ok(sel) = <[u8; 4]>::try_from(sel_bytes.as_slice())
    {
        for (sig, friendly) in KNOWN {
            if sel == function_selector(sig) {
                return (*friendly).to_string();
            }
        }
    }
    raw_msg.to_string()
}

fn compute_reviewed_intent_hash(op: &PoidhOpRecord) -> Result<String, PoidhError> {
    let calldata = decode_hex_result(&op.calldata_hex)?;
    let canonical = CanonicalPoidhIntent {
        version: "poidh-v3-intent-v1",
        action_kind: &op.action_kind,
        chain_id: op.chain_id,
        contract_address: op.contract_address.to_ascii_lowercase(),
        payer_address: op.payer_address.to_ascii_lowercase(),
        selector: op.selector.to_ascii_lowercase(),
        calldata_keccak256: format!("0x{}", hex::encode(keccak256(&calldata))),
        canonical_bounty_url: op.canonical_bounty_url.as_deref(),
        value_wei: &op.value_wei,
        nonce: op.nonce.to_string(),
        gas_limit: op.gas_limit.to_string(),
        max_fee_per_gas_wei: &op.max_fee_per_gas_wei,
        max_priority_fee_per_gas_wei: &op.max_priority_fee_per_gas_wei,
    };
    let jcs = canonical_jcs_bytes(&canonical)
        .map_err(|e| PoidhError::Journal(format!("Canonical intent serialization failed: {e}")))?;
    Ok(format!("0x{}", hex::encode(keccak256(&jcs))))
}

fn load_ops_journal(data_dir: &Path) -> Result<Vec<PoidhOpRecord>, PoidhError> {
    let path = ops_journal_path(data_dir);
    let Some(raw) =
        read_bounded_poidh_file_if_present(&path, MAX_JOURNAL_FILE_BYTES, "POIDH op journal")?
    else {
        return Ok(Vec::new());
    };
    serde_json::from_slice(&raw).map_err(|e| {
        let q = storage::quarantine_corrupt_file(&path, &raw, "poidh-ops")
            .map(|p| format!(" (quarantined to {})", p.display()))
            .unwrap_or_default();
        PoidhError::Journal(format!(
            "POIDH op journal corrupted ({e}){q}; stopped to protect your saved data."
        ))
    })
}

fn save_ops_journal(data_dir: &Path, ops: &[PoidhOpRecord]) -> Result<(), PoidhError> {
    let mut trimmed = ops.to_vec();
    if trimmed.len() > MAX_JOURNAL_ENTRIES {
        let (mut active, mut rest): (Vec<_>, Vec<_>) = trimmed.into_iter().partition(|o| {
            matches!(
                o.status,
                PoidhOpStatus::Dispatching | PoidhOpStatus::Submitted
            )
        });
        let keep = MAX_JOURNAL_ENTRIES.saturating_sub(active.len());
        if rest.len() > keep {
            rest = rest.split_off(rest.len() - keep);
        }
        active.extend(rest);
        trimmed = active;
    }
    let bytes = serde_json::to_vec_pretty(&trimmed)
        .map_err(|e| PoidhError::Journal(format!("Could not serialize POIDH op journal: {e}")))?;
    write_owner_only_atomically(&ops_journal_path(data_dir), &bytes)
        .map_err(|e| PoidhError::Journal(format!("Could not persist POIDH op journal: {e}")))
}

fn rpc_req(id: u64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

fn eth_call_req(id: u64, to: &str, data: String) -> Value {
    rpc_req(
        id,
        "eth_call",
        json!([{ "to": to, "data": data }, "latest"]),
    )
}

fn try_mutate_and_persist(
    data_dir: &Path,
    op_id: &str,
    f: impl FnOnce(&mut PoidhOpRecord) -> Result<bool, PoidhError>,
) -> Result<PoidhOpRecord, PoidhError> {
    with_poidh_lock(data_dir, || {
        let mut ops = load_ops_journal(data_dir)?;
        let op = ops
            .iter_mut()
            .find(|o| o.op_id == op_id)
            .ok_or_else(|| PoidhError::Journal("POIDH transaction record not found.".into()))?;
        if !f(op)? {
            return Ok(op.clone());
        }
        op.updated_at_utc = Utc::now().to_rfc3339();
        let updated = op.clone();
        save_ops_journal(data_dir, &ops)?;
        Ok(updated)
    })
}

pub fn list_poidh_ops(data_dir: &Path) -> Result<Vec<PoidhOpRecord>, PoidhError> {
    let mut ops = load_ops_journal(data_dir)?;
    ops.reverse();
    Ok(ops)
}

/// Reads native ETH balance, EOA code status, and v3 pull-payment `pendingWithdrawals`.
pub async fn query_poidh_wallet_balance(
    network: PoidhNetwork,
    address: &str,
    policy: &PoidhRpcPolicy,
) -> Result<PoidhChainBalance, PoidhError> {
    let trimmed = address.trim();
    if !is_valid_evm_address(trimmed) {
        return Err(PoidhError::InvalidAddress);
    }
    let contract = network.v3_core_contract();
    let pw_call = encode_address_call("pendingWithdrawals(address)", trimmed)?;
    let batch = vec![
        rpc_req(1, "eth_chainId", json!([])),
        rpc_req(2, "eth_getBalance", json!([trimmed, "latest"])),
        rpc_req(3, "eth_getCode", json!([trimmed, "latest"])),
        eth_call_req(4, contract, pw_call),
    ];
    let (rpc_endpoint, verified_via_tor, by_id) = send_rpc_batch(network, policy, batch).await?;
    verify_rpc_chain_id(&by_id, network.chain_id())?;

    let bal_wei = parse_rpc_quantity_u128(
        &extract_result_hex(&by_id, 2, "eth_getBalance")?,
        "eth_getBalance",
    )?
    .to_string();
    let is_eoa = parse_is_eoa_code(&extract_result_hex(&by_id, 3, "eth_getCode")?)?;
    let pw_wei = decode_uint256_word(&decode_hex_result(&extract_result_hex(
        &by_id,
        4,
        "pendingWithdrawals",
    )?)?)?;
    Ok(PoidhChainBalance {
        network,
        chain_id: network.chain_id(),
        address: trimmed.to_string(),
        balance_eth: format_wei_exact(&bal_wei),
        balance_wei: bal_wei,
        pending_withdrawal_eth: format_wei_exact(&pw_wei),
        has_withdrawable: pw_wei != "0",
        pending_withdrawal_wei: pw_wei,
        is_eoa,
        rpc_endpoint,
        verified_via_tor,
        checked_at_utc: Utc::now().to_rfc3339(),
    })
}

fn validate_title_and_desc<'a>(
    name: &'a str,
    description: &'a str,
    noun: &str,
) -> Result<(&'a str, &'a str), PoidhError> {
    let (clean_name, clean_desc) = (name.trim(), description.trim());
    if clean_name.is_empty()
        || clean_name.chars().count() > MAX_CLAIM_NAME_CHARS
        || clean_name.chars().any(char::is_control)
    {
        return Err(PoidhError::TxRejected(format!(
            "{noun} title must be 1–200 printable characters."
        )));
    }
    if clean_desc.is_empty() || clean_desc.chars().count() > MAX_CLAIM_DESC_CHARS {
        return Err(PoidhError::TxRejected(format!(
            "{noun} description must be 1–4,000 characters."
        )));
    }
    Ok((clean_name, clean_desc))
}

fn ensure_public_text_clean(
    req: &PoidhPrepareTxRequest<'_>,
    combined: &str,
    label: &str,
) -> Result<(), PoidhError> {
    let probe: String = combined.chars().take(8_000).collect();
    let corpus = collect_private_corpus_from_data_dir(req.data_dir, &probe, req.private_corpus);
    let leak = scan_for_disclosure(combined.as_bytes(), req.private_terms, &corpus);
    if leak.secret_count > 0
        || leak.pii_count > 0
        || !leak.private_term_hits.is_empty()
        || !leak.corpus_overlap_hits.is_empty()
    {
        return Err(PoidhError::Blocked(format!(
            "{label} matched private terms, PII, or secrets. Remove sensitive text before preparing."
        )));
    }
    Ok(())
}

fn validate_and_encode_action(
    req: &PoidhPrepareTxRequest<'_>,
) -> Result<PreparedAction, PoidhError> {
    let prepared = match &req.action {
        PoidhTxAction::CreateClaim {
            bounty_url,
            name,
            description,
            proof_url,
        } => {
            let id = PoidhCanonicalId::parse_link(bounty_url)?;
            let (clean_name, clean_desc) = validate_title_and_desc(name, description, "Claim")?;
            let url_report = validate_proof_url(proof_url)?;
            let combined = format!("{clean_name}\n{clean_desc}\n{}", url_report.normalized_url);
            ensure_public_text_clean(req, &combined, "Claim text or proof link")?;
            let calldata = encode_create_claim_calldata(
                id.contract_id,
                clean_name,
                clean_desc,
                &url_report.normalized_url,
            );
            let summary_lines = vec![
                format!(
                    "Bounty: {} #{} (v3 #{})",
                    id.network.display_name(),
                    id.number,
                    id.contract_id
                ),
                format!("Claim title: {clean_name}"),
                format!("Proof link: {}", url_report.normalized_url),
                "Submits a public on-chain claim and mints the claim NFT into POIDH escrow.".into(),
            ];
            PreparedAction {
                network: id.network,
                canonical_id: Some(id),
                action_kind: "createClaim",
                action_label: "Submit proof claim",
                calldata,
                value_wei: 0,
                summary_lines,
            }
        }
        PoidhTxAction::JoinOpenBounty {
            bounty_url,
            amount_wei,
        } => {
            let id = PoidhCanonicalId::parse_link(bounty_url)?;
            let wei = parse_decimal_u128(amount_wei, "Contribution amount")?;
            if wei == 0 {
                return Err(PoidhError::TxRejected(
                    "Contribution amount must be positive.".into(),
                ));
            }
            let calldata = encode_join_open_bounty_calldata(id.contract_id);
            let summary_lines = vec![
                format!(
                    "Bounty: {} #{} (v3 #{})",
                    id.network.display_name(),
                    id.number,
                    id.contract_id
                ),
                format!("Contribution: {}", format_wei_exact(&wei.to_string())),
                "Adds ETH to an open multiplayer bounty pool on POIDH v3.".into(),
            ];
            PreparedAction {
                network: id.network,
                canonical_id: Some(id),
                action_kind: "joinOpenBounty",
                action_label: "Add ETH to open bounty",
                calldata,
                value_wei: wei,
                summary_lines,
            }
        }
        PoidhTxAction::Withdraw { network } => PreparedAction {
            network: *network,
            canonical_id: None,
            action_kind: "withdraw",
            action_label: "Withdraw pending ETH",
            calldata: encode_withdraw_calldata(),
            value_wei: 0,
            summary_lines: vec![
                format!("Network: {}", network.display_name()),
                "Pulls pending POIDH v3 ETH back to your POIDH Work Wallet.".into(),
            ],
        },
        PoidhTxAction::CreateSoloBounty {
            network,
            name,
            description,
            amount_wei,
        }
        | PoidhTxAction::CreateOpenBounty {
            network,
            name,
            description,
            amount_wei,
        } => {
            let is_open = matches!(req.action, PoidhTxAction::CreateOpenBounty { .. });
            let (clean_name, clean_desc) = validate_title_and_desc(name, description, "Bounty")?;
            let wei = parse_decimal_u128(amount_wei, "Bounty reward")?;
            if wei == 0 {
                return Err(PoidhError::TxRejected(
                    "Bounty reward must be positive.".into(),
                ));
            }
            ensure_public_text_clean(
                req,
                &format!("{clean_name}\n{clean_desc}"),
                "Bounty title or description",
            )?;
            PreparedAction {
                network: *network,
                canonical_id: None,
                action_kind: if is_open {
                    "createOpenBounty"
                } else {
                    "createSoloBounty"
                },
                action_label: if is_open {
                    "Create open bounty"
                } else {
                    "Create solo bounty"
                },
                calldata: encode_create_bounty_calldata(is_open, clean_name, clean_desc),
                value_wei: wei,
                summary_lines: vec![
                    format!(
                        "Network: {} · {}",
                        network.display_name(),
                        if is_open { "Open multiplayer" } else { "Solo" }
                    ),
                    format!("Title: {clean_name}"),
                    format!("Initial reward: {}", format_wei_exact(&wei.to_string())),
                    "Publishes a public on-chain bounty on POIDH v3 and locks ETH in the contract."
                        .into(),
                ],
            }
        }
        PoidhTxAction::WithdrawFromOpenBounty { bounty_url } => {
            let id = PoidhCanonicalId::parse_link(bounty_url)?;
            PreparedAction {
                network: id.network,
                action_kind: "withdrawFromOpenBounty",
                action_label: "Leave open bounty pool",
                calldata: encode_single_uint256_calldata(
                    SIG_WITHDRAW_FROM_OPEN_BOUNTY,
                    id.contract_id,
                ),
                value_wei: 0,
                summary_lines: vec![
                    format!(
                        "Bounty: {} #{} (v3 #{})",
                        id.network.display_name(),
                        id.number,
                        id.contract_id
                    ),
                    "Credits your open-bounty contribution to pendingWithdrawals (call Withdraw next)."
                        .into(),
                ],
                canonical_id: Some(id),
            }
        }
        PoidhTxAction::CancelSoloBounty { bounty_url } => {
            let id = PoidhCanonicalId::parse_link(bounty_url)?;
            PreparedAction {
                network: id.network,
                action_kind: "cancelSoloBounty",
                action_label: "Cancel solo bounty",
                calldata: encode_single_uint256_calldata(SIG_CANCEL_SOLO_BOUNTY, id.contract_id),
                value_wei: 0,
                summary_lines: vec![
                    format!(
                        "Bounty: {} #{} (v3 #{})",
                        id.network.display_name(),
                        id.number,
                        id.contract_id
                    ),
                    "Cancels your solo bounty and credits the refund to pendingWithdrawals.".into(),
                ],
                canonical_id: Some(id),
            }
        }
        PoidhTxAction::CancelOpenBounty { bounty_url } => {
            let id = PoidhCanonicalId::parse_link(bounty_url)?;
            PreparedAction {
                network: id.network,
                action_kind: "cancelOpenBounty",
                action_label: "Cancel open bounty",
                calldata: encode_single_uint256_calldata(SIG_CANCEL_OPEN_BOUNTY, id.contract_id),
                value_wei: 0,
                summary_lines: vec![
                    format!(
                        "Bounty: {} #{} (v3 #{})",
                        id.network.display_name(),
                        id.number,
                        id.contract_id
                    ),
                    "Cancels your open bounty; contributors claim refunds separately via pendingWithdrawals."
                        .into(),
                ],
                canonical_id: Some(id),
            }
        }
        PoidhTxAction::ClaimRefundFromCancelledOpenBounty { bounty_url } => {
            let id = PoidhCanonicalId::parse_link(bounty_url)?;
            PreparedAction {
                network: id.network,
                action_kind: "claimRefundFromCancelledOpenBounty",
                action_label: "Claim canceled pool refund",
                calldata: encode_single_uint256_calldata(
                    SIG_CLAIM_REFUND_CANCELLED,
                    id.contract_id,
                ),
                value_wei: 0,
                summary_lines: vec![
                    format!(
                        "Bounty: {} #{} (v3 #{})",
                        id.network.display_name(),
                        id.number,
                        id.contract_id
                    ),
                    "Credits your canceled open-bounty refund to pendingWithdrawals (call Withdraw next)."
                        .into(),
                ],
                canonical_id: Some(id),
            }
        }
        PoidhTxAction::AcceptClaim {
            bounty_url,
            claim_id,
        } => {
            let id = PoidhCanonicalId::parse_link(bounty_url)?;
            if *claim_id == 0 {
                return Err(PoidhError::TxRejected(
                    "Claim ID must be greater than zero.".into(),
                ));
            }
            PreparedAction {
                network: id.network,
                action_kind: "acceptClaim",
                action_label: "Accept proof claim",
                calldata: encode_two_uint256_calldata(SIG_ACCEPT_CLAIM, id.contract_id, *claim_id),
                value_wei: 0,
                summary_lines: vec![
                    format!(
                        "Bounty: {} #{} (v3 #{}) · Claim #{}",
                        id.network.display_name(),
                        id.number,
                        id.contract_id,
                        claim_id
                    ),
                    "Finalizes bounty, credits claimant pendingWithdrawals (2.5% fee), and transfers claim NFT."
                        .into(),
                ],
                canonical_id: Some(id),
            }
        }
        PoidhTxAction::SubmitClaimForVote {
            bounty_url,
            claim_id,
        } => {
            let id = PoidhCanonicalId::parse_link(bounty_url)?;
            if *claim_id == 0 {
                return Err(PoidhError::TxRejected(
                    "Claim ID must be greater than zero.".into(),
                ));
            }
            PreparedAction {
                network: id.network,
                action_kind: "submitClaimForVote",
                action_label: "Start contributor vote",
                calldata: encode_two_uint256_calldata(
                    SIG_SUBMIT_CLAIM_FOR_VOTE,
                    id.contract_id,
                    *claim_id,
                ),
                value_wei: 0,
                summary_lines: vec![
                    format!(
                        "Bounty: {} #{} (v3 #{}) · Claim #{}",
                        id.network.display_name(),
                        id.number,
                        id.contract_id,
                        claim_id
                    ),
                    "Starts a 48-hour contribution-weighted vote and snapshots contributor weights."
                        .into(),
                ],
                canonical_id: Some(id),
            }
        }
        PoidhTxAction::VoteClaim {
            bounty_url,
            vote_yes,
        } => {
            let id = PoidhCanonicalId::parse_link(bounty_url)?;
            PreparedAction {
                network: id.network,
                action_kind: "voteClaim",
                action_label: if *vote_yes {
                    "Vote Yes on claim"
                } else {
                    "Vote No on claim"
                },
                calldata: encode_vote_claim_calldata(id.contract_id, *vote_yes),
                value_wei: 0,
                summary_lines: vec![
                    format!(
                        "Bounty: {} #{} (v3 #{})",
                        id.network.display_name(),
                        id.number,
                        id.contract_id
                    ),
                    format!(
                        "Vote: {}",
                        if *vote_yes {
                            "Approve claim (Yes)"
                        } else {
                            "Reject claim (No)"
                        }
                    ),
                    "Casts your contribution-weighted vote for the active round on POIDH v3."
                        .into(),
                ],
                canonical_id: Some(id),
            }
        }
        PoidhTxAction::ResolveVote { bounty_url } => {
            let id = PoidhCanonicalId::parse_link(bounty_url)?;
            PreparedAction {
                network: id.network,
                action_kind: "resolveVote",
                action_label: "Resolve contributor vote",
                calldata: encode_single_uint256_calldata(SIG_RESOLVE_VOTE, id.contract_id),
                value_wei: 0,
                summary_lines: vec![
                    format!(
                        "Bounty: {} #{} (v3 #{})",
                        id.network.display_name(),
                        id.number,
                        id.contract_id
                    ),
                    "Finalizes the expired vote round on chain (passes if Yes > 50% of cast weight)."
                        .into(),
                ],
                canonical_id: Some(id),
            }
        }
    };
    if prepared.calldata.len() < 4
        || !is_allowed_v3_selector([
            prepared.calldata[0],
            prepared.calldata[1],
            prepared.calldata[2],
            prepared.calldata[3],
        ])
    {
        return Err(PoidhError::TxRejected(
            "Transaction selector is outside the POIDH v3 allowlist.".into(),
        ));
    }
    Ok(prepared)
}

fn verify_live_preconditions(
    action: &PoidhTxAction,
    prepared: &mut PreparedAction,
    payer: &str,
    block_timestamp: Option<u64>,
    by_id: &HashMap<u64, Value>,
) -> Result<(), PoidhError> {
    match action {
        PoidhTxAction::Withdraw { .. } => {
            let pw_wei = decode_uint256_word(&decode_hex_result(&extract_result_hex(
                by_id,
                7,
                "pendingWithdrawals",
            )?)?)?;
            if pw_wei == "0" {
                return Err(PoidhError::TxRejected(
                    "Nothing to withdraw on this network for your POIDH Work Wallet.".into(),
                ));
            }
            prepared.summary_lines.insert(
                1,
                format!("Withdrawable amount: {}", format_wei_exact(&pw_wei)),
            );
            return Ok(());
        }
        PoidhTxAction::CreateSoloBounty { .. } | PoidhTxAction::CreateOpenBounty { .. } => {
            let min_str = decode_uint256_word(&decode_hex_result(&extract_result_hex(
                by_id,
                7,
                "MIN_BOUNTY_AMOUNT",
            )?)?)?;
            if prepared.value_wei < parse_decimal_u128(&min_str, "MIN_BOUNTY_AMOUNT")? {
                return Err(PoidhError::TxRejected(format!(
                    "Bounty reward {} is below the on-chain minimum {}.",
                    format_wei_exact(&prepared.value_wei.to_string()),
                    format_wei_exact(&min_str),
                )));
            }
            return Ok(());
        }
        _ => {}
    }

    let id = prepared.canonical_id.as_ref().ok_or_else(|| {
        PoidhError::TxRejected("Missing canonical bounty ID for bounty transaction.".into())
    })?;
    let bounty_bytes = decode_hex_result(&extract_result_hex(by_id, 7, "bounties")?)?;
    if bounty_bytes.is_empty() {
        return Err(PoidhError::TxRejected(
            "Bounty not found on POIDH v3 contract.".into(),
        ));
    }
    let bounty = decode_bounty_tuple(&bounty_bytes)?;
    if bounty.issuer == ZERO_ADDRESS || bounty.id != id.contract_id {
        return Err(PoidhError::TxRejected(
            "Bounty ID does not exist on v3 contract.".into(),
        ));
    }
    let voting_bytes =
        decode_hex_result(&extract_result_hex(by_id, 8, "bountyCurrentVotingClaim")?)?;
    let voting_claim = if voting_bytes.len() >= 32 {
        word_to_u64(&voting_bytes[..32])?
    } else {
        0
    };
    let is_issuer = bounty.issuer.eq_ignore_ascii_case(payer);

    if matches!(
        action,
        PoidhTxAction::ClaimRefundFromCancelledOpenBounty { .. }
    ) {
        if !bounty.claimer.eq_ignore_ascii_case(&bounty.issuer) {
            return Err(PoidhError::TxRejected(
                "This bounty is not canceled; refunds can only be claimed after cancellation."
                    .into(),
            ));
        }
        if is_issuer {
            return Err(PoidhError::TxRejected(
                "Issuer refunds are credited automatically on cancellation; call Withdraw instead."
                    .into(),
            ));
        }
        let part_bytes = decode_hex_result(&extract_result_hex(by_id, 10, "getParticipants")?)?;
        if decode_participants_count_abi(&part_bytes)? == 0 {
            return Err(PoidhError::TxRejected(
                "Only open multiplayer bounties have contributor refunds.".into(),
            ));
        }
        return Ok(());
    }

    if bounty.claimer != ZERO_ADDRESS {
        return Err(PoidhError::TxRejected(
            "This bounty is already closed or canceled.".into(),
        ));
    }

    match action {
        PoidhTxAction::CreateClaim { .. } => {
            if voting_claim > 0 {
                return Err(PoidhError::TxRejected(
                    "Voting is currently active on this bounty.".into(),
                ));
            }
            if is_issuer {
                return Err(PoidhError::TxRejected(
                    "Your POIDH wallet is the issuer of this bounty and cannot submit a claim."
                        .into(),
                ));
            }
        }
        PoidhTxAction::JoinOpenBounty { .. } => {
            if voting_claim > 0 {
                return Err(PoidhError::TxRejected(
                    "Voting is currently active on this bounty.".into(),
                ));
            }
            if is_issuer {
                return Err(PoidhError::TxRejected(
                    "Your POIDH wallet is the issuer and cannot join as an external contributor."
                        .into(),
                ));
            }
            let min_str = decode_uint256_word(&decode_hex_result(&extract_result_hex(
                by_id,
                9,
                "MIN_CONTRIBUTION",
            )?)?)?;
            if prepared.value_wei < parse_decimal_u128(&min_str, "MIN_CONTRIBUTION")? {
                return Err(PoidhError::TxRejected(format!(
                    "Contribution {} is below the on-chain minimum {}.",
                    format_wei_exact(&prepared.value_wei.to_string()),
                    format_wei_exact(&min_str),
                )));
            }
            let part_bytes = decode_hex_result(&extract_result_hex(by_id, 10, "getParticipants")?)?;
            if decode_participants_count_abi(&part_bytes)? == 0 {
                return Err(PoidhError::TxRejected(
                    "Only open multiplayer bounties accept additional contributors.".into(),
                ));
            }
        }
        PoidhTxAction::WithdrawFromOpenBounty { .. } => {
            if voting_claim > 0 {
                return Err(PoidhError::TxRejected(
                    "Cannot withdraw from an open bounty while a vote is active.".into(),
                ));
            }
            if is_issuer {
                return Err(PoidhError::TxRejected(
                    "The bounty issuer cannot withdraw directly; cancel the bounty instead.".into(),
                ));
            }
            let part_bytes = decode_hex_result(&extract_result_hex(by_id, 10, "getParticipants")?)?;
            if decode_participants_count_abi(&part_bytes)? == 0 {
                return Err(PoidhError::TxRejected(
                    "This is a solo bounty, not an open pool.".into(),
                ));
            }
        }
        PoidhTxAction::CancelSoloBounty { .. } => {
            if !is_issuer {
                return Err(PoidhError::TxRejected(
                    "Only the bounty issuer can cancel this bounty.".into(),
                ));
            }
            let part_bytes = decode_hex_result(&extract_result_hex(by_id, 10, "getParticipants")?)?;
            if decode_participants_count_abi(&part_bytes)? != 0 {
                return Err(PoidhError::TxRejected(
                    "This is an open bounty; use Cancel Open Bounty instead.".into(),
                ));
            }
        }
        PoidhTxAction::CancelOpenBounty { .. } => {
            if voting_claim > 0 {
                return Err(PoidhError::TxRejected(
                    "Cannot cancel while a vote is active.".into(),
                ));
            }
            if !is_issuer {
                return Err(PoidhError::TxRejected(
                    "Only the bounty issuer can cancel this bounty.".into(),
                ));
            }
            let part_bytes = decode_hex_result(&extract_result_hex(by_id, 10, "getParticipants")?)?;
            if decode_participants_count_abi(&part_bytes)? == 0 {
                return Err(PoidhError::TxRejected(
                    "This is a solo bounty; use Cancel Solo Bounty instead.".into(),
                ));
            }
        }
        PoidhTxAction::AcceptClaim { claim_id, .. }
        | PoidhTxAction::SubmitClaimForVote { claim_id, .. } => {
            if voting_claim > 0 {
                return Err(PoidhError::TxRejected(
                    "Voting is already active on this bounty.".into(),
                ));
            }
            if !is_issuer {
                return Err(PoidhError::TxRejected(
                    "Only the bounty issuer can accept claims or start contributor voting.".into(),
                ));
            }
            let part_bytes = decode_hex_result(&extract_result_hex(by_id, 10, "getParticipants")?)?;
            let participants = decode_participants_count_abi(&part_bytes)?;
            let claim_bytes = decode_hex_result(&extract_result_hex(by_id, 11, "claims")?)?;
            let claim = decode_claim_tuple(&claim_bytes)?;
            if claim.issuer == ZERO_ADDRESS
                || claim.bounty_id != id.contract_id
                || claim.id != *claim_id
            {
                return Err(PoidhError::TxRejected(
                    "Claim was not found on this bounty.".into(),
                ));
            }
            if claim.accepted {
                return Err(PoidhError::TxRejected(
                    "This claim was already accepted.".into(),
                ));
            }
            if matches!(action, PoidhTxAction::AcceptClaim { .. }) {
                if participants > 0 {
                    let ext_bytes = decode_hex_result(&extract_result_hex(
                        by_id,
                        12,
                        "everHadExternalContributor",
                    )?)?;
                    if decode_bool_word(&ext_bytes)? {
                        return Err(PoidhError::TxRejected(
                            "This open bounty has external contributors; start a contributor vote instead of direct acceptance."
                                .into(),
                        ));
                    }
                }
            } else if participants == 0 {
                return Err(PoidhError::TxRejected(
                    "Solo bounties do not use voting; accept the claim directly instead.".into(),
                ));
            }
        }
        PoidhTxAction::VoteClaim { .. } | PoidhTxAction::ResolveVote { .. } => {
            let part_bytes = decode_hex_result(&extract_result_hex(by_id, 10, "getParticipants")?)?;
            if decode_participants_count_abi(&part_bytes)? == 0 {
                return Err(PoidhError::TxRejected(
                    "Voting only applies to open bounties.".into(),
                ));
            }
            if voting_claim == 0 {
                return Err(PoidhError::TxRejected(
                    "No active vote round exists on this bounty.".into(),
                ));
            }
            let tracker = decode_voting_tracker(&decode_hex_result(&extract_result_hex(
                by_id,
                11,
                "bountyVotingTracker",
            )?)?)?;
            let now_ts = block_timestamp.ok_or_else(|| {
                PoidhError::RpcDecode(
                    "Latest block missing timestamp for vote deadline check.".into(),
                )
            })?;
            if matches!(action, PoidhTxAction::VoteClaim { .. }) {
                if now_ts >= tracker.deadline_unix {
                    return Err(PoidhError::TxRejected(
                        "The voting deadline has passed; resolve the vote instead.".into(),
                    ));
                }
                prepared
                    .summary_lines
                    .insert(1, format!("Voting on claim #{voting_claim}"));
            } else {
                if now_ts < tracker.deadline_unix {
                    return Err(PoidhError::TxRejected(
                        "Voting is still ongoing; wait until the deadline passes before resolving."
                            .into(),
                    ));
                }
                prepared.summary_lines.insert(
                    1,
                    format!(
                        "Tally for claim #{voting_claim}: Yes {} vs No {}",
                        format_wei_exact(&tracker.yes_wei),
                        format_wei_exact(&tracker.no_wei),
                    ),
                );
            }
        }
        PoidhTxAction::Withdraw { .. }
        | PoidhTxAction::CreateSoloBounty { .. }
        | PoidhTxAction::CreateOpenBounty { .. }
        | PoidhTxAction::ClaimRefundFromCancelledOpenBounty { .. } => {}
    }
    Ok(())
}

/// Prepares, verifies live on-chain preconditions, simulates via `eth_call`, estimates EIP-1559
/// gas, computes `reviewedIntentHash`, and persists a `Prepared` op record (`0600`).
pub async fn prepare_poidh_tx(
    req: &PoidhPrepareTxRequest<'_>,
) -> Result<PoidhOpRecord, PoidhError> {
    prepare_poidh_tx_inner(req, None).await
}

/// Prepares an unsigned agent-proposed POIDH v3 transaction (`Prepared` only, zero signing),
/// tagged with proposer metadata and `policy_epoch` for Personal Agent Home review.
pub async fn prepare_poidh_tx_proposal(
    req: &PoidhPrepareTxRequest<'_>,
    proposed_by: &str,
    rationale: &str,
    policy_epoch: u64,
) -> Result<PoidhOpRecord, PoidhError> {
    let clean_proposer = proposed_by.trim();
    let clean_rationale = rationale.trim();
    if clean_rationale.is_empty() || clean_rationale.chars().count() > 500 {
        return Err(PoidhError::TxRejected(
            "Proposal rationale must be between 1 and 500 characters.".into(),
        ));
    }
    let proposer = if clean_proposer.is_empty() {
        "Connected Agent".to_string()
    } else {
        clean_proposer.chars().take(120).collect()
    };
    prepare_poidh_tx_inner(
        req,
        Some((proposer, clean_rationale.to_string(), policy_epoch)),
    )
    .await
}

async fn prepare_poidh_tx_inner(
    req: &PoidhPrepareTxRequest<'_>,
    proposal_meta: Option<(String, String, u64)>,
) -> Result<PoidhOpRecord, PoidhError> {
    let signer = load_poidh_signer(req.data_dir)?
        .ok_or_else(|| PoidhError::Wallet("Create a POIDH Work Wallet first.".into()))?;
    let payer = signer.payer_address().to_string();
    let mut prep = validate_and_encode_action(req)?;
    let contract = prep.network.v3_core_contract();

    let mut state_batch = vec![
        rpc_req(1, "eth_chainId", json!([])),
        rpc_req(2, "eth_getCode", json!([&payer, "latest"])),
        rpc_req(3, "eth_getBalance", json!([&payer, "latest"])),
        rpc_req(4, "eth_getTransactionCount", json!([&payer, "pending"])),
        rpc_req(5, "eth_getBlockByNumber", json!(["latest", false])),
        rpc_req(6, "eth_maxPriorityFeePerGas", json!([])),
    ];
    match &req.action {
        PoidhTxAction::Withdraw { .. } => {
            state_batch.push(eth_call_req(
                7,
                contract,
                encode_address_call("pendingWithdrawals(address)", &payer)?,
            ));
        }
        PoidhTxAction::CreateSoloBounty { .. } | PoidhTxAction::CreateOpenBounty { .. } => {
            state_batch.push(eth_call_req(
                7,
                contract,
                encode_empty_call("MIN_BOUNTY_AMOUNT()"),
            ));
        }
        _ => {
            let id = prep
                .canonical_id
                .as_ref()
                .ok_or_else(|| PoidhError::TxRejected("Missing canonical bounty ID.".into()))?;
            state_batch.push(eth_call_req(
                7,
                contract,
                encode_uint256_call("bounties(uint256)", id.contract_id),
            ));
            state_batch.push(eth_call_req(
                8,
                contract,
                encode_uint256_call("bountyCurrentVotingClaim(uint256)", id.contract_id),
            ));
            if matches!(req.action, PoidhTxAction::JoinOpenBounty { .. }) {
                state_batch.push(eth_call_req(
                    9,
                    contract,
                    encode_empty_call("MIN_CONTRIBUTION()"),
                ));
            }
            if !matches!(req.action, PoidhTxAction::CreateClaim { .. }) {
                state_batch.push(eth_call_req(
                    10,
                    contract,
                    encode_uint256_call("getParticipants(uint256)", id.contract_id),
                ));
            }
            match req.action {
                PoidhTxAction::AcceptClaim { claim_id, .. } => {
                    state_batch.push(eth_call_req(
                        11,
                        contract,
                        encode_uint256_call("claims(uint256)", claim_id),
                    ));
                    state_batch.push(eth_call_req(
                        12,
                        contract,
                        encode_uint256_call("everHadExternalContributor(uint256)", id.contract_id),
                    ));
                }
                PoidhTxAction::SubmitClaimForVote { claim_id, .. } => {
                    state_batch.push(eth_call_req(
                        11,
                        contract,
                        encode_uint256_call("claims(uint256)", claim_id),
                    ));
                }
                PoidhTxAction::VoteClaim { .. } | PoidhTxAction::ResolveVote { .. } => {
                    state_batch.push(eth_call_req(
                        11,
                        contract,
                        encode_uint256_call("bountyVotingTracker(uint256)", id.contract_id),
                    ));
                }
                _ => {}
            }
        }
    }

    let (rpc_endpoint, verified_via_tor, state_by_id) =
        send_rpc_batch(prep.network, req.policy, state_batch).await?;
    verify_rpc_chain_id(&state_by_id, prep.network.chain_id())?;
    if !parse_is_eoa_code(&extract_result_hex(&state_by_id, 2, "eth_getCode")?)? {
        return Err(PoidhError::TxRejected(
            "POIDH v3 requires a standard EOA wallet; contract wallets are not supported.".into(),
        ));
    }
    let balance_wei = parse_rpc_quantity_u128(
        &extract_result_hex(&state_by_id, 3, "eth_getBalance")?,
        "eth_getBalance",
    )?;
    let nonce = parse_rpc_quantity_u64(
        &extract_result_hex(&state_by_id, 4, "eth_getTransactionCount")?,
        "eth_getTransactionCount",
    )?;
    let block_timestamp = state_by_id
        .get(&5)
        .and_then(|v| v.pointer("/result/timestamp"))
        .and_then(Value::as_str)
        .and_then(|h| parse_rpc_quantity_u64(h, "block.timestamp").ok());
    let base_fee = state_by_id
        .get(&5)
        .and_then(|v| v.pointer("/result/baseFeePerGas"))
        .and_then(Value::as_str)
        .and_then(|h| parse_rpc_quantity_u128(h, "baseFeePerGas").ok())
        .unwrap_or(1_000_000);
    let prio_fee = extract_result_hex(&state_by_id, 6, "eth_maxPriorityFeePerGas")
        .ok()
        .and_then(|h| parse_rpc_quantity_u128(&h, "eth_maxPriorityFeePerGas").ok())
        .unwrap_or(1_000_000)
        .max(MIN_PRIORITY_FEE_WEI);
    let max_fee = base_fee
        .checked_mul(2)
        .and_then(|doubled| doubled.checked_add(prio_fee))
        .ok_or_else(|| PoidhError::RpcDecode("RPC fee quote overflows u128.".into()))?
        .max(prio_fee);

    verify_live_preconditions(
        &req.action,
        &mut prep,
        &payer,
        block_timestamp,
        &state_by_id,
    )?;

    let calldata_hex = format!("0x{}", hex::encode(&prep.calldata));
    let tx_obj = json!({
        "from": &payer,
        "to": contract,
        "value": format!("0x{:x}", prep.value_wei),
        "data": &calldata_hex,
    });
    let sim_batch = vec![
        rpc_req(1, "eth_chainId", json!([])),
        rpc_req(2, "eth_call", json!([&tx_obj, "latest"])),
        rpc_req(3, "eth_estimateGas", json!([&tx_obj])),
    ];
    let (_, _, sim_by_id) = send_rpc_batch(prep.network, req.policy, sim_batch).await?;
    verify_rpc_chain_id(&sim_by_id, prep.network.chain_id())?;
    if let Some(err) = sim_by_id.get(&2).and_then(|v| v.get("error")) {
        return Err(PoidhError::TxRejected(format!(
            "Simulation reverted: {}",
            decode_poidh_revert_message(err)
        )));
    }
    let _ = extract_result_hex(&sim_by_id, 2, "eth_call simulation")?;
    if let Some(err) = sim_by_id.get(&3).and_then(|v| v.get("error")) {
        return Err(PoidhError::TxRejected(format!(
            "Gas estimation failed: {}",
            decode_poidh_revert_message(err)
        )));
    }
    let est_gas = parse_rpc_quantity_u64(
        &extract_result_hex(&sim_by_id, 3, "eth_estimateGas")?,
        "eth_estimateGas",
    )?;
    if est_gas > MAX_GAS_LIMIT {
        return Err(PoidhError::TxRejected(format!(
            "Estimated gas ({est_gas}) exceeds safety cap ({MAX_GAS_LIMIT})."
        )));
    }
    let gas_limit = est_gas
        .saturating_mul(120)
        .div_ceil(100)
        .clamp(MIN_GAS_LIMIT, MAX_GAS_LIMIT);
    let est_fee_wei = u128::from(gas_limit)
        .checked_mul(max_fee)
        .ok_or_else(|| PoidhError::RpcDecode("Estimated max gas fee overflows u128.".into()))?;
    let total_req = prep
        .value_wei
        .checked_add(est_fee_wei)
        .ok_or_else(|| PoidhError::RpcDecode("Total required ETH overflows u128.".into()))?;
    if balance_wei < total_req {
        return Err(PoidhError::TxRejected(format!(
            "Insufficient ETH on {} ({} available; need at least {} including gas).",
            prep.network.display_name(),
            format_wei_exact(&balance_wei.to_string()),
            format_wei_exact(&total_req.to_string()),
        )));
    }

    let now = Utc::now();
    let value_str = prep.value_wei.to_string();
    let fee_str = est_fee_wei.to_string();
    let mut record = PoidhOpRecord {
        op_id: Uuid::new_v4().to_string(),
        status: PoidhOpStatus::Prepared,
        action_kind: prep.action_kind.into(),
        action_label: prep.action_label.into(),
        network: prep.network,
        chain_id: prep.network.chain_id(),
        contract_address: contract.into(),
        payer_address: payer,
        canonical_bounty_url: prep.canonical_id.map(|c| c.canonical_url),
        selector: format!("0x{}", hex::encode(&prep.calldata[..4])),
        calldata_hex,
        value_eth: format_wei_exact(&value_str),
        value_wei: value_str,
        nonce,
        gas_limit,
        max_priority_fee_per_gas_wei: prio_fee.to_string(),
        max_fee_per_gas_wei: max_fee.to_string(),
        estimated_max_fee_eth: format_wei_exact(&fee_str),
        estimated_max_fee_wei: fee_str,
        summary_lines: prep.summary_lines,
        reviewed_intent_hash: String::new(),
        rpc_endpoint,
        verified_via_tor,
        created_at_utc: now.to_rfc3339(),
        expires_at_utc: (now + Duration::minutes(PREPARED_TTL_MINUTES)).to_rfc3339(),
        updated_at_utc: now.to_rfc3339(),
        tx_hash: None,
        block_number: None,
        last_error: None,
        proposed_by: proposal_meta.as_ref().map(|(p, _, _)| p.clone()),
        proposal_rationale: proposal_meta.as_ref().map(|(_, r, _)| r.clone()),
        policy_epoch: proposal_meta.as_ref().map(|(_, _, e)| *e),
    };
    record.reviewed_intent_hash = compute_reviewed_intent_hash(&record)?;
    with_poidh_lock(req.data_dir, || {
        let mut ops = load_ops_journal(req.data_dir)?;
        ops.push(record.clone());
        save_ops_journal(req.data_dir, &ops)
    })?;
    Ok(record)
}

/// Dismisses a `Prepared` (unsigned) POIDH op or agent proposal from `ops.json`.
/// Refuses to delete any op that has already entered dispatch or broadcast.
pub fn dismiss_prepared_poidh_op(data_dir: &Path, op_id: &str) -> Result<bool, PoidhError> {
    with_poidh_lock(data_dir, || {
        let mut ops = load_ops_journal(data_dir)?;
        let Some(pos) = ops.iter().position(|o| o.op_id == op_id) else {
            return Ok(false);
        };
        if ops[pos].status != PoidhOpStatus::Prepared {
            return Err(PoidhError::TxRejected(
                "Only unsigned prepared proposals can be dismissed.".into(),
            ));
        }
        ops.remove(pos);
        save_ops_journal(data_dir, &ops)?;
        Ok(true)
    })
}

fn verify_proposal_policy_epoch(data_dir: &Path, op: &PoidhOpRecord) -> Result<(), PoidhError> {
    if op.proposed_by.is_some() || op.policy_epoch.is_some_and(|e| e > 0) {
        let recorded_epoch = op.policy_epoch.filter(|&e| e > 0).ok_or_else(|| {
            PoidhError::TxRejected(
                "This agent proposal is missing a live policy epoch. Dismiss it and prepare a fresh proposal."
                    .into(),
            )
        })?;
        let current_epoch = crate::agent_home::PolicyEpochStore::open(data_dir)
            .current(Utc::now())
            .map_err(|e| {
                PoidhError::TxRejected(format!(
                    "Could not verify current security policy epoch: {e}"
                ))
            })?
            .map(|s| s.policy_epoch)
            .filter(|&e| e > 0)
            .ok_or_else(|| {
                PoidhError::TxRejected(
                    "Current security policy epoch is unavailable. Dismiss this proposal and prepare a fresh one."
                        .into(),
                )
            })?;
        if current_epoch != recorded_epoch {
            return Err(PoidhError::TxRejected(format!(
                "Security posture changed since this proposal was prepared (epoch #{recorded_epoch} vs live epoch #{current_epoch}). Dismiss it and prepare a fresh proposal."
            )));
        }
    }
    Ok(())
}

/// Transfers Base ETH from the sealed POIDH Work Wallet (`WalletKind::Poidh`) to the user's
/// Private Funds staging 0x address strictly over Tor (Step 1 of 2-step shielding).
/// Private key material stays strictly inside Rust memory and never crosses FFI.
/// Serializes dispatch and persists a `Dispatching` + `tx_hash` journal entry (`0600`)
/// BEFORE `eth_sendRawTransaction` so crashes/timeouts can reconcile without double-spending.
pub async fn shield_step1_transfer_base_eth_tor(
    data_dir: &Path,
    to_address: &str,
    amount_wei: &str,
    policy: &PoidhRpcPolicy,
) -> Result<PoidhShieldTransferReceipt, PoidhError> {
    let clean_to = to_address.trim();
    if !is_valid_evm_address(clean_to) {
        return Err(PoidhError::InvalidAddress);
    }
    let wei = parse_decimal_u128(amount_wei, "Transfer amount")?;
    if wei == 0 {
        return Err(PoidhError::TxRejected(
            "Transfer amount must be positive.".into(),
        ));
    }
    let require_tor = !policy.allow_loopback_rpc_for_test;
    let decision = evaluate_poidh_egress(
        policy.profile,
        policy.offline,
        require_tor,
        policy.tor_socks_proxy.as_deref(),
    );
    if !decision.allowed || (require_tor && !decision.use_tor) {
        return Err(PoidhError::Blocked(
            "Deposits into Private Funds require Tor active with All modes enabled.".into(),
        ));
    }

    let async_lock = POIDH_SHIELD_TX_LOCKS.get_or_init(data_dir, || tokio::sync::Mutex::new(()));
    let _tx_guard = async_lock.lock().await;

    let signer = load_poidh_signer(data_dir)?
        .ok_or_else(|| PoidhError::Wallet("Create a POIDH Work Wallet first.".into()))?;
    let payer = signer.payer_address().to_string();
    let batch = vec![
        rpc_req(1, "eth_chainId", json!([])),
        rpc_req(2, "eth_getBalance", json!([&payer, "latest"])),
        rpc_req(3, "eth_getTransactionCount", json!([&payer, "pending"])),
        rpc_req(4, "eth_getBlockByNumber", json!(["latest", false])),
        rpc_req(5, "eth_maxPriorityFeePerGas", json!([])),
    ];
    let (rpc_endpoint, verified_via_tor, by_id) =
        send_rpc_batch(PoidhNetwork::Base, policy, batch).await?;
    verify_rpc_chain_id(&by_id, PoidhNetwork::Base.chain_id())?;
    if !verified_via_tor && !policy.allow_loopback_rpc_for_test {
        return Err(PoidhError::Blocked(
            "Private Funds transfer requires an active Tor route.".into(),
        ));
    }
    let balance_wei = parse_rpc_quantity_u128(
        &extract_result_hex(&by_id, 2, "eth_getBalance")?,
        "eth_getBalance",
    )?;
    let nonce = parse_rpc_quantity_u64(
        &extract_result_hex(&by_id, 3, "eth_getTransactionCount")?,
        "eth_getTransactionCount",
    )?;
    let base_fee = by_id
        .get(&4)
        .and_then(|v| v.pointer("/result/baseFeePerGas"))
        .and_then(Value::as_str)
        .and_then(|h| parse_rpc_quantity_u128(h, "baseFeePerGas").ok())
        .unwrap_or(1_000_000);
    let prio_fee = extract_result_hex(&by_id, 5, "eth_maxPriorityFeePerGas")
        .ok()
        .and_then(|h| parse_rpc_quantity_u128(&h, "eth_maxPriorityFeePerGas").ok())
        .unwrap_or(1_000_000)
        .max(MIN_PRIORITY_FEE_WEI);
    let max_fee = base_fee
        .checked_mul(2)
        .and_then(|d| d.checked_add(prio_fee))
        .ok_or_else(|| PoidhError::RpcDecode("RPC fee quote overflows u128.".into()))?
        .max(prio_fee);
    let gas_limit = MIN_GAS_LIMIT;
    let est_fee = u128::from(gas_limit)
        .checked_mul(max_fee)
        .ok_or_else(|| PoidhError::RpcDecode("Estimated gas fee overflows u128.".into()))?;
    let total = wei
        .checked_add(est_fee)
        .ok_or_else(|| PoidhError::RpcDecode("Total required ETH overflows u128.".into()))?;
    if balance_wei < total {
        return Err(PoidhError::TxRejected(format!(
            "Insufficient Base ETH ({} available; need {} including gas).",
            format_wei_exact(&balance_wei.to_string()),
            format_wei_exact(&total.to_string())
        )));
    }
    let signed_raw = encode_signed_eip1559_tx(
        &signer,
        PoidhNetwork::Base.chain_id(),
        nonce,
        prio_fee,
        max_fee,
        gas_limit,
        clean_to,
        wei,
        &[],
    )
    .map_err(|e| PoidhError::TxRejected(format!("Signing failed: {e}")))?;
    let expected_hash = format!("0x{}", hex::encode(keccak256(&signed_raw)));
    let signed_hex = format!("0x{}", hex::encode(&signed_raw));

    let now = Utc::now();
    let wei_str = wei.to_string();
    let fee_str = est_fee.to_string();
    let op_id = Uuid::new_v4().to_string();
    let mut record = PoidhOpRecord {
        op_id: op_id.clone(),
        status: PoidhOpStatus::Dispatching,
        action_kind: "shieldStep1TransferBaseEth".into(),
        action_label: "Deposit Base ETH to Private Funds".into(),
        network: PoidhNetwork::Base,
        chain_id: PoidhNetwork::Base.chain_id(),
        contract_address: clean_to.to_string(),
        payer_address: payer.clone(),
        canonical_bounty_url: None,
        selector: "0x".into(),
        calldata_hex: "0x".into(),
        value_eth: format_wei_exact(&wei_str),
        value_wei: wei_str.clone(),
        nonce,
        gas_limit,
        max_priority_fee_per_gas_wei: prio_fee.to_string(),
        max_fee_per_gas_wei: max_fee.to_string(),
        estimated_max_fee_eth: format_wei_exact(&fee_str),
        estimated_max_fee_wei: fee_str,
        summary_lines: vec![format!(
            "Transfer {} Base ETH from {} to Private Funds staging address {} over Tor",
            format_wei_exact(&wei_str),
            payer,
            clean_to
        )],
        reviewed_intent_hash: String::new(),
        rpc_endpoint,
        verified_via_tor,
        created_at_utc: now.to_rfc3339(),
        expires_at_utc: (now + Duration::minutes(PREPARED_TTL_MINUTES)).to_rfc3339(),
        updated_at_utc: now.to_rfc3339(),
        tx_hash: Some(expected_hash.clone()),
        block_number: None,
        last_error: None,
        proposed_by: None,
        proposal_rationale: None,
        policy_epoch: None,
    };
    record.reviewed_intent_hash = compute_reviewed_intent_hash(&record)?;

    // Persist Dispatching + expected tx_hash atomically under lock BEFORE eth_sendRawTransaction.
    with_poidh_lock(data_dir, || {
        let mut ops = load_ops_journal(data_dir)?;
        ops.push(record);
        save_ops_journal(data_dir, &ops)
    })?;

    match send_rpc_batch(
        PoidhNetwork::Base,
        policy,
        vec![rpc_req(1, "eth_sendRawTransaction", json!([signed_hex]))],
    )
    .await
    {
        Ok((_, _, send_by_id)) => {
            let entry = send_by_id.get(&1).ok_or_else(|| {
                PoidhError::RpcDecode("Missing eth_sendRawTransaction reply.".into())
            })?;
            if let Some(err_obj) = entry.get("error") {
                let msg = decode_poidh_revert_message(err_obj);
                let low = msg.to_ascii_lowercase();
                if low.contains("already known") || low.contains("already imported") {
                    let _ = try_mutate_and_persist(data_dir, &op_id, |r| {
                        if !matches!(
                            r.status,
                            PoidhOpStatus::Dispatching | PoidhOpStatus::Submitted
                        ) {
                            return Ok(false);
                        }
                        r.status = PoidhOpStatus::Submitted;
                        r.last_error = None;
                        Ok(true)
                    });
                    return Ok(PoidhShieldTransferReceipt {
                        tx_hash: expected_hash,
                        from_address: payer,
                        to_address: clean_to.to_string(),
                        amount_eth: format_wei_exact(&wei_str),
                        amount_wei: wei_str,
                        verified_via_tor,
                    });
                }
                let _ = try_mutate_and_persist(data_dir, &op_id, |r| {
                    if r.status != PoidhOpStatus::Dispatching {
                        return Ok(false);
                    }
                    r.status = PoidhOpStatus::FailedPreSend;
                    r.last_error = Some(msg.clone());
                    Ok(true)
                });
                return Err(PoidhError::TxRejected(format!(
                    "Base transfer rejected by RPC: {msg}"
                )));
            }
            let tx_hash = entry
                .get("result")
                .and_then(Value::as_str)
                .filter(|h| h.starts_with("0x") && h.len() == 66)
                .map(str::to_string)
                .unwrap_or(expected_hash);
            let _ = try_mutate_and_persist(data_dir, &op_id, |r| {
                if !matches!(
                    r.status,
                    PoidhOpStatus::Dispatching | PoidhOpStatus::Submitted
                ) {
                    return Ok(false);
                }
                r.status = PoidhOpStatus::Submitted;
                r.tx_hash = Some(tx_hash.clone());
                r.last_error = None;
                Ok(true)
            });
            Ok(PoidhShieldTransferReceipt {
                tx_hash,
                from_address: payer,
                to_address: clean_to.to_string(),
                amount_eth: format_wei_exact(&wei_str),
                amount_wei: wei_str,
                verified_via_tor,
            })
        }
        Err(err) => {
            let _ = try_mutate_and_persist(data_dir, &op_id, |r| {
                if !matches!(
                    r.status,
                    PoidhOpStatus::Dispatching | PoidhOpStatus::Submitted
                ) {
                    return Ok(false);
                }
                r.last_error = Some(err.to_string());
                Ok(true)
            });
            Err(err)
        }
    }
}

/// Signs and broadcasts a prepared POIDH v3 tx ONLY after human approval and exact JCS intent
/// hash verification. Persists `Dispatching` + `tx_hash` (`0600`) BEFORE `eth_sendRawTransaction`.
pub async fn execute_prepared_poidh_tx(
    req: &PoidhExecuteTxRequest<'_>,
) -> Result<PoidhOpRecord, PoidhError> {
    if !req.human_approved {
        return Err(PoidhError::Blocked(
            "Explicit human approval is required before signing.".into(),
        ));
    }
    let decision = evaluate_poidh_egress(
        req.policy.profile,
        req.policy.offline,
        req.policy.prefer_tor,
        req.policy.tor_socks_proxy.as_deref(),
    );
    if !decision.allowed {
        return Err(PoidhError::Blocked(decision.reason.unwrap_or_else(|| {
            "POIDH broadcast blocked by security policy.".into()
        })));
    }

    let op = with_poidh_lock(req.data_dir, || {
        load_ops_journal(req.data_dir)?
            .into_iter()
            .find(|o| o.op_id == req.op_id)
            .ok_or_else(|| PoidhError::Journal("Prepared transaction record not found.".into()))
    })?;
    if op.status != PoidhOpStatus::Prepared {
        return Err(PoidhError::TxRejected(format!(
            "Transaction '{}' is already in '{:?}' state and cannot be signed again.",
            op.op_id, op.status
        )));
    }
    let expires_at = DateTime::parse_from_rfc3339(&op.expires_at_utc)
        .map_err(|_| PoidhError::Journal("Prepared transaction has invalid expiry.".into()))?
        .with_timezone(&Utc);
    if Utc::now() > expires_at {
        return Err(PoidhError::TxRejected(
            "Prepared quote expired. Prepare a fresh quote.".into(),
        ));
    }
    verify_proposal_policy_epoch(req.data_dir, &op)?;
    let recomputed = compute_reviewed_intent_hash(&op)?;
    if !recomputed.eq_ignore_ascii_case(&op.reviewed_intent_hash)
        || !recomputed.eq_ignore_ascii_case(req.reviewed_intent_hash.trim())
    {
        return Err(PoidhError::IntentMismatch(
            "Reviewed intent hash mismatch.".into(),
        ));
    }
    if op.chain_id != op.network.chain_id()
        || !op
            .contract_address
            .eq_ignore_ascii_case(op.network.v3_core_contract())
    {
        return Err(PoidhError::IntentMismatch(
            "Unexpected chain or contract target.".into(),
        ));
    }
    let calldata = decode_hex_result(&op.calldata_hex)?;
    if calldata.len() < 4
        || !is_allowed_v3_selector([calldata[0], calldata[1], calldata[2], calldata[3]])
    {
        return Err(PoidhError::TxRejected(
            "Selector is not on the POIDH v3 allowlist.".into(),
        ));
    }
    let signer = load_poidh_signer(req.data_dir)?
        .ok_or_else(|| PoidhError::Wallet("POIDH Work Wallet is not available.".into()))?;
    if !signer
        .payer_address()
        .eq_ignore_ascii_case(&op.payer_address)
    {
        return Err(PoidhError::IntentMismatch(
            "POIDH wallet changed since preparation.".into(),
        ));
    }

    let (rpc_endpoint, verified_via_tor, chain_by_id) = send_rpc_batch(
        op.network,
        req.policy,
        vec![rpc_req(1, "eth_chainId", json!([]))],
    )
    .await?;
    verify_rpc_chain_id(&chain_by_id, op.chain_id)?;

    let signed_raw = encode_signed_eip1559_tx(
        &signer,
        op.chain_id,
        op.nonce,
        parse_decimal_u128(&op.max_priority_fee_per_gas_wei, "maxPriorityFeePerGas")?,
        parse_decimal_u128(&op.max_fee_per_gas_wei, "maxFeePerGas")?,
        op.gas_limit,
        &op.contract_address,
        parse_decimal_u128(&op.value_wei, "valueWei")?,
        &calldata,
    )
    .map_err(|e| PoidhError::TxRejected(format!("Signing failed: {e}")))?;
    let expected_tx_hash = format!("0x{}", hex::encode(keccak256(&signed_raw)));
    let signed_hex = format!("0x{}", hex::encode(&signed_raw));

    try_mutate_and_persist(req.data_dir, req.op_id, |r| {
        if r.status != PoidhOpStatus::Prepared {
            return Err(PoidhError::TxRejected(
                "Transaction already claimed for dispatch.".into(),
            ));
        }
        verify_proposal_policy_epoch(req.data_dir, r)?;
        r.status = PoidhOpStatus::Dispatching;
        r.tx_hash = Some(expected_tx_hash.clone());
        r.rpc_endpoint = rpc_endpoint;
        r.verified_via_tor = verified_via_tor;
        r.last_error = None;
        Ok(true)
    })?;

    let send_batch = vec![rpc_req(1, "eth_sendRawTransaction", json!([signed_hex]))];
    match send_rpc_batch(op.network, req.policy, send_batch).await {
        Ok((_, _, send_by_id)) => {
            let entry = send_by_id.get(&1).ok_or_else(|| {
                PoidhError::RpcDecode("Missing eth_sendRawTransaction reply.".into())
            })?;
            if let Some(err_obj) = entry.get("error") {
                let msg = decode_poidh_revert_message(err_obj);
                let low = msg.to_ascii_lowercase();
                if low.contains("already known") || low.contains("already imported") {
                    return try_mutate_and_persist(req.data_dir, req.op_id, |r| {
                        if !matches!(
                            r.status,
                            PoidhOpStatus::Dispatching | PoidhOpStatus::Submitted
                        ) {
                            return Ok(false);
                        }
                        r.status = PoidhOpStatus::Submitted;
                        r.last_error = None;
                        Ok(true)
                    });
                }
                let _ = try_mutate_and_persist(req.data_dir, req.op_id, |r| {
                    if r.status != PoidhOpStatus::Dispatching {
                        return Ok(false);
                    }
                    r.status = PoidhOpStatus::FailedPreSend;
                    r.last_error = Some(msg.clone());
                    Ok(true)
                });
                return Err(PoidhError::TxRejected(format!(
                    "Transaction rejected by RPC: {msg}"
                )));
            }
            let tx_hash = entry
                .get("result")
                .and_then(Value::as_str)
                .filter(|h| h.starts_with("0x") && h.len() == 66)
                .map(str::to_string)
                .unwrap_or(expected_tx_hash);
            try_mutate_and_persist(req.data_dir, req.op_id, |r| {
                if !matches!(
                    r.status,
                    PoidhOpStatus::Dispatching | PoidhOpStatus::Submitted
                ) {
                    return Ok(false);
                }
                r.status = PoidhOpStatus::Submitted;
                r.tx_hash = Some(tx_hash);
                r.last_error = None;
                Ok(true)
            })
        }
        Err(err) => {
            let _ = try_mutate_and_persist(req.data_dir, req.op_id, |r| {
                if !matches!(
                    r.status,
                    PoidhOpStatus::Dispatching | PoidhOpStatus::Submitted
                ) {
                    return Ok(false);
                }
                r.last_error = Some(err.to_string());
                Ok(true)
            });
            Err(err)
        }
    }
}

/// Strictly read-only receipt reconciliation for `Dispatching` or `Submitted` ops.
pub async fn reconcile_poidh_op(
    data_dir: &Path,
    op_id: &str,
    policy: &PoidhRpcPolicy,
) -> Result<PoidhOpRecord, PoidhError> {
    let op = with_poidh_lock(data_dir, || {
        load_ops_journal(data_dir)?
            .into_iter()
            .find(|o| o.op_id == op_id)
            .ok_or_else(|| PoidhError::Journal("POIDH transaction record not found.".into()))
    })?;
    if !matches!(
        op.status,
        PoidhOpStatus::Dispatching | PoidhOpStatus::Submitted
    ) {
        return Ok(op);
    }
    let Some(tx_hash) = op.tx_hash.clone() else {
        return Ok(op);
    };

    let batch = vec![
        rpc_req(1, "eth_chainId", json!([])),
        rpc_req(2, "eth_getTransactionReceipt", json!([&tx_hash])),
        rpc_req(3, "eth_getTransactionByHash", json!([&tx_hash])),
    ];
    let (rpc_endpoint, verified_via_tor, by_id) = send_rpc_batch(op.network, policy, batch).await?;
    verify_rpc_chain_id(&by_id, op.chain_id)?;

    try_mutate_and_persist(data_dir, op_id, |r| {
        if !matches!(
            r.status,
            PoidhOpStatus::Dispatching | PoidhOpStatus::Submitted
        ) {
            return Ok(false);
        }
        r.rpc_endpoint = rpc_endpoint;
        r.verified_via_tor = verified_via_tor;
        if let Some(rcpt) = by_id
            .get(&2)
            .and_then(|v| v.get("result"))
            .filter(|v| v.is_object())
        {
            let st = rcpt.get("status").and_then(Value::as_str).unwrap_or("");
            r.block_number = rcpt
                .get("blockNumber")
                .and_then(Value::as_str)
                .and_then(|h| parse_rpc_quantity_u64(h, "blockNumber").ok());
            if st.eq_ignore_ascii_case("0x1") {
                r.status = PoidhOpStatus::Confirmed;
                r.last_error = None;
            } else if st.eq_ignore_ascii_case("0x0") {
                r.status = PoidhOpStatus::Reverted;
                r.last_error = Some("Transaction reverted on chain.".into());
            }
        } else if by_id
            .get(&3)
            .and_then(|v| v.get("result"))
            .is_some_and(Value::is_object)
        {
            r.status = PoidhOpStatus::Submitted;
            r.last_error = None;
        } else {
            r.last_error = Some("Transaction not yet confirmed or indexed by RPC.".into());
        }
        Ok(true)
    })
}
