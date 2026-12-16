//! Verified custody sidecar supervisor (`cloak-wallet` + `cloak-zcash-wallet`),
//! Private Funds Tor-only SOCKS5 proxy enforcement, bounded deadlock-free stdio JSON-RPC
//! framing, hard lifecycle teardown, USB HID hardware scanning, Tor ENS resolution,
//! `.cloakvault`/seed recovery, and honest 11-rail runtime status probing.

use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
#[cfg(unix)]
use std::os::unix::fs::FileTypeExt as _;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering, compiler_fence};
use std::sync::{Arc, Mutex, OnceLock, Weak, mpsc};
use std::time::Duration;

use chrono::Utc;
#[cfg(unix)]
use cloak_core::TorSocksResolver;
use cloak_core::credentials::{EncryptedCredentialStore, keccak256};
use cloak_core::hardware_policy::{
    HardwareTransport, HardwareVendor, evaluate_hardware_policy, hardware_challenge_message,
    hardware_derivation_path,
};
use cloak_core::seal_exec::verify_backup_file;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::sidecar_integrity::{
    env_override_binary, locate_bundled_manifest, locate_installed_sidecar, resolve_sidecar_path,
    verify_sidecar_against_manifest, verify_sidecar_before_spawn,
};
use cloak_core::storage::{
    ProcessJobObject, SecretStore, make_owner_only_dir, reject_symlink_path, spawn_managed_child,
    write_owner_only_atomically,
};
#[cfg(unix)]
use cloak_core::tor::default_tor_unix_socket_path;
use cloak_core::vault::{WalletRecoveryVault, is_valid_evm_address};
use cloak_core::zama::{has_verified_valid_wrapper, load_zama_journal_read_only};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};
use thiserror::Error;
use uuid::Uuid;
use wallet_clear_sign_core::{
    AssetAmount, PrecisionProvenance, RailKind, ReviewPlanV1, ReviewSemantics, TxObservation,
    TxStatus, eip55_checksum, parse_eip55_or_hex_address, types::UNCERTAIN_DISPATCH_MESSAGE,
};

use crate::domains::types::{PresenceEvidence, ServiceError};
use crate::domains::wallet_review::private_funds_policy::{
    AllowanceBadgeState, PrivateClearSignPlan, PrivateFundsRailId,
};
use crate::ledger::{AttemptRecord, ProposalRecord};
use crate::service::{DesktopService, ServiceInner, wire_to_profile};

/// Maximum single stdio JSON response line accepted from a custody sidecar (4 MiB).
pub const MAX_SIDECAR_LINE_BYTES: usize = 4 * 1024 * 1024;
const MAX_STDERR_TAIL_BYTES: usize = 1024;
const DEFAULT_RPC_TIMEOUT: Duration = Duration::from_secs(30);
const BROADCAST_RPC_TIMEOUT: Duration = Duration::from_secs(60);
const TOR_PROBE_TIMEOUT: Duration = Duration::from_millis(250);
const BLACKHOLE_SOCKS5_PROXY: &str = "socks5h://127.0.0.1:9";
const ZCASH_DB_KEY_AAD: &[u8] = b"regents-cloak/zcash-db-key/v1";

pub(crate) fn wipe_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: `b` is a valid aligned mutable reference inside `buf`.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

pub(crate) fn wipe_string(s: &mut String) {
    // SAFETY: writing zeros preserves valid UTF-8 before clearing length to 0.
    unsafe { wipe_bytes(s.as_bytes_mut()) };
    s.clear();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CustodySidecarKind {
    CloakWallet,
    CloakZcashWallet,
}

impl CustodySidecarKind {
    pub const fn binary_stem(self) -> &'static str {
        match self {
            Self::CloakWallet => "cloak-wallet",
            Self::CloakZcashWallet => "cloak-zcash-wallet",
        }
    }

    pub const fn env_var(self) -> &'static str {
        match self {
            Self::CloakWallet => "CLOAK_WALLET_BIN",
            Self::CloakZcashWallet => "CLOAK_ZCASH_WALLET_BIN",
        }
    }

    pub const fn binary_names(self) -> &'static [&'static str] {
        match (self, cfg!(windows)) {
            (Self::CloakWallet, true) => &["cloak-wallet.exe"],
            (Self::CloakWallet, false) => &["cloak-wallet"],
            (Self::CloakZcashWallet, true) => &["cloak-zcash-wallet.exe"],
            (Self::CloakZcashWallet, false) => &["cloak-zcash-wallet"],
        }
    }

    pub const fn install_rel_dirs(self) -> &'static [&'static str] {
        match self {
            Self::CloakWallet => &[
                "",
                "binaries",
                "../Helpers",
                "../Resources/binaries",
                "wallet",
            ],
            Self::CloakZcashWallet => &[
                "",
                "binaries",
                "zcash",
                "packs/anon_funds_zcash",
                "../Helpers",
                "../Resources/anon_funds_zcash",
            ],
        }
    }

    pub const fn dev_cwd_rel_dirs(self) -> &'static [&'static str] {
        match self {
            Self::CloakWallet => &[
                "wallet/target/release",
                "wallet/target/debug",
                "app/build/Cloak.app/Contents/Helpers",
            ],
            Self::CloakZcashWallet => &[
                "zcash/target/release",
                "zcash/target/debug",
                "packs/anon_funds_zcash",
            ],
        }
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CustodyBridgeError {
    #[error("Custody sidecar not staged ({sidecar}): {detail}")]
    NotStaged { sidecar: String, detail: String },
    #[error("Custody sidecar verification blocked spawn: {0}")]
    IntegrityFailed(String),
    #[error("Private Funds Tor SOCKS5 required: {0}")]
    TorRequired(String),
    #[error("Private Funds posture blocked custody request: {0}")]
    PostureBlocked(String),
    #[error("Custody sidecar rejected request ({code}): {message}")]
    SidecarRejected { code: String, message: String },
    #[error("Custody sidecar I/O error: {0}")]
    Io(String),
    #[error("Custody sidecar protocol error: {0}")]
    Protocol(String),
    #[error("Custody sidecar request timed out: {0}")]
    Timeout(String),
    #[error("Custody sidecar torn down: {0}")]
    TornDown(String),
    #[error("Custody sidecar exited unexpectedly: {0}")]
    ExitedUnexpectedly(String),
}

impl CustodyBridgeError {
    pub fn into_service_error(self) -> ServiceError {
        match self {
            Self::NotStaged { .. } | Self::IntegrityFailed(_) | Self::PostureBlocked(_) => {
                ServiceError::ExecutionBlocked(self.to_string())
            }
            other => ServiceError::Worker(other.to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustodySidecarStatus {
    pub kind: CustodySidecarKind,
    pub staged: bool,
    pub verified: bool,
    pub running: bool,
    pub binary_path: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveHardwareDevice {
    pub device_id: String,
    pub vendor: String,
    pub model: String,
    pub transport: String,
    pub firmware_version: String,
    pub app_version: Option<String>,
    pub version_allowed: bool,
    pub block_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareScanReport {
    pub sidecar_staged: bool,
    pub usb_only: bool,
    pub bluetooth_blocked: bool,
    pub challenge_message: String,
    pub derivation_path: String,
    pub devices: Vec<LiveHardwareDevice>,
    pub status_message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveAllowanceEntry {
    pub id: String,
    pub chain_id: u64,
    pub token_symbol: String,
    pub token_decimals: u8,
    pub token_address: String,
    pub spender_label: String,
    pub spender_address: String,
    pub allowance_raw: String,
    pub amount_display: String,
    pub state: AllowanceBadgeState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnsResolutionResult {
    pub name: String,
    pub namehash: String,
    pub resolver: String,
    pub address: Option<String>,
    pub stealth_meta_address: Option<String>,
    pub routed_via_isolated_tor: bool,
    pub ccip_used: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeedCreateResult {
    pub phrase: String,
    pub word_count: usize,
    pub sidecar_kind: CustodySidecarKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeedImportResult {
    pub wallet_id: String,
    pub chain_id: u64,
    pub private_address: String,
    pub public_address: Option<String>,
    pub synced_block: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZcashCreateResult {
    pub wallet_id: String,
    pub mnemonic24: String,
    pub unified_address: String,
    pub birthday_height: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZcashRestoreResult {
    pub wallet_id: String,
    pub network: String,
    pub unified_address: String,
    pub birthday_height: u64,
    pub pending_txids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultBackupResult {
    pub path: String,
    pub entry_count: usize,
    pub sha256_prefix: String,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultRestoreResult {
    pub imported_count: usize,
    pub skipped_duplicates: usize,
    pub total_wallets: usize,
    pub addresses: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RailConnectionState {
    ConnectedSynced,
    StagedDisconnected,
    NotConnected,
}

impl RailConnectionState {
    pub const fn label(self) -> &'static str {
        match self {
            Self::ConnectedSynced => "Connected · Synced",
            Self::StagedDisconnected => "Sidecar staged · Standby",
            Self::NotConnected => "Sidecar / daemon not connected",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RailRuntimeStatus {
    pub rail: PrivateFundsRailId,
    pub connection: RailConnectionState,
    pub detail: String,
    pub balance_summary: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllRailsRuntimeStatus {
    pub wallet_sidecar: Option<CustodySidecarStatus>,
    pub zcash_sidecar: Option<CustodySidecarStatus>,
    pub tor_endpoint: Option<String>,
    pub wallet_opened_address: Option<String>,
    pub wallet_private_address: Option<String>,
    pub wallet_synced_block: u64,
    pub zcash_unified_address: Option<String>,
    pub zcash_spendable_zatoshis: u64,
    pub zcash_synced_height: u64,
    pub zcash_tip_height: u64,
    pub zcash_pending_txids: Vec<String>,
    pub zama_wrapper_valid: bool,
    pub zama_interrupted_count: usize,
    pub gnosis_binaries_verified: bool,
    pub gnosis_daemon_running: bool,
    pub rails: Vec<RailRuntimeStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveClearSignDispatchOutcome {
    pub proposal_id: String,
    pub attempt_id: String,
    pub stage: String,
    pub tx_hash: Option<String>,
    pub receipt_verified: bool,
    pub routed_via_tor: bool,
    pub hardware_packets_hex: Vec<String>,
    pub summary: String,
}

#[derive(Clone, Debug)]
struct OpenedWalletSession {
    private_address: String,
    public_address: Option<String>,
    synced_block: u64,
}

#[derive(Clone, Debug)]
struct OpenedZcashSession {
    wallet_id: String,
    unified_address: String,
    spendable_zatoshis: u64,
    synced_height: u64,
    tip_height: u64,
    pending_txids: Vec<String>,
}

pub(crate) struct LiveStatusPoll {
    pub observations: Vec<TxObservation>,
    pub chain_instance: Option<String>,
}

pub(crate) enum LiveAttemptDispatchResult {
    Observations {
        observations: Vec<TxObservation>,
        chain_instance: Option<String>,
    },
    FailedPreBroadcast(String),
    OutcomeUnknown(String),
    TorUnavailable(String),
}

// ============================================================================
// Private Funds Tor SOCKS5 Probing (Strictly Separate From AI-Token Tor)
// ============================================================================

fn probe_socks5_stream(stream: &mut (impl Read + Write)) -> bool {
    const GREETING: [u8; 4] = [0x05, 0x02, 0x00, 0x02];
    if stream.write_all(&GREETING).is_err() || stream.flush().is_err() {
        return false;
    }
    let mut resp = [0u8; 2];
    stream.read_exact(&mut resp).is_ok() && resp[0] == 0x05 && matches!(resp[1], 0x00 | 0x02)
}

/// Probes ONLY Private Funds' own Tor SOCKS5 endpoints (managed Unix socket or loopback TCP).
/// Never reads Cloud AI token Tor settings and never falls back to clearnet.
pub fn probe_private_funds_tor_socks(data_dir: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        let mut unix_cands = Vec::new();
        if let Ok(env_sock) = std::env::var("CLOAK_TOR_SOCKS_UNIX") {
            let trimmed = env_sock.trim();
            if !trimmed.is_empty() {
                unix_cands.push(PathBuf::from(trimmed));
            }
        }
        unix_cands.push(default_tor_unix_socket_path(data_dir));
        unix_cands.push(default_tor_unix_socket_path(&data_dir.join("tor")));
        for path in unix_cands {
            let is_sock = fs::symlink_metadata(&path)
                .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_socket());
            if !is_sock {
                continue;
            }
            if let Ok(mut stream) = UnixStream::connect(&path) {
                let _ = stream.set_read_timeout(Some(TOR_PROBE_TIMEOUT));
                let _ = stream.set_write_timeout(Some(TOR_PROBE_TIMEOUT));
                if probe_socks5_stream(&mut stream) {
                    return Some(format!("unix:{}", path.display()));
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = data_dir;

    let mut ports = Vec::new();
    if let Some(env_port) = std::env::var("CLOAK_TOR_SOCKS_PORT")
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|&p| p > 0)
    {
        ports.push(env_port);
    }
    for p in [9050u16, 9150u16] {
        if !ports.contains(&p) {
            ports.push(p);
        }
    }
    for port in ports {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        if let Ok(mut stream) = TcpStream::connect_timeout(&addr, TOR_PROBE_TIMEOUT) {
            let _ = stream.set_read_timeout(Some(TOR_PROBE_TIMEOUT));
            let _ = stream.set_write_timeout(Some(TOR_PROBE_TIMEOUT));
            if probe_socks5_stream(&mut stream) {
                return Some(format!("socks5h://127.0.0.1:{port}"));
            }
        }
    }
    None
}

fn validate_loopback_socks5h(raw: &str) -> Result<String, CustodyBridgeError> {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix("socks5h://")
        .ok_or_else(|| CustodyBridgeError::TorRequired("Tor proxy must use socks5h://".into()))?;
    let host_port = rest.rsplit('@').next().unwrap_or(rest);
    let (host, port_str) = if let Some(bracket) = host_port.strip_prefix('[') {
        let (h, tail) = bracket
            .split_once("]:")
            .ok_or_else(|| CustodyBridgeError::TorRequired("Malformed IPv6 Tor proxy.".into()))?;
        (h, tail)
    } else {
        host_port
            .rsplit_once(':')
            .ok_or_else(|| CustodyBridgeError::TorRequired("Tor proxy missing port.".into()))?
    };
    let port: u16 = port_str
        .parse()
        .ok()
        .filter(|&p| p > 0)
        .ok_or_else(|| CustodyBridgeError::TorRequired("Invalid Tor proxy port.".into()))?;
    let loopback = matches!(host, "127.0.0.1" | "::1") || host.eq_ignore_ascii_case("localhost");
    if !loopback {
        return Err(CustodyBridgeError::TorRequired(
            "Tor SOCKS5 proxy must be loopback-only.".into(),
        ));
    }
    Ok(format!("socks5h://{host}:{port}"))
}

// ============================================================================
// Sidecar Resolution & Integrity Verification
// ============================================================================

fn is_safe_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    let is_regular = !meta.file_type().is_symlink() && meta.file_type().is_file() && meta.len() > 0;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode();
        is_regular && (mode & 0o002) == 0 && (mode & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        is_regular
    }
}

fn find_verified_pack_binary(
    data_dir: &Path,
    kind: CustodySidecarKind,
    manifest: &Path,
) -> Option<PathBuf> {
    if kind != CustodySidecarKind::CloakZcashWallet {
        return None;
    }
    let bases = [
        data_dir.join("runtime-packs/anon_funds_zcash"),
        data_dir.join("packs/anon_funds_zcash"),
        data_dir.join("zcash"),
    ];
    for base in bases {
        for name in kind.binary_names() {
            let cand = base.join(name);
            if is_safe_executable_file(&cand)
                && verify_sidecar_against_manifest(&cand, manifest).is_ok()
            {
                return Some(cand);
            }
        }
    }
    None
}

/// Resolves and verifies a custody sidecar binary before spawn.
/// Release builds resolve ONLY from signed install directories adjacent to `current_exe()`.
pub fn resolve_verified_sidecar(
    kind: CustodySidecarKind,
    data_dir: &Path,
) -> Result<PathBuf, CustodyBridgeError> {
    let exe = std::env::current_exe().ok();
    let manifest = locate_bundled_manifest(exe.as_deref());
    let env_override = env_override_binary(kind.env_var());
    #[cfg(debug_assertions)]
    let cwd = std::env::current_dir().ok();
    #[cfg(not(debug_assertions))]
    let cwd: Option<PathBuf> = None;

    let release_mode = !cfg!(debug_assertions);
    let resolved = resolve_sidecar_path(
        exe.as_deref(),
        env_override.as_deref(),
        cwd.as_deref(),
        None,
        kind.binary_names(),
        kind.install_rel_dirs(),
        kind.dev_cwd_rel_dirs(),
        false,
        release_mode,
    )
    .or_else(|| {
        manifest
            .as_deref()
            .and_then(|m| find_verified_pack_binary(data_dir, kind, m))
    });

    let Some(path) = resolved else {
        return Err(CustodyBridgeError::NotStaged {
            sidecar: kind.binary_stem().to_owned(),
            detail: format!(
                "{} binary not found in staged install directories.",
                kind.binary_stem()
            ),
        });
    };

    if reject_symlink_path(&path).is_err() || !is_safe_executable_file(&path) {
        return Err(CustodyBridgeError::IntegrityFailed(format!(
            "{} is not an owner-safe regular executable file.",
            path.display()
        )));
    }
    if let Some(ref manifest_path) = manifest {
        verify_sidecar_against_manifest(&path, manifest_path).map_err(|e| {
            CustodyBridgeError::IntegrityFailed(format!(
                "SHA-256 manifest pin rejected {}: {e}",
                path.display()
            ))
        })?;
    }
    verify_sidecar_before_spawn(&path).map_err(|e| {
        CustodyBridgeError::IntegrityFailed(format!(
            "Pre-spawn verification rejected {}: {e}",
            path.display()
        ))
    })?;
    Ok(path)
}

// ============================================================================
// Bounded, Deadlock-Free Stdio JSON-RPC Sidecar Process Supervisor
// ============================================================================

struct InFlightWaiter {
    expected_op_id: Option<String>,
    tx: mpsc::SyncSender<Result<Value, CustodyBridgeError>>,
}

struct SupervisedSidecar {
    kind: CustodySidecarKind,
    binary_path: PathBuf,
    tor_proxy_url: String,
    tor_online: bool,
    alive: Arc<AtomicBool>,
    call_lock: Mutex<()>,
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
    job: Mutex<Option<ProcessJobObject>>,
    in_flight: Arc<Mutex<Option<InFlightWaiter>>>,
}

fn read_bounded_line(
    reader: &mut BufReader<impl Read>,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> Result<usize, CustodyBridgeError> {
    out.clear();
    let mut total = 0usize;
    loop {
        let buf = reader
            .fill_buf()
            .map_err(|e| CustodyBridgeError::Io(format!("sidecar stdout read: {e}")))?;
        if buf.is_empty() {
            return Ok(total);
        }
        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if total.saturating_add(take) > max_bytes {
                reader.consume(take);
                return Err(CustodyBridgeError::Protocol(format!(
                    "sidecar line exceeded {max_bytes}-byte safety cap"
                )));
            }
            out.extend_from_slice(&buf[..take]);
            reader.consume(take);
            total = total.saturating_add(take);
            return Ok(total);
        }
        let len = buf.len();
        if total.saturating_add(len) > max_bytes {
            return Err(CustodyBridgeError::Protocol(format!(
                "sidecar line exceeded {max_bytes}-byte safety cap"
            )));
        }
        out.extend_from_slice(buf);
        reader.consume(len);
        total = total.saturating_add(len);
    }
}

enum ParsedFrame {
    Progress,
    Response(Result<Value, CustodyBridgeError>),
}

fn parse_sidecar_frame(
    kind: CustodySidecarKind,
    raw: &[u8],
    expected_op_id: Option<&str>,
) -> ParsedFrame {
    let trimmed = std::str::from_utf8(raw).map(str::trim);
    let Ok(text) = trimmed else {
        return ParsedFrame::Response(Err(CustodyBridgeError::Protocol(
            "sidecar emitted non-UTF-8 stdout frame".into(),
        )));
    };
    if text.is_empty() {
        return ParsedFrame::Progress;
    }
    let parsed: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            return ParsedFrame::Response(Err(CustodyBridgeError::Protocol(format!(
                "malformed sidecar JSON frame: {e}"
            ))));
        }
    };
    let Some(obj) = parsed.as_object() else {
        return ParsedFrame::Response(Err(CustodyBridgeError::Protocol(
            "sidecar JSON frame must be an object".into(),
        )));
    };

    // Intermediate progress frame (`cloak-wallet` emits `{"progress": ...}`).
    if obj.contains_key("progress") && obj.len() == 1 {
        return ParsedFrame::Progress;
    }

    // Standard JSON-RPC 2.0 response envelope (`{"jsonrpc":"2.0","id":...,"result"| "error":...}`).
    if obj.get("jsonrpc").and_then(Value::as_str) == Some("2.0") {
        if let Some(err) = obj.get("error") {
            let code = err
                .get("code")
                .map(|c| c.to_string())
                .unwrap_or_else(|| "rpc-error".into());
            let message = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("sidecar RPC error")
                .to_owned();
            return ParsedFrame::Response(Err(CustodyBridgeError::SidecarRejected {
                code,
                message,
            }));
        }
        if let Some(res) = obj.get("result") {
            return ParsedFrame::Response(Ok(res.clone()));
        }
    }

    // `cloak-zcash-wallet` response envelope (`schemaVersion`, `opId`, `ok`, `result` | `error`).
    if kind == CustodySidecarKind::CloakZcashWallet
        || (obj.contains_key("schemaVersion") && obj.contains_key("opId"))
    {
        if let Some(exp) = expected_op_id
            && obj.get("opId").and_then(Value::as_str) != Some(exp)
        {
            return ParsedFrame::Response(Err(CustodyBridgeError::Protocol(
                "Zcash sidecar opId mismatch".into(),
            )));
        }
        if obj.get("ok").and_then(Value::as_bool) == Some(true) {
            let res = obj.get("result").cloned().unwrap_or(Value::Null);
            return ParsedFrame::Response(Ok(res));
        }
        if let Some(err) = obj.get("error") {
            let code = err
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("zcash-error")
                .to_owned();
            let message = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Zcash sidecar rejected request")
                .to_owned();
            return ParsedFrame::Response(Err(CustodyBridgeError::SidecarRejected {
                code,
                message,
            }));
        }
        return ParsedFrame::Response(Err(CustodyBridgeError::Protocol(
            "Zcash sidecar response missing result/error".into(),
        )));
    }

    // `cloak-wallet` native wire format (`{"ok": ...}` or `{"error": {"code":..., "message":...}}`).
    if let Some(ok_val) = obj.get("ok") {
        return ParsedFrame::Response(Ok(ok_val.clone()));
    }
    if let Some(err_val) = obj.get("error") {
        let code = err_val
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("wallet-error")
            .to_owned();
        let message = err_val
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Wallet sidecar rejected request")
            .to_owned();
        return ParsedFrame::Response(Err(CustodyBridgeError::SidecarRejected { code, message }));
    }

    ParsedFrame::Response(Err(CustodyBridgeError::Protocol(
        "Unrecognized custody sidecar response envelope".into(),
    )))
}

impl SupervisedSidecar {
    fn spawn(
        kind: CustodySidecarKind,
        binary_path: PathBuf,
        data_dir: &Path,
        tor_proxy_url: String,
        tor_online: bool,
    ) -> Result<Arc<Self>, CustodyBridgeError> {
        let verified_proxy = validate_loopback_socks5h(&tor_proxy_url)?;
        let zcash_dir = data_dir.join("zcash");
        let _ = make_owner_only_dir(data_dir);
        let _ = make_owner_only_dir(&zcash_dir);

        let mut cmd = Command::new(&binary_path);
        cmd.env_clear();
        // Minimal safe OS environment + strict Private Funds Tor SOCKS5 proxy (zero clearnet!).
        cmd.env("ALL_PROXY", &verified_proxy);
        cmd.env("HTTPS_PROXY", &verified_proxy);
        cmd.env("HTTP_PROXY", &verified_proxy);
        cmd.env(
            "CLOAK_WALLET_TOR_ACTIVE",
            if tor_online { "1" } else { "0" },
        );
        cmd.env("CLOAK_PRIVATE_FUNDS_TOR_ONLY", "1");
        cmd.env("CLOAK_APP_SUPPORT_DIR", data_dir);
        cmd.env("CLOAK_ZCASH_DATA_DIR", &zcash_dir);

        #[cfg(unix)]
        for key in ["HOME", "TMPDIR", "LANG", "LC_ALL", "PATH"] {
            if let Ok(val) = std::env::var(key)
                && !val.is_empty()
            {
                cmd.env(key, val);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
            for key in ["USERPROFILE", "SystemRoot", "TEMP", "TMP", "PATH"] {
                if let Ok(val) = std::env::var(key)
                    && !val.is_empty()
                {
                    cmd.env(key, val);
                }
            }
        }
        #[cfg(debug_assertions)]
        for key in [
            "CLOAK_WALLET_MOCK_HID_DEVICES",
            "CLOAK_NODE_BIN",
            "CLOAK_PRIVACY_POOLS_WORKER_DIR",
            "CLOAK_MOCK_SIDECAR_LOG",
        ] {
            if let Ok(val) = std::env::var(key)
                && !val.is_empty()
            {
                cmd.env(key, val);
            }
        }

        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = spawn_managed_child(cmd)
            .map_err(|e| CustodyBridgeError::Io(format!("spawn {}: {e}", kind.binary_stem())))?;
        let job = ProcessJobObject::attach_pid(child.id()).ok();
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| CustodyBridgeError::Io("sidecar stdin unavailable".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| CustodyBridgeError::Io("sidecar stdout unavailable".into()))?;
        let stderr = child.stderr.take();

        let alive = Arc::new(AtomicBool::new(true));
        let in_flight: Arc<Mutex<Option<InFlightWaiter>>> = Arc::new(Mutex::new(None));
        let stderr_tail = Arc::new(Mutex::new(String::new()));

        if let Some(err_pipe) = stderr {
            let tail_ref = Arc::clone(&stderr_tail);
            let _ = std::thread::Builder::new()
                .name(format!("cloak-{}-stderr", kind.binary_stem()))
                .spawn(move || {
                    let mut reader = BufReader::new(err_pipe);
                    let mut buf = [0u8; 512];
                    while let Ok(n) = reader.read(&mut buf) {
                        if n == 0 {
                            break;
                        }
                        let chunk = String::from_utf8_lossy(&buf[..n]);
                        if let Ok(mut guard) = tail_ref.lock() {
                            guard.push_str(&chunk);
                            if guard.len() > MAX_STDERR_TAIL_BYTES {
                                let drop_len = guard.len() - MAX_STDERR_TAIL_BYTES;
                                let cut = guard.ceil_char_boundary(drop_len);
                                guard.drain(..cut);
                            }
                        }
                    }
                });
        }

        let sup = Arc::new(Self {
            kind,
            binary_path,
            tor_proxy_url: verified_proxy,
            tor_online,
            alive: Arc::clone(&alive),
            call_lock: Mutex::new(()),
            stdin: Mutex::new(Some(stdin)),
            child: Mutex::new(Some(child)),
            job: Mutex::new(job),
            in_flight: Arc::clone(&in_flight),
        });

        let weak_sup = Arc::downgrade(&sup);
        let _ = std::thread::Builder::new()
            .name(format!("cloak-{}-stdout", kind.binary_stem()))
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut line_buf = Vec::with_capacity(4096);
                loop {
                    let read_res =
                        read_bounded_line(&mut reader, &mut line_buf, MAX_SIDECAR_LINE_BYTES);
                    match read_res {
                        Ok(0) => {
                            alive.store(false, Ordering::Release);
                            let diag = stderr_tail
                                .lock()
                                .ok()
                                .map(|s| s.trim().to_owned())
                                .filter(|s| !s.is_empty());
                            let msg = match diag {
                                Some(d) => format!("{} exited ({d})", kind.binary_stem()),
                                None => {
                                    format!("{} closed stdout unexpectedly", kind.binary_stem())
                                }
                            };
                            if let Ok(mut g) = in_flight.lock()
                                && let Some(waiter) = g.take()
                            {
                                let _ = waiter
                                    .tx
                                    .try_send(Err(CustodyBridgeError::ExitedUnexpectedly(msg)));
                            }
                            break;
                        }
                        Ok(_) => {
                            let expected = in_flight
                                .lock()
                                .ok()
                                .and_then(|g| g.as_ref().and_then(|w| w.expected_op_id.clone()));
                            let parsed = parse_sidecar_frame(kind, &line_buf, expected.as_deref());
                            wipe_bytes(&mut line_buf);
                            match parsed {
                                ParsedFrame::Progress => continue,
                                ParsedFrame::Response(res) => {
                                    if let Ok(mut g) = in_flight.lock()
                                        && let Some(waiter) = g.take()
                                    {
                                        let _ = waiter.tx.try_send(res);
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            wipe_bytes(&mut line_buf);
                            alive.store(false, Ordering::Release);
                            if let Ok(mut g) = in_flight.lock()
                                && let Some(waiter) = g.take()
                            {
                                let _ = waiter.tx.try_send(Err(err));
                            }
                            if let Some(strong) = weak_sup.upgrade() {
                                strong.teardown_hard("stdout framing violation");
                            }
                            break;
                        }
                    }
                }
            });

        Ok(sup)
    }

    fn is_running(&self) -> bool {
        if !self.alive.load(Ordering::Acquire) {
            return false;
        }
        let mut g = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let Some(child) = g.as_mut() else {
            self.alive.store(false, Ordering::Release);
            return false;
        };
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => {
                *g = None;
                self.alive.store(false, Ordering::Release);
                false
            }
            Ok(None) => true,
        }
    }

    fn call_line(
        &self,
        mut payload_bytes: Vec<u8>,
        expected_op_id: Option<String>,
        timeout: Duration,
    ) -> Result<Value, CustodyBridgeError> {
        if !payload_bytes.ends_with(b"\n") {
            payload_bytes.push(b'\n');
        }
        let _serial = self.call_lock.lock().unwrap_or_else(|e| e.into_inner());
        if !self.is_running() {
            wipe_bytes(&mut payload_bytes);
            return Err(CustodyBridgeError::ExitedUnexpectedly(format!(
                "{} is not running",
                self.kind.binary_stem()
            )));
        }
        let (tx, rx) = mpsc::sync_channel(1);
        {
            let mut slot = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            *slot = Some(InFlightWaiter { expected_op_id, tx });
        }

        let write_res = {
            let mut stdin_guard = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
            match stdin_guard.as_mut() {
                Some(pipe) => pipe
                    .write_all(&payload_bytes)
                    .and_then(|()| pipe.flush())
                    .map_err(|e| CustodyBridgeError::Io(format!("sidecar stdin write: {e}"))),
                None => Err(CustodyBridgeError::TornDown(
                    "sidecar stdin closed by teardown".into(),
                )),
            }
        };
        wipe_bytes(&mut payload_bytes);
        if let Err(err) = write_res {
            let mut slot = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            *slot = None;
            return Err(err);
        }

        match rx.recv_timeout(timeout) {
            Ok(res) => res,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let mut slot = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
                *slot = None;
                drop(slot);
                self.teardown_hard("request timeout");
                Err(CustodyBridgeError::Timeout(format!(
                    "{} did not reply within {}s",
                    self.kind.binary_stem(),
                    timeout.as_secs()
                )))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(CustodyBridgeError::TornDown(
                "custody sidecar reader channel closed".into(),
            )),
        }
    }

    /// Hard teardown: fails any in-flight waiter immediately (zero deadlock!), sends SIGKILL /
    /// TerminateProcess and `wait()`s the child BEFORE locking `stdin` (so a hung child with a
    /// full pipe buffer can never deadlock `teardown_hard`), then drops job object and closes stdin.
    fn teardown_hard(&self, reason: &str) {
        self.alive.store(false, Ordering::Release);
        if let Ok(mut g) = self.in_flight.lock()
            && let Some(waiter) = g.take()
        {
            let _ = waiter
                .tx
                .try_send(Err(CustodyBridgeError::TornDown(reason.to_owned())));
        }
        if let Ok(mut child_g) = self.child.lock()
            && let Some(mut c) = child_g.take()
        {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Ok(mut job_g) = self.job.lock() {
            *job_g = None;
        }
        if let Ok(mut stdin_g) = self.stdin.lock() {
            *stdin_g = None;
        }
    }
}

impl Drop for SupervisedSidecar {
    fn drop(&mut self) {
        self.teardown_hard("custody sidecar dropped");
    }
}

// ============================================================================
// Per-DesktopService Custody Registry & Lifecycle Teardown Watchdog
// ============================================================================

struct ServiceCustodySlot {
    data_dir: PathBuf,
    wallet: Mutex<Option<Arc<SupervisedSidecar>>>,
    zcash: Mutex<Option<Arc<SupervisedSidecar>>>,
    #[cfg(unix)]
    tor_resolver: Mutex<Option<TorSocksResolver>>,
    cached_tor_endpoint: Mutex<Option<String>>,
    wallet_opened: Mutex<Option<OpenedWalletSession>>,
    zcash_opened: Mutex<Option<OpenedZcashSession>>,
    attached_session_gen: AtomicU64,
    attached_policy_epoch: AtomicU64,
    watchdog_running: AtomicBool,
}

impl ServiceCustodySlot {
    fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            wallet: Mutex::new(None),
            zcash: Mutex::new(None),
            #[cfg(unix)]
            tor_resolver: Mutex::new(None),
            cached_tor_endpoint: Mutex::new(None),
            wallet_opened: Mutex::new(None),
            zcash_opened: Mutex::new(None),
            attached_session_gen: AtomicU64::new(0),
            attached_policy_epoch: AtomicU64::new(0),
            watchdog_running: AtomicBool::new(false),
        }
    }

    fn has_running_sidecars(&self) -> bool {
        let w = self
            .wallet
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.is_running()))
            .unwrap_or(false);
        let z = self
            .zcash
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.is_running()))
            .unwrap_or(false);
        w || z
    }

    fn any_online_sidecar(&self) -> bool {
        let w = self
            .wallet
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.is_running() && s.tor_online))
            .unwrap_or(false);
        let z = self
            .zcash
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.is_running() && s.tor_online))
            .unwrap_or(false);
        w || z
    }

    fn teardown_hard(&self, reason: &str) {
        if let Ok(mut g) = self.wallet.lock()
            && let Some(sup) = g.take()
        {
            sup.teardown_hard(reason);
        }
        if let Ok(mut g) = self.zcash.lock()
            && let Some(sup) = g.take()
        {
            sup.teardown_hard(reason);
        }
        #[cfg(unix)]
        if let Ok(mut g) = self.tor_resolver.lock() {
            *g = None;
        }
        if let Ok(mut g) = self.wallet_opened.lock() {
            *g = None;
        }
        if let Ok(mut g) = self.zcash_opened.lock() {
            *g = None;
        }
    }

    fn resolve_tor_proxy_url(
        &self,
        require_live_tor: bool,
    ) -> Result<(String, bool), CustodyBridgeError> {
        let raw_endpoint = {
            let cached = self.cached_tor_endpoint.lock().ok().and_then(|g| g.clone());
            match cached {
                Some(ep) => Some(ep),
                None => {
                    let probed = probe_private_funds_tor_socks(&self.data_dir);
                    if let Some(ref ep) = probed
                        && let Ok(mut g) = self.cached_tor_endpoint.lock()
                    {
                        *g = Some(ep.clone());
                    }
                    probed
                }
            }
        };

        let Some(raw) = raw_endpoint else {
            if require_live_tor {
                return Err(CustodyBridgeError::TorRequired(
                    "No live Private Funds Tor SOCKS5 circuit available; clearnet fallback blocked."
                        .into(),
                ));
            }
            return Ok((BLACKHOLE_SOCKS5_PROXY.to_owned(), false));
        };

        #[cfg(unix)]
        if let Some(sock_path) = raw.strip_prefix("unix:") {
            let mut g = self.tor_resolver.lock().unwrap_or_else(|e| e.into_inner());
            let resolver = g.get_or_insert_with(|| TorSocksResolver::new(None));
            resolver.set(Some(format!("unix://{sock_path}")));
            let proxy = resolver
                .resolve_proxy_url("Private Funds Tor Unix socket unavailable")
                .map_err(CustodyBridgeError::TorRequired)?;
            return Ok((validate_loopback_socks5h(&proxy)?, true));
        }

        let validated = validate_loopback_socks5h(&raw)?;
        Ok((validated, true))
    }
}

impl Drop for ServiceCustodySlot {
    fn drop(&mut self) {
        self.teardown_hard("service custody slot dropped");
    }
}

type CustodySlotRegistry = Vec<(Weak<Mutex<ServiceInner>>, Arc<ServiceCustodySlot>)>;
static SERVICE_CUSTODY_SLOTS: OnceLock<Mutex<CustodySlotRegistry>> = OnceLock::new();

fn prune_dead_custody_slots() {
    if let Some(reg) = SERVICE_CUSTODY_SLOTS.get() {
        let mut g = reg.lock().unwrap_or_else(|e| e.into_inner());
        g.retain(|(weak, _)| weak.strong_count() > 0);
    }
}

fn custody_slot_for_service(svc: &DesktopService) -> Arc<ServiceCustodySlot> {
    let target = Arc::downgrade(&svc.inner);
    let data_dir = svc.data_dir();
    let reg = SERVICE_CUSTODY_SLOTS.get_or_init(|| Mutex::new(Vec::new()));
    let mut g = reg.lock().unwrap_or_else(|e| e.into_inner());
    g.retain(|(weak, _)| weak.strong_count() > 0);
    if let Some((_, slot)) = g.iter().find(|(weak, _)| Weak::ptr_eq(weak, &target)) {
        return Arc::clone(slot);
    }
    let slot = Arc::new(ServiceCustodySlot::new(data_dir));
    g.push((target, Arc::clone(&slot)));
    slot
}

fn ensure_custody_watchdog(svc: &DesktopService, slot: &Arc<ServiceCustodySlot>) {
    if slot
        .watchdog_running
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let svc_weak = Arc::downgrade(&svc.inner);
    let slot_weak = Arc::downgrade(slot);
    let sub = svc.subscribe(8);
    let wakeup_rx = sub.lock().map(|s| s.wakeup_receiver()).ok();
    let spawn_res = std::thread::Builder::new()
        .name("cloak-custody-watchdog".into())
        .spawn(move || {
            let _keep_sub = sub;
            loop {
                std::thread::sleep(Duration::from_millis(25));
                if let Some(ref rx) = wakeup_rx {
                    while rx.try_recv().is_ok() {}
                }
                let Some(slot_strong) = slot_weak.upgrade() else {
                    break;
                };
                if !slot_strong.has_running_sidecars() {
                    slot_strong.watchdog_running.store(false, Ordering::Release);
                    if slot_strong.has_running_sidecars()
                        && slot_strong
                            .watchdog_running
                            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok()
                    {
                        continue;
                    }
                    break;
                }
                let teardown_reason = match svc_weak.upgrade() {
                    None => Some("DesktopService dropped"),
                    Some(inner_arc) => {
                        let g = inner_arc.lock().unwrap_or_else(|e| e.into_inner());
                        let prof = wire_to_profile(&g.meta.security_profile);
                        let attached_gen = slot_strong.attached_session_gen.load(Ordering::Acquire);
                        let attached_ep = slot_strong.attached_policy_epoch.load(Ordering::Acquire);
                        if g.meta.offline_session_enforced {
                            Some("Offline Session enforced")
                        } else if prof == SecurityProfile::LocalOnly {
                            Some("Local only security profile active")
                        } else if g.meta.locked {
                            Some("Private Funds session locked")
                        } else if attached_gen != 0 && g.meta.service_generation != attached_gen {
                            Some("Service generation changed")
                        } else if attached_ep != 0 && g.meta.policy_epoch != attached_ep {
                            Some("Security policy epoch changed")
                        } else if !g.meta.tor_available && slot_strong.any_online_sidecar() {
                            Some("Private Funds Tor circuit dropped")
                        } else {
                            None
                        }
                    }
                };
                if let Some(reason) = teardown_reason {
                    slot_strong.teardown_hard(reason);
                    slot_strong.watchdog_running.store(false, Ordering::Release);
                    if svc_weak.strong_count() == 0 {
                        prune_dead_custody_slots();
                    }
                    break;
                }
            }
        });
    if spawn_res.is_err() {
        slot.watchdog_running.store(false, Ordering::Release);
    }
}

// ============================================================================
// Pure Local ENS & BIP-39 / Network Helpers
// ============================================================================

/// Validates an ENS name locally and computes canonical EIP-137 `namehash` without network I/O.
pub fn validate_ens_name_and_hash(name: &str) -> Result<(String, String), String> {
    let normalized = name.trim().trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty() || normalized.len() > 253 {
        return Err("ENS name is empty or exceeds 253 characters.".into());
    }
    let labels: Vec<&str> = normalized.split('.').collect();
    if labels.len() < 2 {
        return Err("Enter a full ENS name (for example, vitalik.eth).".into());
    }
    let mut node = [0u8; 32];
    for label in labels.iter().rev() {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("ENS label contains invalid characters or hyphen placement.".into());
        }
        let mut combined = [0u8; 64];
        combined[..32].copy_from_slice(&node);
        combined[32..].copy_from_slice(&keccak256(label.as_bytes()));
        node = keccak256(&combined);
    }
    Ok((normalized, format!("0x{}", hex::encode(node))))
}

fn default_https_rpc_for_chain(chain_id: u64) -> Result<&'static str, ServiceError> {
    match chain_id {
        1 => Ok("https://ethereum-rpc.publicnode.com"),
        8_453 => Ok("https://base-rpc.publicnode.com"),
        42_161 => Ok("https://arbitrum-one-rpc.publicnode.com"),
        137 => Ok("https://polygon-bor-rpc.publicnode.com"),
        11_155_111 => Ok("https://ethereum-sepolia-rpc.publicnode.com"),
        _ => Err(ServiceError::ExecutionBlocked(format!(
            "Unsupported EVM chain ID {chain_id} for custody sidecar RPC."
        ))),
    }
}

fn validate_seed_words(raw: &str, expected_words: usize) -> Result<String, ServiceError> {
    let words: Vec<&str> = raw.split_whitespace().collect();
    if words.len() != expected_words {
        return Err(ServiceError::ExecutionBlocked(format!(
            "Expected exactly {expected_words} lowercase recovery words (got {}).",
            words.len()
        )));
    }
    let mut normalized = String::with_capacity(words.len() * 7);
    for (idx, w) in words.iter().enumerate() {
        let lower = w.to_ascii_lowercase();
        if lower.len() < 3 || !lower.bytes().all(|b| b.is_ascii_lowercase()) {
            wipe_string(&mut normalized);
            return Err(ServiceError::ExecutionBlocked(
                "Recovery phrase must contain valid ASCII BIP-39 words.".into(),
            ));
        }
        if idx > 0 {
            normalized.push(' ');
        }
        normalized.push_str(&lower);
    }
    Ok(normalized)
}

fn load_or_create_zcash_db_key_hex(data_dir: &Path) -> Result<String, ServiceError> {
    let key_path = data_dir.join("zcash/db.key.sealed");
    reject_symlink_path(&key_path)
        .map_err(|e| ServiceError::ExecutionBlocked(format!("Unsafe Zcash key path: {e}")))?;
    let store = SecretStore::new(data_dir);
    if key_path.is_file() {
        let raw = fs::read(&key_path)
            .map_err(|e| ServiceError::Worker(format!("Could not read sealed Zcash key: {e}")))?;
        let mut plain = store
            .unprotect(&raw, ZCASH_DB_KEY_AAD)
            .map_err(|e| ServiceError::Worker(format!("Could not unseal Zcash key: {e}")))?;
        if plain.len() != 32 {
            wipe_bytes(&mut plain);
            return Err(ServiceError::Worker(
                "Sealed Zcash DB key has invalid length.".into(),
            ));
        }
        let hex_key = hex::encode(&plain);
        wipe_bytes(&mut plain);
        return Ok(hex_key);
    }
    let mut raw_key = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut raw_key);
    let sealed = store
        .protect(&raw_key, ZCASH_DB_KEY_AAD)
        .map_err(|e| ServiceError::Worker(format!("Could not seal Zcash DB key: {e}")))?;
    let hex_key = hex::encode(raw_key);
    wipe_bytes(&mut raw_key);
    write_owner_only_atomically(&key_path, &sealed)
        .map_err(|e| ServiceError::Worker(format!("Could not save sealed Zcash DB key: {e}")))?;
    Ok(hex_key)
}

// ============================================================================
// DesktopService Custody Bridge Operations
// ============================================================================

impl DesktopService {
    /// Immediately hard-kills and reaps all supervised custody sidecars for this service.
    pub fn teardown_custody_sidecars(&self, reason: &str) {
        let slot = custody_slot_for_service(self);
        slot.teardown_hard(reason);
    }

    /// Records the latest verified Private Funds Tor SOCKS5 endpoint (or `None` when Tor stops).
    pub fn record_private_funds_tor_endpoint(&self, endpoint: Option<String>) {
        let slot = custody_slot_for_service(self);
        if let Ok(mut g) = slot.cached_tor_endpoint.lock() {
            *g = endpoint.clone();
        }
        if endpoint.is_none() {
            slot.teardown_hard("Private Funds Tor endpoint cleared");
        }
    }

    /// Side-effect-free readiness status for a custody sidecar binary.
    pub fn custody_sidecar_status(&self, kind: CustodySidecarKind) -> CustodySidecarStatus {
        let slot = custody_slot_for_service(self);
        let running_path = match kind {
            CustodySidecarKind::CloakWallet => slot.wallet.lock().ok().and_then(|g| {
                g.as_ref()
                    .filter(|s| s.is_running())
                    .map(|s| s.binary_path.clone())
            }),
            CustodySidecarKind::CloakZcashWallet => slot.zcash.lock().ok().and_then(|g| {
                g.as_ref()
                    .filter(|s| s.is_running())
                    .map(|s| s.binary_path.clone())
            }),
        };
        if let Some(p) = running_path {
            return CustodySidecarStatus {
                kind,
                staged: true,
                verified: true,
                running: true,
                binary_path: Some(p.display().to_string()),
                detail: format!("Verified {} custody sidecar attached.", kind.binary_stem()),
            };
        }
        match resolve_verified_sidecar(kind, &slot.data_dir) {
            Ok(p) => CustodySidecarStatus {
                kind,
                staged: true,
                verified: true,
                running: false,
                binary_path: Some(p.display().to_string()),
                detail: format!(
                    "Verified {} staged on disk (standby until needed).",
                    kind.binary_stem()
                ),
            },
            Err(CustodyBridgeError::NotStaged { detail, .. }) => CustodySidecarStatus {
                kind,
                staged: false,
                verified: false,
                running: false,
                binary_path: None,
                detail: format!("Custody sidecar not staged — {detail}"),
            },
            Err(err) => CustodySidecarStatus {
                kind,
                staged: false,
                verified: false,
                running: false,
                binary_path: None,
                detail: err.to_string(),
            },
        }
    }

    pub(crate) fn check_production_custody_ready_for_rail(
        &self,
        rail: RailKind,
    ) -> Result<(), ServiceError> {
        let kind = match rail {
            RailKind::ZcashShielded => CustodySidecarKind::CloakZcashWallet,
            _ => CustodySidecarKind::CloakWallet,
        };
        let (locked, offline, profile, tor_available) = {
            let g = self.inner.lock().expect("service lock");
            (
                g.meta.locked,
                g.meta.offline_session_enforced,
                wire_to_profile(&g.meta.security_profile),
                g.meta.tor_available,
            )
        };
        if locked {
            return Err(ServiceError::Locked(
                "Private Funds is locked; unlock with fresh owner presence.".into(),
            ));
        }
        if offline || profile == SecurityProfile::LocalOnly {
            return Err(ServiceError::ExecutionBlocked(
                "Custody dispatch blocked in Local only or Offline Session.".into(),
            ));
        }
        if !tor_available {
            return Err(ServiceError::Worker(
                "Private Funds Tor circuit is unavailable; refusing clearnet fallback.".into(),
            ));
        }
        let slot = custody_slot_for_service(self);
        resolve_verified_sidecar(kind, &slot.data_dir)
            .map(|_| ())
            .map_err(CustodyBridgeError::into_service_error)
    }

    fn verify_and_consume_presence(
        &self,
        presence: &PresenceEvidence,
        audit_kind: &str,
        audit_msg: &str,
    ) -> Result<(u64, u64), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        if g.meta.locked {
            return Err(ServiceError::Locked(
                g.meta
                    .lock_reason
                    .clone()
                    .unwrap_or_else(|| "Locked".into()),
            ));
        }
        let ok = presence.is_authorized_for(
            self.owner_principal_id,
            &self.device_id,
            g.meta.service_generation,
            g.presence_lock_epoch,
            g.fixture_mode,
        ) && (presence.simulated || g.pending_presence_nonces.remove(&presence.nonce));
        if !ok {
            let _ = g.ledger.record_audit(
                "private_funds",
                0,
                "presence_denied",
                "Rejected Private Funds custody request with stale, replayed, or denied presence.",
            );
            return Err(ServiceError::PresenceFailed(
                presence
                    .reason
                    .clone()
                    .unwrap_or_else(|| "Fresh OS owner presence is required.".into()),
            ));
        }
        let _ = g
            .ledger
            .record_audit("private_funds", 0, audit_kind, audit_msg);
        Ok((g.meta.service_generation, g.meta.policy_epoch))
    }

    fn acquire_sidecar(
        &self,
        kind: CustodySidecarKind,
        require_live_tor: bool,
    ) -> Result<Arc<SupervisedSidecar>, CustodyBridgeError> {
        let (locked, offline, profile, tor_available, sgen, epoch) = {
            let g = self.inner.lock().expect("service lock");
            (
                g.meta.locked,
                g.meta.offline_session_enforced,
                wire_to_profile(&g.meta.security_profile),
                g.meta.tor_available,
                g.meta.service_generation,
                g.meta.policy_epoch,
            )
        };
        if locked {
            return Err(CustodyBridgeError::PostureBlocked(
                "Private Funds is locked.".into(),
            ));
        }
        if offline || profile == SecurityProfile::LocalOnly {
            return Err(CustodyBridgeError::PostureBlocked(
                "Private Funds custody sidecars are blocked in Local only / Offline Session."
                    .into(),
            ));
        }
        if require_live_tor && !tor_available {
            return Err(CustodyBridgeError::TorRequired(
                "Private Funds Tor circuit is unavailable; refusing clearnet fallback.".into(),
            ));
        }

        let slot = custody_slot_for_service(self);
        let (proxy_url, tor_online) = slot.resolve_tor_proxy_url(require_live_tor)?;
        let bin_path = resolve_verified_sidecar(kind, &slot.data_dir)?;

        let holder = match kind {
            CustodySidecarKind::CloakWallet => &slot.wallet,
            CustodySidecarKind::CloakZcashWallet => &slot.zcash,
        };
        let mut guard = holder.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = guard.as_ref() {
            let same_gen = slot.attached_session_gen.load(Ordering::Acquire) == sgen
                && slot.attached_policy_epoch.load(Ordering::Acquire) == epoch;
            let same_proxy =
                existing.tor_proxy_url == proxy_url && existing.tor_online == tor_online;
            if existing.is_running() && same_gen && same_proxy && existing.binary_path == bin_path {
                return Ok(Arc::clone(existing));
            }
            existing.teardown_hard("restarting custody sidecar for new generation or Tor proxy");
            *guard = None;
        }

        let spawned =
            SupervisedSidecar::spawn(kind, bin_path, &slot.data_dir, proxy_url, tor_online)?;
        slot.attached_session_gen.store(sgen, Ordering::Release);
        slot.attached_policy_epoch.store(epoch, Ordering::Release);
        *guard = Some(Arc::clone(&spawned));
        drop(guard);
        ensure_custody_watchdog(self, &slot);
        Ok(spawned)
    }

    fn call_wallet_op(
        &self,
        op: &str,
        mut fields: Map<String, Value>,
        require_live_tor: bool,
        timeout: Duration,
    ) -> Result<Value, CustodyBridgeError> {
        let sidecar = self.acquire_sidecar(CustodySidecarKind::CloakWallet, require_live_tor)?;
        fields.insert("op".into(), Value::String(op.to_owned()));
        let bytes = serde_json::to_vec(&Value::Object(fields))
            .map_err(|e| CustodyBridgeError::Protocol(format!("serialize {op}: {e}")))?;
        sidecar.call_line(bytes, None, timeout)
    }

    fn call_zcash_op(
        &self,
        op: &str,
        params: Value,
        require_live_tor: bool,
        timeout: Duration,
    ) -> Result<Value, CustodyBridgeError> {
        let sidecar =
            self.acquire_sidecar(CustodySidecarKind::CloakZcashWallet, require_live_tor)?;
        let slot = custody_slot_for_service(self);
        let wallet_id = slot
            .zcash_opened
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|z| z.wallet_id.clone()))
            .unwrap_or_else(|| "default".into());
        let sgen = self
            .inner
            .lock()
            .expect("service lock")
            .meta
            .service_generation;
        let op_id = Uuid::new_v4().to_string();
        let req = json!({
            "schemaVersion": 1,
            "opId": op_id,
            "walletId": wallet_id,
            "network": "testnet",
            "sessionGeneration": sgen,
            "op": op,
            "params": params,
        });
        let bytes = serde_json::to_vec(&req)
            .map_err(|e| CustodyBridgeError::Protocol(format!("serialize zcash {op}: {e}")))?;
        sidecar.call_line(bytes, Some(op_id), timeout)
    }

    /// Queries `cloak-wallet`'s `hardwareDevices` RPC off the UI thread and evaluates every
    /// discovered device against `cloak_core::hardware_policy` (USB-only, EOL Nano S blocked).
    pub fn scan_hardware_devices(
        &self,
        account_index: u32,
    ) -> Result<HardwareScanReport, ServiceError> {
        let mut fields = Map::new();
        fields.insert("accountIndex".into(), json!(account_index));
        match self.call_wallet_op("hardwareDevices", fields, false, DEFAULT_RPC_TIMEOUT) {
            Ok(val) => {
                let raw_devices = val
                    .get("devices")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut devices = Vec::with_capacity(raw_devices.len());
                for item in raw_devices {
                    let device_id = item
                        .get("deviceId")
                        .and_then(Value::as_str)
                        .unwrap_or("usb-device")
                        .to_owned();
                    let vendor = item
                        .get("vendor")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_owned();
                    let model = item
                        .get("model")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_owned();
                    let transport = item
                        .get("transport")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_owned();
                    let firmware_version = item
                        .get("firmwareVersion")
                        .and_then(Value::as_str)
                        .unwrap_or("unverified")
                        .to_owned();
                    let app_version = item
                        .get("appVersion")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let sidecar_allowed = item
                        .get("versionAllowed")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let sidecar_block = item
                        .get("blockReason")
                        .and_then(Value::as_str)
                        .map(str::to_owned);

                    // Independent host-side hardware policy verification.
                    let host_policy = HardwareVendor::from_str_strict(&vendor)
                        .ok_or_else(|| format!("Unsupported hardware vendor '{vendor}'."))
                        .and_then(|v| {
                            let canonical_model = match (
                                v,
                                model
                                    .trim()
                                    .to_ascii_lowercase()
                                    .replace(['-', ' '], "_")
                                    .as_str(),
                            ) {
                                (HardwareVendor::Trezor, "one") => "trezor_one".to_owned(),
                                (HardwareVendor::Trezor, "model_t" | "t") => {
                                    "trezor_model_t".to_owned()
                                }
                                (HardwareVendor::Trezor, "safe_3") => "trezor_safe_3".to_owned(),
                                (HardwareVendor::Trezor, "safe_5") => "trezor_safe_5".to_owned(),
                                (_, other) => other.to_owned(),
                            };
                            evaluate_hardware_policy(
                                v,
                                &canonical_model,
                                HardwareTransport::parse_loose(&transport),
                                Some(&firmware_version),
                                app_version.as_deref(),
                            )
                            .map_err(|e| e.to_string())
                        });
                    let (version_allowed, block_reason) = match host_policy {
                        Ok(()) if sidecar_allowed => (true, None),
                        Ok(()) => (
                            false,
                            sidecar_block
                                .or_else(|| Some("Device blocked by sidecar policy.".into())),
                        ),
                        Err(reason) => (false, sidecar_block.or(Some(reason))),
                    };
                    devices.push(LiveHardwareDevice {
                        device_id,
                        vendor,
                        model,
                        transport,
                        firmware_version,
                        app_version,
                        version_allowed,
                        block_reason,
                    });
                }
                let challenge_message = val
                    .get("challengeMessage")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| hardware_challenge_message(account_index));
                let derivation_path = val
                    .get("derivationPath")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| hardware_derivation_path(account_index));
                let status_message = if devices.is_empty() {
                    "No Ledger/Trezor detected over USB.".into()
                } else {
                    let allowed_cnt = devices.iter().filter(|d| d.version_allowed).count();
                    format!(
                        "Detected {} USB device(s) ({allowed_cnt} verified allowed).",
                        devices.len()
                    )
                };
                Ok(HardwareScanReport {
                    sidecar_staged: true,
                    usb_only: val.get("usbOnly").and_then(Value::as_bool).unwrap_or(true),
                    bluetooth_blocked: val
                        .get("bluetoothBlocked")
                        .and_then(Value::as_bool)
                        .unwrap_or(true),
                    challenge_message,
                    derivation_path,
                    devices,
                    status_message,
                })
            }
            Err(CustodyBridgeError::NotStaged { detail, .. }) => Ok(HardwareScanReport {
                sidecar_staged: false,
                usb_only: true,
                bluetooth_blocked: true,
                challenge_message: hardware_challenge_message(account_index),
                derivation_path: hardware_derivation_path(account_index),
                devices: Vec::new(),
                status_message: format!("Custody sidecar not staged — {detail}"),
            }),
            Err(err) => Err(err.into_service_error()),
        }
    }

    /// Scans live ERC-20 token approvals via `cloak-wallet`'s `allowanceScan` over Private Funds Tor.
    pub fn scan_token_allowances(
        &self,
        owner: Option<&str>,
    ) -> Result<Vec<LiveAllowanceEntry>, ServiceError> {
        let mut fields = Map::new();
        if let Some(addr) = owner.map(str::trim).filter(|s| !s.is_empty()) {
            let checked = parse_eip55_or_hex_address(addr)
                .map_err(|e| ServiceError::ExecutionBlocked(e.to_string()))?;
            fields.insert("owner".into(), json!(eip55_checksum(&checked)));
        }
        let profile = {
            let g = self.inner.lock().expect("service lock");
            g.meta.security_profile.clone()
        };
        fields.insert("securityProfile".into(), json!(profile));
        let val = self
            .call_wallet_op("allowanceScan", fields, true, DEFAULT_RPC_TIMEOUT)
            .map_err(CustodyBridgeError::into_service_error)?;
        let chain_id = val.get("chainId").and_then(Value::as_u64).unwrap_or(1);
        let raw_list = val
            .get("allowances")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut out = Vec::with_capacity(raw_list.len());
        for (idx, item) in raw_list.into_iter().enumerate() {
            let token_address = item
                .get("token")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let spender_address = item
                .get("spender")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if !is_valid_evm_address(&token_address) || !is_valid_evm_address(&spender_address) {
                continue;
            }
            let token_symbol = item
                .get("tokenSymbol")
                .and_then(Value::as_str)
                .unwrap_or("ERC20")
                .to_owned();
            let token_decimals = item
                .get("tokenDecimals")
                .and_then(Value::as_u64)
                .and_then(|d| u8::try_from(d).ok())
                .unwrap_or(18);
            let spender_label = item
                .get("spenderLabel")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(&spender_address)
                .to_owned();
            let allowance_raw = item
                .get("allowanceRaw")
                .and_then(Value::as_str)
                .unwrap_or("0")
                .to_owned();
            let is_unlimited = item
                .get("isUnlimited")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let amount_display = item
                .get("allowanceFormatted")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{allowance_raw} {token_symbol}"));
            let state = if is_unlimited {
                AllowanceBadgeState::UnlimitedRisk
            } else if allowance_raw.trim() == "0" {
                AllowanceBadgeState::RevokedVerified
            } else {
                AllowanceBadgeState::BoundedActive
            };
            out.push(LiveAllowanceEntry {
                id: format!("live-allow-{chain_id}-{idx}-{token_symbol}"),
                chain_id,
                token_symbol,
                token_decimals,
                token_address,
                spender_label,
                spender_address,
                allowance_raw,
                amount_display,
                state,
            });
        }
        Ok(out)
    }

    /// Resolves an ENS `.eth` name strictly over Private Funds' isolated Tor circuit via
    /// `cloak-wallet`'s `resolveEns` op (including ERC-3668 CCIP-Read SSRF validation).
    pub fn resolve_ens_over_tor(&self, name: &str) -> Result<EnsResolutionResult, ServiceError> {
        let (normalized, local_hash) =
            validate_ens_name_and_hash(name).map_err(ServiceError::ExecutionBlocked)?;
        let mut fields = Map::new();
        fields.insert("name".into(), json!(normalized));
        let val = self
            .call_wallet_op("resolveEns", fields, true, DEFAULT_RPC_TIMEOUT)
            .map_err(CustodyBridgeError::into_service_error)?;
        let routed_via_isolated_tor = val
            .get("routedViaIsolatedTor")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !routed_via_isolated_tor {
            return Err(ServiceError::Worker(
                "Refused ENS resolution response that was not routed over isolated Tor.".into(),
            ));
        }
        let address = val
            .get("address")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| {
                parse_eip55_or_hex_address(raw)
                    .map(|b| eip55_checksum(&b))
                    .map_err(|e| ServiceError::Worker(format!("Invalid ENS address returned: {e}")))
            })
            .transpose()?;
        Ok(EnsResolutionResult {
            name: val
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&normalized)
                .to_owned(),
            namehash: val
                .get("namehash")
                .and_then(Value::as_str)
                .unwrap_or(&local_hash)
                .to_owned(),
            resolver: val
                .get("resolver")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            address,
            stealth_meta_address: val
                .get("stealthMetaAddress")
                .and_then(Value::as_str)
                .map(str::to_owned),
            routed_via_isolated_tor,
            ccip_used: val
                .get("ccipUsed")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }

    /// Generates a fresh 12-word BIP-39 EVM shielded seed via `cloak-wallet` behind fresh OS presence.
    pub fn create_evm_shielded_seed(
        &self,
        presence: &PresenceEvidence,
    ) -> Result<SeedCreateResult, ServiceError> {
        let _ = self.verify_and_consume_presence(
            presence,
            "evm_seed_create",
            "Generated ephemeral 12-word EVM shielded seed via verified custody sidecar.",
        )?;
        let val = self
            .call_wallet_op("phrase", Map::new(), false, DEFAULT_RPC_TIMEOUT)
            .map_err(CustodyBridgeError::into_service_error)?;
        let phrase = val
            .get("phrase")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ServiceError::Worker("Custody sidecar returned an empty recovery phrase.".into())
            })?
            .to_owned();
        let word_count = phrase.split_whitespace().count();
        Ok(SeedCreateResult {
            phrase,
            word_count,
            sidecar_kind: CustodySidecarKind::CloakWallet,
        })
    }

    /// Opens / imports a 12-word EVM shielded seed in `cloak-wallet` over Tor behind fresh OS presence.
    pub fn import_evm_shielded_seed(
        &self,
        phrase: &str,
        chain_id: u64,
        presence: &PresenceEvidence,
    ) -> Result<SeedImportResult, ServiceError> {
        let mut clean = validate_seed_words(phrase, 12)?;
        let _ = self.verify_and_consume_presence(
            presence,
            "evm_seed_import",
            &format!("Opened 12-word EVM shielded wallet on chain {chain_id}."),
        )?;
        let rpc = default_https_rpc_for_chain(chain_id)?;
        let slot = custody_slot_for_service(self);
        let state_dir = slot.data_dir.join("shielded-wallet");
        let _ = make_owner_only_dir(&state_dir);

        let mut fields = Map::new();
        fields.insert("secret".into(), json!({ "phrase": clean.as_str() }));
        fields.insert("network".into(), json!({ "chainID": chain_id, "rpc": rpc }));
        fields.insert("stateDirectory".into(), json!(state_dir));
        let res = self.call_wallet_op("open", fields, true, BROADCAST_RPC_TIMEOUT);
        wipe_string(&mut clean);
        let val = res.map_err(CustodyBridgeError::into_service_error)?;
        let wallet_id = val
            .get("walletID")
            .and_then(Value::as_str)
            .unwrap_or("wallet")
            .to_owned();
        let private_address = val
            .get("privateAddress")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let public_address = val
            .get("publicAddress")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let synced_block = val.get("syncedBlock").and_then(Value::as_u64).unwrap_or(0);
        if let Ok(mut opened) = slot.wallet_opened.lock() {
            *opened = Some(OpenedWalletSession {
                private_address: private_address.clone(),
                public_address: public_address.clone(),
                synced_block,
            });
        }
        Ok(SeedImportResult {
            wallet_id,
            chain_id,
            private_address,
            public_address,
            synced_block,
        })
    }

    /// Exports the active RAILGUN 0zk viewing key from `cloak-wallet` behind fresh OS presence.
    pub fn reveal_railgun_viewing_key(
        &self,
        presence: &PresenceEvidence,
    ) -> Result<String, ServiceError> {
        let _ = self.verify_and_consume_presence(
            presence,
            "railgun_viewing_key_export",
            "Exported volatile RAILGUN viewing key from verified custody sidecar.",
        )?;
        let val = self
            .call_wallet_op("exportViewingKey", Map::new(), false, DEFAULT_RPC_TIMEOUT)
            .map_err(CustodyBridgeError::into_service_error)?;
        let vk = val
            .get("viewingKey")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ServiceError::Worker(
                    "No RAILGUN viewing key returned (open a 12-word shielded wallet first)."
                        .into(),
                )
            })?;
        Ok(vk.to_owned())
    }

    /// Generates a fresh isolated 24-word Zcash Orchard seed via `cloak-zcash-wallet`.
    pub fn create_zcash_seed(
        &self,
        presence: &PresenceEvidence,
    ) -> Result<ZcashCreateResult, ServiceError> {
        let _ = self.verify_and_consume_presence(
            presence,
            "zcash_seed_create",
            "Created isolated 24-word Zcash Orchard wallet via verified sidecar.",
        )?;
        let slot = custody_slot_for_service(self);
        let mut db_key = load_or_create_zcash_db_key_hex(&slot.data_dir)?;
        let res = self.call_zcash_op(
            "CreateWallet",
            json!({ "dbKeyHex": db_key.as_str(), "endpoint": Value::Null }),
            false,
            DEFAULT_RPC_TIMEOUT,
        );
        wipe_string(&mut db_key);
        let val = res.map_err(CustodyBridgeError::into_service_error)?;
        let wallet_id = val
            .get("walletId")
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_owned();
        let mnemonic24 = val
            .get("mnemonic24")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let unified_address = val
            .get("unifiedAddress")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let birthday_height = val
            .get("birthdayHeight")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if mnemonic24.split_whitespace().count() != 24 {
            return Err(ServiceError::Worker(
                "Zcash sidecar did not return a valid 24-word recovery phrase.".into(),
            ));
        }
        if let Ok(mut opened) = slot.zcash_opened.lock() {
            *opened = Some(OpenedZcashSession {
                wallet_id: wallet_id.clone(),
                unified_address: unified_address.clone(),
                spendable_zatoshis: 0,
                synced_height: birthday_height,
                tip_height: birthday_height,
                pending_txids: Vec::new(),
            });
        }
        Ok(ZcashCreateResult {
            wallet_id,
            mnemonic24,
            unified_address,
            birthday_height,
        })
    }

    /// Restores an isolated 24-word Zcash Orchard seed via `cloak-zcash-wallet`.
    pub fn restore_zcash_seed(
        &self,
        mnemonic24: &str,
        birthday_height: Option<u64>,
        presence: &PresenceEvidence,
    ) -> Result<ZcashRestoreResult, ServiceError> {
        let mut clean = validate_seed_words(mnemonic24, 24)?;
        let _ = self.verify_and_consume_presence(
            presence,
            "zcash_seed_restore",
            "Restored isolated 24-word Zcash Orchard wallet via verified sidecar.",
        )?;
        let slot = custody_slot_for_service(self);
        let mut db_key = load_or_create_zcash_db_key_hex(&slot.data_dir)?;
        let res = self.call_zcash_op(
            "RestoreWallet",
            json!({
                "mnemonic24": clean.as_str(),
                "dbKeyHex": db_key.as_str(),
                "birthdayHeight": birthday_height,
                "useQsk": true,
                "endpoint": Value::Null,
            }),
            true,
            BROADCAST_RPC_TIMEOUT,
        );
        wipe_string(&mut clean);
        wipe_string(&mut db_key);
        let val = res.map_err(CustodyBridgeError::into_service_error)?;
        let wallet_id = val
            .get("walletId")
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_owned();
        let network = val
            .get("network")
            .and_then(Value::as_str)
            .unwrap_or("testnet")
            .to_owned();
        let unified_address = val
            .get("unifiedAddress")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let bday = val
            .get("birthdayHeight")
            .and_then(Value::as_u64)
            .unwrap_or(birthday_height.unwrap_or(0));
        let pending_txids: Vec<String> = val
            .get("pendingTxids")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        if let Ok(mut opened) = slot.zcash_opened.lock() {
            *opened = Some(OpenedZcashSession {
                wallet_id: wallet_id.clone(),
                unified_address: unified_address.clone(),
                spendable_zatoshis: 0,
                synced_height: bday,
                tip_height: bday,
                pending_txids: pending_txids.clone(),
            });
        }
        Ok(ZcashRestoreResult {
            wallet_id,
            network,
            unified_address,
            birthday_height: bday,
            pending_txids,
        })
    }

    /// Exports an encrypted `.cloakvault` backup (PBKDF2-HMAC-SHA512 600k + ChaCha20-Poly1305)
    /// into `<data_dir>/backups/` with owner-only `0600` permissions behind fresh OS presence.
    pub fn export_cloakvault_backup(
        &self,
        passphrase: &str,
        presence: &PresenceEvidence,
    ) -> Result<VaultBackupResult, ServiceError> {
        if passphrase.trim().chars().count() < WalletRecoveryVault::MINIMUM_PASSPHRASE_LENGTH {
            return Err(ServiceError::ExecutionBlocked(format!(
                "Use a recovery passphrase of at least {} characters.",
                WalletRecoveryVault::MINIMUM_PASSPHRASE_LENGTH
            )));
        }
        let _ = self.verify_and_consume_presence(
            presence,
            "cloakvault_export",
            "Exported encrypted 0600 .cloakvault recovery backup.",
        )?;
        let data_dir = self.data_dir();
        let cred_path = data_dir.join("credentials.enc");
        reject_symlink_path(&cred_path)
            .map_err(|e| ServiceError::ExecutionBlocked(format!("Unsafe vault store: {e}")))?;
        let store = EncryptedCredentialStore::open(&cred_path, SecretStore::new(&data_dir))
            .map_err(|e| ServiceError::Worker(e.to_string()))?;
        let backups_dir = data_dir.join("backups");
        make_owner_only_dir(&backups_dir)
            .map_err(|e| ServiceError::Worker(format!("Could not prepare backups dir: {e}")))?;
        let stamp = Utc::now().format("%Y-%m-%d-%H%M%S");
        let dest = backups_dir.join(format!("Regents-Cloak-Wallets-{stamp}.cloakvault"));
        let summary = store
            .export_cloakvault(passphrase, &dest)
            .map_err(|e| ServiceError::Worker(e.to_string()))?;
        Ok(VaultBackupResult {
            path: summary.path,
            entry_count: summary.entry_count,
            sha256_prefix: summary.sha256_prefix,
            summary: summary.summary,
        })
    }

    /// Decrypts and restores non-conflicting wallets from a `.cloakvault` backup behind fresh presence.
    pub fn restore_cloakvault_backup(
        &self,
        source_path: &Path,
        passphrase: &str,
        presence: &PresenceEvidence,
    ) -> Result<VaultRestoreResult, ServiceError> {
        if passphrase.trim().is_empty() {
            return Err(ServiceError::ExecutionBlocked(
                "Enter the backup passphrase to decrypt .cloakvault.".into(),
            ));
        }
        reject_symlink_path(source_path).map_err(|e| {
            ServiceError::ExecutionBlocked(format!("Refused unsafe backup path: {e}"))
        })?;
        let _ = self.verify_and_consume_presence(
            presence,
            "cloakvault_restore",
            "Restored encrypted .cloakvault recovery backup into local credential store.",
        )?;
        let data_dir = self.data_dir();
        let cred_path = data_dir.join("credentials.enc");
        let mut store = EncryptedCredentialStore::open(&cred_path, SecretStore::new(&data_dir))
            .map_err(|e| ServiceError::Worker(e.to_string()))?;
        let imported = store
            .import_cloakvault(source_path, passphrase)
            .map_err(|e| ServiceError::Worker(e.to_string()))?;
        Ok(VaultRestoreResult {
            imported_count: imported.imported_count,
            skipped_duplicates: imported.skipped_duplicates,
            total_wallets: imported.wallets.len(),
            addresses: imported.wallets.into_iter().map(|w| w.address).collect(),
        })
    }

    /// Exports an encrypted 0600 Zcash recovery envelope from `cloak-zcash-wallet`.
    pub fn export_zcash_recovery_backup(
        &self,
        passphrase: &str,
        presence: &PresenceEvidence,
    ) -> Result<VaultBackupResult, ServiceError> {
        if passphrase.trim().chars().count() < WalletRecoveryVault::MINIMUM_PASSPHRASE_LENGTH {
            return Err(ServiceError::ExecutionBlocked(format!(
                "Use a recovery passphrase of at least {} characters.",
                WalletRecoveryVault::MINIMUM_PASSPHRASE_LENGTH
            )));
        }
        let _ = self.verify_and_consume_presence(
            presence,
            "zcash_backup_export",
            "Exported encrypted 0600 Zcash recovery backup.",
        )?;
        let val = self
            .call_zcash_op(
                "ExportRecovery",
                json!({ "passphrase": passphrase }),
                false,
                DEFAULT_RPC_TIMEOUT,
            )
            .map_err(CustodyBridgeError::into_service_error)?;
        let bytes = serde_json::to_vec_pretty(&val)
            .map_err(|e| ServiceError::Worker(format!("Encode Zcash backup: {e}")))?;
        let backups_dir = self.data_dir().join("backups");
        make_owner_only_dir(&backups_dir)
            .map_err(|e| ServiceError::Worker(format!("Could not prepare backups dir: {e}")))?;
        let stamp = Utc::now().format("%Y-%m-%d-%H%M%S");
        let dest = backups_dir.join(format!("Regents-Cloak-Zcash-{stamp}.cloakzcash"));
        write_owner_only_atomically(&dest, &bytes)
            .map_err(|e| ServiceError::Worker(format!("Write Zcash backup: {e}")))?;
        let sha_prefix = hex::encode(&Sha256::digest(&bytes)[..8]);
        Ok(VaultBackupResult {
            path: dest.display().to_string(),
            entry_count: 1,
            sha256_prefix: sha_prefix,
            summary: format!("Saved encrypted 0600 Zcash backup to {}", dest.display()),
        })
    }

    /// Side-effect-free runtime status probe across all 11 Private Funds rails.
    /// Runs off the UI thread and strictly distinguishes live synced custody from unattached sidecars.
    pub fn probe_all_private_rails_status(&self) -> AllRailsRuntimeStatus {
        let data_dir = self.data_dir();
        let slot = custody_slot_for_service(self);
        let wallet_st = self.custody_sidecar_status(CustodySidecarKind::CloakWallet);
        let zcash_st = self.custody_sidecar_status(CustodySidecarKind::CloakZcashWallet);
        let tor_ep = slot
            .cached_tor_endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .or_else(|| probe_private_funds_tor_socks(&data_dir));

        let wallet_opened = slot.wallet_opened.lock().ok().and_then(|g| g.clone());
        let zcash_opened = slot.zcash_opened.lock().ok().and_then(|g| g.clone());

        let zama_journal = load_zama_journal_read_only(&data_dir).ok();
        let zama_valid = zama_journal.as_ref().is_some_and(|j| {
            j.verified_wrappers.iter().any(|w| {
                has_verified_valid_wrapper(
                    j,
                    cloak_core::zama::ZamaNetwork::Sepolia,
                    &w.wrapper_address,
                )
            })
        });
        let zama_interrupted = zama_journal.as_ref().map_or(0, |j| {
            j.operations
                .iter()
                .filter(|op| {
                    op.needs_reconcile_on_reopen
                        || matches!(
                            op.phase,
                            cloak_core::zama::ZamaOperationPhase::Submitted
                                | cloak_core::zama::ZamaOperationPhase::Confirming
                                | cloak_core::zama::ZamaOperationPhase::WaitingForFinalization
                        )
                })
                .count()
        });

        let ext = if cfg!(windows) { ".exe" } else { "" };
        let gnosis_subs: &[&str] = &["gnosis-vpn", "binaries", ""];
        let gnosis_bins_ok = [
            ("CLOAK_GNOSIS_VPN_CTL_BIN", format!("gnosis_vpn-ctl{ext}")),
            ("CLOAK_GNOSIS_VPN_ROOT_BIN", format!("gnosis_vpn-root{ext}")),
            (
                "CLOAK_GNOSIS_VPN_WORKER_BIN",
                format!("gnosis_vpn-worker{ext}"),
            ),
        ]
        .iter()
        .all(|(env, name)| {
            locate_installed_sidecar(env, &[name.as_str()], gnosis_subs, gnosis_subs, &[], false)
                .is_some_and(|p| is_safe_executable_file(&p))
        });
        let gnosis_daemon_running = probe_gnosis_vpn_daemon_socket(&data_dir);

        let seal_bkp_ok = ["seal-sepolia-dev", "seal-sepolia", "seal", ""]
            .iter()
            .flat_map(|sub| {
                let d = if sub.is_empty() {
                    data_dir.clone()
                } else {
                    data_dir.join(sub)
                };
                [
                    d.join("seal-sepolia-backup.json"),
                    d.join("seal-sepolia.cloakseal"),
                ]
            })
            .any(|p| p.is_file() && verify_backup_file(&p.to_string_lossy()).is_ok());

        let tacit_prover_ok = locate_installed_sidecar(
            "CLOAK_TACIT_PROVER_BIN",
            &[if cfg!(windows) {
                "tacit-prover.exe"
            } else {
                "tacit-prover"
            }],
            &["tacit", "binaries", ""],
            &["tacit", "binaries", ""],
            &[],
            false,
        )
        .is_some_and(|p| is_safe_executable_file(&p));

        let aztec_helper_ok = locate_installed_sidecar(
            "CLOAK_AZTEC_HELPER_BIN",
            &[if cfg!(windows) {
                "cloak-aztec-helper.exe"
            } else {
                "cloak-aztec-helper"
            }],
            &["packs/anon_funds_aztec", "binaries", ""],
            &["packs/anon_funds_aztec", "binaries", ""],
            &[],
            false,
        )
        .is_some_and(|p| is_safe_executable_file(&p));

        let evm_conn = if wallet_opened.is_some() && wallet_st.running {
            RailConnectionState::ConnectedSynced
        } else if wallet_st.staged {
            RailConnectionState::StagedDisconnected
        } else {
            RailConnectionState::NotConnected
        };
        let zcash_conn = if zcash_opened.is_some() && zcash_st.running {
            RailConnectionState::ConnectedSynced
        } else if zcash_st.staged {
            RailConnectionState::StagedDisconnected
        } else {
            RailConnectionState::NotConnected
        };

        let wallet_bal = wallet_opened.as_ref().map(|w| {
            format!(
                "Block {} · {}",
                w.synced_block,
                w.public_address.as_deref().unwrap_or(&w.private_address)
            )
        });

        let rails = vec![
            RailRuntimeStatus {
                rail: PrivateFundsRailId::PrivacyPoolsV2,
                connection: evm_conn,
                detail: wallet_st.detail.clone(),
                balance_summary: wallet_bal.clone(),
            },
            RailRuntimeStatus {
                rail: PrivateFundsRailId::Railgun,
                connection: evm_conn,
                detail: wallet_st.detail.clone(),
                balance_summary: wallet_bal.clone(),
            },
            RailRuntimeStatus {
                rail: PrivateFundsRailId::Zcash,
                connection: zcash_conn,
                detail: zcash_st.detail.clone(),
                balance_summary: zcash_opened.as_ref().map(|z| {
                    format!(
                        "{} zats · height {}/{}",
                        z.spendable_zatoshis, z.synced_height, z.tip_height
                    )
                }),
            },
            RailRuntimeStatus {
                rail: PrivateFundsRailId::PqaiEthereum,
                connection: if wallet_st.staged {
                    RailConnectionState::StagedDisconnected
                } else {
                    RailConnectionState::NotConnected
                },
                detail: "Offline hegota-devnet-0 structural policy ready (Mainnet locked off)."
                    .into(),
                balance_summary: None,
            },
            RailRuntimeStatus {
                rail: PrivateFundsRailId::Tacit,
                connection: if tacit_prover_ok {
                    RailConnectionState::StagedDisconnected
                } else {
                    RailConnectionState::NotConnected
                },
                detail: if tacit_prover_ok {
                    "tacit-prover binary staged on disk.".into()
                } else {
                    "Sidecar / daemon not connected (tacit-prover not staged).".into()
                },
                balance_summary: None,
            },
            RailRuntimeStatus {
                rail: PrivateFundsRailId::Seal,
                connection: if seal_bkp_ok {
                    RailConnectionState::StagedDisconnected
                } else {
                    RailConnectionState::NotConnected
                },
                detail: if seal_bkp_ok {
                    "Encrypted 0600 SEAL backup present; verify pinned seal-cli before live quote."
                        .into()
                } else {
                    "Sidecar / daemon not connected (pinned seal-cli and 0600 backup required)."
                        .into()
                },
                balance_summary: None,
            },
            RailRuntimeStatus {
                rail: PrivateFundsRailId::Aztec,
                connection: if aztec_helper_ok {
                    RailConnectionState::StagedDisconnected
                } else {
                    RailConnectionState::NotConnected
                },
                detail: if aztec_helper_ok {
                    "cloak-aztec-helper staged on disk (preview only).".into()
                } else {
                    "Sidecar / daemon not connected (cloak-aztec-helper not staged).".into()
                },
                balance_summary: None,
            },
            RailRuntimeStatus {
                rail: PrivateFundsRailId::Zama,
                connection: if zama_valid {
                    RailConnectionState::ConnectedSynced
                } else {
                    RailConnectionState::NotConnected
                },
                detail: if zama_valid {
                    format!(
                        "Verified Sepolia wrapper in local journal ({zama_interrupted} pending)."
                    )
                } else {
                    "Sidecar / daemon not connected (Sepolia wrapper unverified).".into()
                },
                balance_summary: None,
            },
            RailRuntimeStatus {
                rail: PrivateFundsRailId::Monerium,
                connection: RailConnectionState::NotConnected,
                detail: "Sidecar / daemon not connected (OAuth PKCE + SIWE session inactive)."
                    .into(),
                balance_summary: None,
            },
            RailRuntimeStatus {
                rail: PrivateFundsRailId::GnosisVpn,
                connection: if gnosis_daemon_running {
                    RailConnectionState::ConnectedSynced
                } else if gnosis_bins_ok {
                    RailConnectionState::StagedDisconnected
                } else {
                    RailConnectionState::NotConnected
                },
                detail: if gnosis_daemon_running {
                    "gnosis_vpn-ctl daemon socket responsive.".into()
                } else if gnosis_bins_ok {
                    "gnosis_vpn binaries present; daemon offline.".into()
                } else {
                    "Sidecar / daemon not connected (gnosis_vpn binaries not staged).".into()
                },
                balance_summary: None,
            },
            RailRuntimeStatus {
                rail: PrivateFundsRailId::NativeSignerDefi,
                connection: evm_conn,
                detail: wallet_st.detail.clone(),
                balance_summary: wallet_bal,
            },
        ];

        AllRailsRuntimeStatus {
            wallet_sidecar: Some(wallet_st),
            zcash_sidecar: Some(zcash_st),
            tor_endpoint: tor_ep,
            wallet_opened_address: wallet_opened
                .as_ref()
                .and_then(|w| w.public_address.clone()),
            wallet_private_address: wallet_opened.as_ref().map(|w| w.private_address.clone()),
            wallet_synced_block: wallet_opened.as_ref().map_or(0, |w| w.synced_block),
            zcash_unified_address: zcash_opened.as_ref().map(|z| z.unified_address.clone()),
            zcash_spendable_zatoshis: zcash_opened.as_ref().map_or(0, |z| z.spendable_zatoshis),
            zcash_synced_height: zcash_opened.as_ref().map_or(0, |z| z.synced_height),
            zcash_tip_height: zcash_opened.as_ref().map_or(0, |z| z.tip_height),
            zcash_pending_txids: zcash_opened
                .as_ref()
                .map(|z| z.pending_txids.clone())
                .unwrap_or_default(),
            zama_wrapper_valid: zama_valid,
            zama_interrupted_count: zama_interrupted,
            gnosis_binaries_verified: gnosis_bins_ok,
            gnosis_daemon_running,
            rails,
        }
    }

    /// Executes a staged `PrivateClearSignPlan` via the verified custody sidecar after fresh OS
    /// Owner Presence verification and `ApprovalBindingV3` revalidation (NEVER fabricates success!).
    pub fn dispatch_live_clear_sign_plan(
        &self,
        plan: &PrivateClearSignPlan,
        presence: &PresenceEvidence,
        hardware_device: Option<&LiveHardwareDevice>,
        hardware_signature_hex: Option<&str>,
    ) -> Result<LiveClearSignDispatchOutcome, ServiceError> {
        let (live_gen, live_epoch) = self.verify_and_consume_presence(
            presence,
            "clear_sign_live_dispatch",
            &format!(
                "Authorized Clear-Sign live custody dispatch for {} rev {}.",
                plan.operation_kind, plan.revision
            ),
        )?;
        if plan.service_generation != live_gen || plan.policy_epoch != live_epoch {
            return Err(ServiceError::StaleRevisionOrGeneration {
                expected_rev: plan.revision,
                got_rev: plan.revision,
                expected_gen: live_gen,
                got_gen: plan.service_generation,
            });
        }
        let sec_profile = {
            let g = self.inner.lock().expect("service lock");
            g.meta.security_profile.clone()
        };

        let mut hw_packets = Vec::new();
        let op = plan.operation_kind.as_str();
        let resp = if op == "evm.allowance.revoke" {
            let decoded = plan.decoded_call.as_ref().ok_or_else(|| {
                ServiceError::ExecutionBlocked("Missing decoded ERC-20 revoke intent.".into())
            })?;
            let spender = decoded.counterparty.as_deref().ok_or_else(|| {
                ServiceError::ExecutionBlocked(
                    "Missing spender address for allowance revoke.".into(),
                )
            })?;
            let mut build_fields = Map::new();
            build_fields.insert("chainId".into(), json!(plan.chain_id));
            build_fields.insert("token".into(), json!(plan.target_display));
            build_fields.insert("spender".into(), json!(spender));
            build_fields.insert("populateLiveParams".into(), json!(true));
            build_fields.insert("simulate".into(), json!(true));
            build_fields.insert("securityProfile".into(), json!(sec_profile));
            let built = self
                .call_wallet_op(
                    "allowanceRevokeBuild",
                    build_fields,
                    true,
                    DEFAULT_RPC_TIMEOUT,
                )
                .map_err(CustodyBridgeError::into_service_error)?;
            let tx_val = built
                .get("tx")
                .cloned()
                .ok_or_else(|| ServiceError::Worker("Sidecar revoke build missing tx.".into()))?;
            let binding_val = built
                .get("preview")
                .and_then(|p| p.get("binding"))
                .cloned()
                .ok_or_else(|| {
                    ServiceError::Worker("Sidecar revoke build missing review binding.".into())
                })?;

            let mut resolved_hw_sig = hardware_signature_hex.map(str::to_owned);
            let mut resolved_hw_addr: Option<String> = None;
            if let Some(hw) = hardware_device {
                let slot = custody_slot_for_service(self);
                let opened_addr = slot
                    .wallet_opened
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().and_then(|w| w.public_address.clone()));
                let tx_from = tx_val
                    .get("from")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| is_valid_evm_address(s))
                    .map(str::to_owned);
                let device_addr = tx_from.or(opened_addr).ok_or_else(|| {
                    ServiceError::ExecutionBlocked(
                        "Open or bind a hardware signer account address before USB Clear-Sign."
                            .into(),
                    )
                })?;
                let mut hw_fields = Map::new();
                hw_fields.insert("vendor".into(), json!(hw.vendor));
                hw_fields.insert("model".into(), json!(hw.model));
                hw_fields.insert("transport".into(), json!(hw.transport));
                hw_fields.insert("firmwareVersion".into(), json!(hw.firmware_version));
                hw_fields.insert("appVersion".into(), json!(hw.app_version));
                hw_fields.insert("accountIndex".into(), json!(0));
                hw_fields.insert("deviceAddress".into(), json!(device_addr));
                hw_fields.insert("binding".into(), binding_val.clone());
                hw_fields.insert("tx".into(), tx_val.clone());
                if let Some(ref sig) = resolved_hw_sig {
                    hw_fields.insert("signatureHex".into(), json!(sig));
                }
                let hw_resp = self
                    .call_wallet_op("hardwareSignTx", hw_fields, false, DEFAULT_RPC_TIMEOUT)
                    .map_err(CustodyBridgeError::into_service_error)?;
                if let Some(pkts) = hw_resp.get("hidPacketsHex").and_then(Value::as_array) {
                    hw_packets = pkts
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect();
                }
                if resolved_hw_sig.is_none() {
                    resolved_hw_sig = hw_resp
                        .get("signatureHex")
                        .or_else(|| hw_resp.get("verifiedSignatureHex"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                }
                if resolved_hw_sig.is_none() {
                    return Ok(LiveClearSignDispatchOutcome {
                        proposal_id: format!("pf-plan-r{}", plan.revision),
                        attempt_id: format!("att-pf-r{}", plan.revision),
                        stage: "awaiting_hardware_signature".into(),
                        tx_hash: None,
                        receipt_verified: false,
                        routed_via_tor: true,
                        hardware_packets_hex: hw_packets,
                        summary: format!(
                            "Prepared USB HID Clear-Sign packets for {} {}; confirm signature on hardware device before broadcast.",
                            hw.vendor, hw.model
                        ),
                    });
                }
                resolved_hw_addr = Some(device_addr);
            }

            let mut bc_fields = Map::new();
            bc_fields.insert("tx".into(), tx_val);
            bc_fields.insert("binding".into(), binding_val);
            bc_fields.insert("allowMainnet".into(), json!(plan.is_mainnet));
            bc_fields.insert("riskAcknowledged".into(), json!(true));
            bc_fields.insert("securityProfile".into(), json!(sec_profile));
            if let Some(ref sig) = resolved_hw_sig {
                bc_fields.insert("hardwareSignatureHex".into(), json!(sig));
            }
            if let Some(ref addr) = resolved_hw_addr {
                bc_fields.insert("hardwareSignerAddress".into(), json!(addr));
            }
            self.call_wallet_op(
                "allowanceRevokeBroadcast",
                bc_fields,
                true,
                BROADCAST_RPC_TIMEOUT,
            )
            .map_err(CustodyBridgeError::into_service_error)?
        } else if op == "safe.v141.execTransaction" {
            let mut safe_fields = Map::new();
            safe_fields.insert("chainId".into(), json!(plan.chain_id));
            safe_fields.insert("target".into(), json!(plan.target_display));
            safe_fields.insert("allowMainnet".into(), json!(plan.is_mainnet));
            safe_fields.insert("riskAcknowledged".into(), json!(true));
            safe_fields.insert("securityProfile".into(), json!(sec_profile));
            safe_fields.insert("planJcsSha256".into(), json!(plan.plan_jcs_sha256));
            self.call_wallet_op("safeTxExecute", safe_fields, true, BROADCAST_RPC_TIMEOUT)
                .map_err(CustodyBridgeError::into_service_error)?
        } else if op.starts_with("ppv2.") {
            let mut pp_fields = Map::new();
            pp_fields.insert("opId".into(), json!(format!("pp-r{}", plan.revision)));
            pp_fields.insert("planSha256".into(), json!(plan.plan_jcs_sha256));
            pp_fields.insert("ownerAuthenticated".into(), json!(true));
            pp_fields.insert("chainId".into(), json!(plan.chain_id));
            pp_fields.insert("target".into(), json!(plan.target_display));
            pp_fields.insert("amountDisplay".into(), json!(plan.amount_display));
            self.call_wallet_op(
                "privacyPoolsExecute",
                pp_fields,
                true,
                BROADCAST_RPC_TIMEOUT,
            )
            .map_err(CustodyBridgeError::into_service_error)?
        } else {
            let mut tx_fields = Map::new();
            tx_fields.insert("chainId".into(), json!(plan.chain_id));
            tx_fields.insert("target".into(), json!(plan.target_display));
            tx_fields.insert("operationKind".into(), json!(plan.operation_kind));
            tx_fields.insert("planJcsSha256".into(), json!(plan.plan_jcs_sha256));
            tx_fields.insert("allowMainnet".into(), json!(plan.is_mainnet));
            tx_fields.insert("riskAcknowledged".into(), json!(true));
            tx_fields.insert("securityProfile".into(), json!(sec_profile));
            self.call_wallet_op(
                "eip1559SignAndBroadcast",
                tx_fields,
                true,
                BROADCAST_RPC_TIMEOUT,
            )
            .map_err(CustodyBridgeError::into_service_error)?
        };

        let raw_status = resp
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("submitted")
            .to_ascii_lowercase();
        let tx_hash = resp
            .get("txHash")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if resp.get("routedViaTor").and_then(Value::as_bool) == Some(false) {
            return Err(ServiceError::Worker(
                "Refused custody broadcast response that reported clearnet routing.".into(),
            ));
        }
        let routed_via_tor = resp
            .get("routedViaTor")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let receipt_verified = matches!(raw_status.as_str(), "confirmed" | "mined" | "verified")
            && tx_hash.as_deref().is_some_and(|h| !h.is_empty());
        let stage = if receipt_verified {
            "confirmed"
        } else if matches!(raw_status.as_str(), "reverted" | "reverted_with_fees") {
            "reverted_with_fees"
        } else if matches!(raw_status.as_str(), "failed" | "rejected") {
            "failed"
        } else {
            "submitted"
        };
        let summary = resp
            .get("actionSummary")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Custody sidecar returned stage '{stage}'."));
        Ok(LiveClearSignDispatchOutcome {
            proposal_id: format!("pf-plan-r{}", plan.revision),
            attempt_id: format!("att-pf-r{}", plan.revision),
            stage: stage.to_owned(),
            tx_hash,
            receipt_verified,
            routed_via_tor,
            hardware_packets_hex: hw_packets,
            summary,
        })
    }

    /// Dispatches a Lock #2 authorized durable `AttemptRecord` to the verified attached custody
    /// sidecar in non-fixture production mode (NEVER holds `self.inner.lock()` across I/O!).
    pub(crate) fn dispatch_attempt_to_live_custody(
        &self,
        attempt: &AttemptRecord,
        rec: &ProposalRecord,
    ) -> LiveAttemptDispatchResult {
        let plan = &rec.plan;
        let is_zcash = plan.chain_context.rail_kind == RailKind::ZcashShielded
            || plan.operation_kind.starts_with("zcash.");

        let rpc_res = if is_zcash {
            self.dispatch_zcash_attempt(attempt, plan)
        } else {
            self.dispatch_wallet_attempt(attempt, rec)
        };

        match rpc_res {
            Ok(val) => interpret_live_dispatch_reply(attempt, plan, &val),
            Err(CustodyBridgeError::TorRequired(msg)) => {
                LiveAttemptDispatchResult::TorUnavailable(msg)
            }
            Err(
                CustodyBridgeError::NotStaged { detail, .. }
                | CustodyBridgeError::IntegrityFailed(detail)
                | CustodyBridgeError::PostureBlocked(detail),
            ) => LiveAttemptDispatchResult::FailedPreBroadcast(detail),
            Err(CustodyBridgeError::SidecarRejected { code, message }) => {
                LiveAttemptDispatchResult::FailedPreBroadcast(format!("{code}: {message}"))
            }
            Err(
                CustodyBridgeError::Timeout(_)
                | CustodyBridgeError::ExitedUnexpectedly(_)
                | CustodyBridgeError::TornDown(_)
                | CustodyBridgeError::Io(_)
                | CustodyBridgeError::Protocol(_),
            ) => LiveAttemptDispatchResult::OutcomeUnknown(UNCERTAIN_DISPATCH_MESSAGE.to_owned()),
        }
    }

    fn dispatch_wallet_attempt(
        &self,
        attempt: &AttemptRecord,
        rec: &ProposalRecord,
    ) -> Result<Value, CustodyBridgeError> {
        let plan = &rec.plan;
        let sec_profile = {
            let g = self.inner.lock().expect("service lock");
            g.meta.security_profile.clone()
        };
        let mut fields = Map::new();
        fields.insert("attemptId".into(), json!(attempt.attempt_id));
        fields.insert("proposalId".into(), json!(rec.proposal_id));
        fields.insert("planDigestSha256".into(), json!(rec.plan_digest));
        fields.insert("operationKind".into(), json!(plan.operation_kind));
        fields.insert("caip2".into(), json!(plan.chain_context.caip2));
        fields.insert(
            "allowMainnet".into(),
            json!(!plan.chain_context.network_class.is_test_environment()),
        );
        fields.insert("riskAcknowledged".into(), json!(true));
        fields.insert("securityProfile".into(), json!(sec_profile));
        if let Some(ref binding_json) = rec.decision_binding_json {
            fields.insert("approvalBindingJson".into(), json!(binding_json));
        }

        let op_name = match &plan.semantics {
            ReviewSemantics::EvmAllowanceChange {
                token_contract,
                spender_address,
                ..
            } => {
                fields.insert("token".into(), json!(token_contract));
                fields.insert("spender".into(), json!(spender_address));
                "allowanceRevokeBroadcast"
            }
            ReviewSemantics::SafeBatchV141(safe) => {
                fields.insert("safeAddress".into(), json!(safe.safe_address));
                fields.insert("safeTxHashHex".into(), json!(safe.safe_tx_hash_hex));
                fields.insert("nonce".into(), json!(safe.nonce));
                "safeTxExecute"
            }
            ReviewSemantics::PrivateMultiTx { .. }
                if plan.chain_context.rail_kind == RailKind::PrivacyPools =>
            {
                fields.insert("opId".into(), json!(attempt.attempt_id));
                fields.insert("planSha256".into(), json!(rec.plan_digest));
                fields.insert("ownerAuthenticated".into(), json!(true));
                "privacyPoolsExecute"
            }
            ReviewSemantics::PrivateMultiTx { .. } => {
                fields.insert("ownerAuthenticated".into(), json!(true));
                "send"
            }
            ReviewSemantics::EvmTransfer {
                to_address,
                token_contract,
                amount,
                ..
            } => {
                fields.insert("to".into(), json!(to_address));
                fields.insert("token".into(), json!(token_contract));
                fields.insert("amountAtomic".into(), json!(amount.atomic_decimal));
                "eip1559SignAndBroadcast"
            }
            ReviewSemantics::EvmUnknownCall {
                target_address,
                selector_hex,
                ..
            } => {
                fields.insert("to".into(), json!(target_address));
                fields.insert("selector".into(), json!(selector_hex));
                "eip1559SignAndBroadcast"
            }
        };

        self.call_wallet_op(op_name, fields, true, BROADCAST_RPC_TIMEOUT)
    }

    fn dispatch_zcash_attempt(
        &self,
        attempt: &AttemptRecord,
        plan: &ReviewPlanV1,
    ) -> Result<Value, CustodyBridgeError> {
        let params = json!({
            "attemptId": attempt.attempt_id,
            "proposalId": plan.proposal_id,
            "operationKind": plan.operation_kind,
            "caip2": plan.chain_context.caip2,
        });
        self.call_zcash_op("Broadcast", params, true, BROADCAST_RPC_TIMEOUT)
    }

    /// Queries the live custody sidecar for updated status on a previously dispatched attempt.
    pub(crate) fn query_live_attempt_status(
        &self,
        attempt: &AttemptRecord,
        plan: &ReviewPlanV1,
    ) -> Result<Option<LiveStatusPoll>, ServiceError> {
        let is_zcash = plan.chain_context.rail_kind == RailKind::ZcashShielded
            || plan.operation_kind.starts_with("zcash.");
        let reply = if is_zcash {
            self.call_zcash_op(
                "Reconcile",
                json!({ "transactionIds": attempt.expected_tx_refs }),
                true,
                DEFAULT_RPC_TIMEOUT,
            )
            .map_err(CustodyBridgeError::into_service_error)?
        } else if plan.chain_context.rail_kind == RailKind::PrivacyPools {
            let mut fields = Map::new();
            fields.insert("opId".into(), json!(attempt.attempt_id));
            self.call_wallet_op("privacyPoolsReconcile", fields, true, DEFAULT_RPC_TIMEOUT)
                .map_err(CustodyBridgeError::into_service_error)?
        } else {
            self.call_wallet_op("activityHistory", Map::new(), true, DEFAULT_RPC_TIMEOUT)
                .map_err(CustodyBridgeError::into_service_error)?
        };
        match interpret_live_dispatch_reply(attempt, plan, &reply) {
            LiveAttemptDispatchResult::Observations {
                observations,
                chain_instance,
            } => Ok(Some(LiveStatusPoll {
                observations,
                chain_instance,
            })),
            _ => Ok(None),
        }
    }
}

fn interpret_live_dispatch_reply(
    attempt: &AttemptRecord,
    plan: &ReviewPlanV1,
    val: &Value,
) -> LiveAttemptDispatchResult {
    let observed_instance = val
        .get("chainInstanceGen")
        .and_then(Value::as_str)
        .map(str::to_owned);

    // Zcash `Broadcast` / `Reconcile` format (`submitted`, `confirmed`, `expired`, `outcomeUnknown`).
    if val.get("submitted").is_some() || val.get("confirmed").is_some() {
        let mut obs = Vec::new();
        let mut seen = BTreeSet::new();
        for (key, status, verified, msg) in [
            (
                "confirmed",
                TxStatus::Confirmed,
                true,
                "Confirmed on chain (Zcash custody sidecar receipt verified).",
            ),
            (
                "submitted",
                TxStatus::Submitted,
                false,
                "Broadcast by Zcash custody sidecar; awaiting confirmations.",
            ),
            (
                "expired",
                TxStatus::RevertedWithFees,
                true,
                "Zcash transaction expired before block inclusion.",
            ),
            (
                "outcomeUnknown",
                TxStatus::OutcomeUnknown,
                false,
                UNCERTAIN_DISPATCH_MESSAGE,
            ),
        ] {
            if let Some(arr) = val.get(key).and_then(Value::as_array) {
                for id in arr.iter().filter_map(Value::as_str) {
                    if !id.is_empty() && seen.insert(id.to_owned()) {
                        obs.push(TxObservation {
                            tx_ref: id.to_owned(),
                            status,
                            status_message: msg.to_owned(),
                            block_ref: None,
                            fee_charged: None,
                            principal_settled: status == TxStatus::Confirmed,
                            receipt_verified: verified,
                        });
                    }
                }
            }
        }
        if !obs.is_empty() {
            return LiveAttemptDispatchResult::Observations {
                observations: obs,
                chain_instance: observed_instance,
            };
        }
    }

    // Standard `cloak-wallet` tx reply (`status`, `txHash`, optional `transactions`, optional `feeChargedWei`).
    let status_str = val
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("submitted")
        .to_ascii_lowercase();
    if matches!(status_str.as_str(), "failed" | "rejected") {
        let reason = val
            .get("reason")
            .or_else(|| val.get("actionSummary"))
            .and_then(Value::as_str)
            .unwrap_or("Custody sidecar rejected execution before broadcast.");
        return LiveAttemptDispatchResult::FailedPreBroadcast(reason.to_owned());
    }

    let mut tx_refs: Vec<String> = Vec::new();
    if let Some(h) = val
        .get("txHash")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        tx_refs.push(h.to_owned());
    }
    if let Some(arr) = val.get("transactions").and_then(Value::as_array) {
        for h in arr.iter().filter_map(Value::as_str) {
            if !h.is_empty() && !tx_refs.iter().any(|existing| existing == h) {
                tx_refs.push(h.to_owned());
            }
        }
    }
    if tx_refs.is_empty() {
        return LiveAttemptDispatchResult::OutcomeUnknown(UNCERTAIN_DISPATCH_MESSAGE.to_owned());
    }

    let (tx_status, receipt_verified, status_message) = match status_str.as_str() {
        "confirmed" | "mined" | "verified" => (
            TxStatus::Confirmed,
            true,
            "Confirmed on chain (custody sidecar receipt verified).",
        ),
        "reverted" | "reverted_with_fees" => (
            TxStatus::RevertedWithFees,
            true,
            "Transaction reverted on chain; network fee was charged.",
        ),
        "reorged" | "reorged_missing" => (
            TxStatus::ReorgedMissing,
            false,
            "Previously confirmed receipt disappeared after a reorg.",
        ),
        "outcome_unknown" | "unknown" => {
            (TxStatus::OutcomeUnknown, false, UNCERTAIN_DISPATCH_MESSAGE)
        }
        _ => (
            TxStatus::Submitted,
            false,
            "Broadcast by custody sidecar; awaiting on-chain confirmation.",
        ),
    };

    let fee_charged = val
        .get("actualFeeWei")
        .or_else(|| val.get("feeChargedWei"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .map(|wei| {
            let mut template = attempt
                .reserved_fee
                .clone()
                .or_else(|| plan.max_fees.first().cloned())
                .unwrap_or(AssetAmount {
                    chain_ref: plan.chain_context.caip2.clone(),
                    asset_id: format!("{}/slip44:60", plan.chain_context.caip2),
                    display_symbol: Some("ETH".into()),
                    decimals: 18,
                    atomic_decimal: "0".into(),
                    precision: PrecisionProvenance::VerifiedOnChainMetadata,
                });
            template.atomic_decimal = wei.to_owned();
            template
        });

    let block_ref = val
        .get("blockRef")
        .or_else(|| val.get("blockNumber"))
        .map(|b| match b {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        });

    let observations = tx_refs
        .into_iter()
        .map(|tx_ref| TxObservation {
            tx_ref,
            status: tx_status,
            status_message: status_message.to_owned(),
            block_ref: block_ref.clone(),
            fee_charged: fee_charged.clone(),
            principal_settled: tx_status == TxStatus::Confirmed,
            receipt_verified,
        })
        .collect();
    LiveAttemptDispatchResult::Observations {
        observations,
        chain_instance: observed_instance,
    }
}

fn probe_gnosis_vpn_daemon_socket(data_dir: &Path) -> bool {
    #[cfg(unix)]
    {
        let candidates = [
            data_dir.join("gnosis-vpn/gnosis_vpn.sock"),
            PathBuf::from("/var/run/gnosis_vpn.sock"),
        ];
        candidates.iter().any(|p| {
            fs::symlink_metadata(p)
                .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_socket())
        })
    }
    #[cfg(not(unix))]
    {
        let _ = data_dir;
        false
    }
}
