//! Shared cross-platform POIDH v3 core: canonical v3 contract registry (Ethereum, Base, Arbitrum),
//! live `eth_call` on-chain verification & read-only `pendingWithdrawals` lookup (`rpc`),
//! local EXIF/metadata & disclosure preflight for proof artifacts, and read-only `cloak_poidh_*` MCP (`mcp`).
//!
//! Strictly read-only & zero-custody: never signs transactions, never embeds third-party upload secrets,
//! and enforces fail-closed `SecurityProfile` / `Strict Offline Session` / Tor egress rules.

pub mod mcp;
pub mod rpc;

use std::fs;
use std::io::Read;
use std::net::IpAddr;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::app_platform::reject_symlink_path;
use crate::private_inbox::is_refused_secret_file;
use crate::storage::write_owner_only_atomically;
use crate::taskmarket::{ArtifactLeakScan, scan_for_disclosure, sha256_hex_bytes};
use crate::taskmarket_disclosure::{MetadataScrubReport, scrub_deliverable_metadata};

pub use mcp::{
    PoidhMcpContext, REMOTE_MCP_POIDH_READ_TOOLS, dispatch_poidh_mcp_tool,
    poidh_mcp_tool_definitions,
};
pub use rpc::{
    OnChainBounty, OnChainBountyStage, OnChainVoteTracker, PoidhChainVerification,
    PoidhExpectedSnapshot, PoidhPendingWithdrawal, PoidhRpcPolicy, PoidhVerificationStatus,
    decode_bounty_tuple, decode_uint256_word, decode_voting_tracker, encode_address_call,
    encode_empty_call, encode_uint256_call, format_wei_exact, function_selector,
    query_pending_withdrawals, verify_bounty_on_chain,
};

pub const MAX_PROOF_PREFLIGHT_BYTES: usize = 25 * 1024 * 1024;
pub const MAX_PROOF_URL_CHARS: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PoidhNetwork {
    Ethereum,
    Base,
    Arbitrum,
}

impl PoidhNetwork {
    pub const ALL: [Self; 3] = [Self::Ethereum, Self::Base, Self::Arbitrum];

    pub fn parse_slug(raw: &str) -> Result<Self, PoidhError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "mainnet" | "ethereum" | "eth" => Ok(Self::Ethereum),
            "base" => Ok(Self::Base),
            "arbitrum" | "arb" => Ok(Self::Arbitrum),
            "degen" => Err(PoidhError::RetiredNetwork),
            _ => Err(PoidhError::UnsupportedNetwork),
        }
    }

    pub const fn chain_id(self) -> u64 {
        match self {
            Self::Ethereum => 1,
            Self::Base => 8453,
            Self::Arbitrum => 42161,
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Ethereum => "mainnet",
            Self::Base => "base",
            Self::Arbitrum => "arbitrum",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Ethereum => "Ethereum",
            Self::Base => "Base",
            Self::Arbitrum => "Arbitrum",
        }
    }

    pub const fn legacy_v2_offset(self) -> u64 {
        match self {
            Self::Ethereum => 0,
            Self::Base => 986,
            Self::Arbitrum => 180,
        }
    }

    pub const fn v3_core_contract(self) -> &'static str {
        match self {
            Self::Ethereum => "0xE731dFadBFf20542E10D09D26Fc71445C70d4232",
            Self::Base | Self::Arbitrum => "0x5555Fa783936C260f77385b4E153B9725feF1719",
        }
    }

    pub const fn v3_nft_contract(self) -> &'static str {
        match self {
            Self::Ethereum => "0x9c5f45d5e1382e4058d334d93c6c01442012a4d9",
            Self::Base | Self::Arbitrum => "0x27e117cc9a8da363442e7bd0618939e3eeeacf6a",
        }
    }

    pub const fn default_rpc_url(self) -> &'static str {
        match self {
            Self::Ethereum => "https://ethereum-rpc.publicnode.com",
            Self::Base => "https://base-rpc.publicnode.com",
            Self::Arbitrum => "https://arbitrum-one-rpc.publicnode.com",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoidhCanonicalId {
    pub network: PoidhNetwork,
    pub chain_id: u64,
    pub number: u64,
    pub contract_id: u64,
    pub canonical_url: String,
    pub contract_address: String,
}

impl PoidhCanonicalId {
    pub fn parse_link(raw: &str) -> Result<Self, PoidhError> {
        let trimmed = raw.trim().trim_end_matches('/');
        let rest = trimmed
            .strip_prefix("https://poidh.xyz/")
            .ok_or(PoidhError::InvalidLink)?;
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() != 3 || parts[1] != "bounty" {
            return Err(PoidhError::InvalidLink);
        }
        let slug = parts[0];
        let num_str = parts[2];
        if slug.is_empty()
            || !slug.bytes().all(|b| b.is_ascii_lowercase())
            || num_str.is_empty()
            || num_str.starts_with('0')
            || !num_str.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(PoidhError::InvalidLink);
        }
        let number = num_str.parse::<u64>().map_err(|_| PoidhError::InvalidLink)?;
        if slug == "degen" {
            return Err(PoidhError::RetiredNetwork);
        }
        let network = match slug {
            "mainnet" => PoidhNetwork::Ethereum,
            "base" => PoidhNetwork::Base,
            "arbitrum" => PoidhNetwork::Arbitrum,
            _ => return Err(PoidhError::UnsupportedNetwork),
        };
        if number <= network.legacy_v2_offset() {
            return Err(PoidhError::LegacyV2);
        }
        Ok(Self {
            network,
            chain_id: network.chain_id(),
            number,
            contract_id: number - network.legacy_v2_offset(),
            canonical_url: format!("https://poidh.xyz/{}/bounty/{number}", network.slug()),
            contract_address: network.v3_core_contract().to_string(),
        })
    }
}

#[derive(Debug, Error)]
pub enum PoidhError {
    #[error("{0}")]
    Blocked(String),
    #[error("Use a canonical POIDH bounty link like https://poidh.xyz/base/bounty/1271.")]
    InvalidLink,
    #[error("Degen is retired. Choose an Ethereum, Base, or Arbitrum v3 bounty.")]
    RetiredNetwork,
    #[error("This is a legacy v2 bounty. Choose a POIDH v3 bounty.")]
    LegacyV2,
    #[error("Unsupported network. Choose Ethereum, Base, or Arbitrum.")]
    UnsupportedNetwork,
    #[error("Invalid EVM address. Expected 0x followed by 40 hex characters.")]
    InvalidAddress,
    #[error("{0}")]
    UnsafeProofUrl(String),
    #[error("{0}")]
    UnsafePath(String),
    #[error("Proof file exceeds the 25 MiB local preflight limit.")]
    OversizedFile,
    #[error("{0}")]
    RpcUnavailable(String),
    #[error("{0}")]
    RpcDecode(String),
}

impl PoidhError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Blocked(_) => "poidh_blocked",
            Self::InvalidLink => "poidh_invalid_link",
            Self::RetiredNetwork => "poidh_retired_network",
            Self::LegacyV2 => "poidh_legacy_v2",
            Self::UnsupportedNetwork => "poidh_unsupported_network",
            Self::InvalidAddress => "poidh_invalid_address",
            Self::UnsafeProofUrl(_) => "poidh_unsafe_proof_url",
            Self::UnsafePath(_) => "unsafe_path",
            Self::OversizedFile => "poidh_oversized_file",
            Self::RpcUnavailable(_) => "poidh_rpc_unavailable",
            Self::RpcDecode(_) => "poidh_rpc_decode",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoidhContractDescriptor {
    pub network: PoidhNetwork,
    pub display_name: String,
    pub chain_id: u64,
    pub v3_core_contract: String,
    pub v3_nft_contract: String,
    pub default_rpc_url: String,
    pub legacy_v2_offset: u64,
}

pub fn poidh_v3_contract_registry() -> Vec<PoidhContractDescriptor> {
    PoidhNetwork::ALL
        .iter()
        .map(|n| PoidhContractDescriptor {
            network: *n,
            display_name: n.display_name().to_string(),
            chain_id: n.chain_id(),
            v3_core_contract: n.v3_core_contract().to_string(),
            v3_nft_contract: n.v3_nft_contract().to_string(),
            default_rpc_url: n.default_rpc_url().to_string(),
            legacy_v2_offset: n.legacy_v2_offset(),
        })
        .collect()
}

pub(crate) fn is_private_or_loopback_host(host: &str) -> bool {
    let lower = host.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if lower.is_empty()
        || lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
    {
        return true;
    }
    if let Ok(ip) = lower.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    || v4.is_unspecified()
                    || v4.is_broadcast()
                    || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64)
            }
            IpAddr::V6(v6) => {
                v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_unique_local()
                    || v6.is_unicast_link_local()
                    || v6.to_ipv4_mapped().is_some_and(|v4| {
                        v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified()
                    })
            }
        };
    }
    false
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoidhProofUrlReport {
    pub allowed: bool,
    pub scheme: String,
    pub normalized_url: String,
    pub warnings: Vec<String>,
}

/// Validates a claimant proof URI strictly against `https://` or `ipfs://` (zero inline scripts,
/// no embedded credentials, no private/loopback SSRF hosts, no bundled Railway upload secrets).
pub fn validate_proof_url(raw: &str) -> Result<PoidhProofUrlReport, PoidhError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_PROOF_URL_CHARS {
        return Err(PoidhError::UnsafeProofUrl(
            "Proof URL must be between 1 and 2,048 characters.".into(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(PoidhError::UnsafeProofUrl(
            "Proof URL must not contain whitespace or control characters.".into(),
        ));
    }
    if let Some(rest) = trimmed.strip_prefix("ipfs://") {
        let cid = rest.split('/').next().unwrap_or("");
        if cid.len() < 16 || !cid.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(PoidhError::UnsafeProofUrl(
                "IPFS proof URI must start with ipfs://<CID>.".into(),
            ));
        }
        return Ok(PoidhProofUrlReport {
            allowed: true,
            scheme: "ipfs".into(),
            normalized_url: trimmed.to_string(),
            warnings: vec![
                "Public IPFS CIDs are permanent and publicly readable; ensure metadata was scrubbed before pinning.".into(),
            ],
        });
    }
    let parsed = Url::parse(trimmed).map_err(|_| {
        PoidhError::UnsafeProofUrl("Proof URL must be a valid https:// or ipfs:// URI.".into())
    })?;
    if parsed.scheme() != "https" {
        return Err(PoidhError::UnsafeProofUrl(format!(
            "Unsupported proof URI scheme '{}'. Use https:// or ipfs://.",
            parsed.scheme()
        )));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(PoidhError::UnsafeProofUrl(
            "Proof URL must not embed credentials.".into(),
        ));
    }
    let host = parsed.host_str().unwrap_or("");
    if is_private_or_loopback_host(host) {
        return Err(PoidhError::UnsafeProofUrl(
            "Proof URL cannot target loopback or private network hosts.".into(),
        ));
    }
    Ok(PoidhProofUrlReport {
        allowed: true,
        scheme: "https".into(),
        normalized_url: parsed.as_str().to_string(),
        warnings: vec![
            "External HTTPS proof links are public once submitted; POIDH renders images/video directly and treats links as untrusted.".into(),
        ],
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoidhProofPreflightReport {
    pub ready: bool,
    pub file_name: String,
    pub format: String,
    pub original_size_bytes: usize,
    pub scrubbed_size_bytes: usize,
    pub original_sha256: String,
    pub scrubbed_sha256: String,
    pub metadata_report: MetadataScrubReport,
    pub leak_scan: ArtifactLeakScan,
    pub exported_path: Option<String>,
    pub blockers: Vec<String>,
}

/// Runs 100% local EXIF/metadata scrubbing and disclosure scanning on in-memory proof bytes.
pub fn preflight_proof_bytes(
    bytes: &[u8],
    mime_type: &str,
    file_name: &str,
    private_terms: &[String],
    private_corpus: &[(String, String)],
) -> Result<(Vec<u8>, PoidhProofPreflightReport), PoidhError> {
    if bytes.is_empty() {
        return Err(PoidhError::UnsafePath("Proof file is empty.".into()));
    }
    if bytes.len() > MAX_PROOF_PREFLIGHT_BYTES {
        return Err(PoidhError::OversizedFile);
    }
    let original_sha256 = sha256_hex_bytes(bytes);
    let (scrubbed, metadata_report) = scrub_deliverable_metadata(bytes, mime_type, file_name);
    let scrubbed_sha256 = sha256_hex_bytes(&scrubbed);
    let leak_scan = scan_for_disclosure(&scrubbed, private_terms, private_corpus);
    let mut blockers = Vec::new();
    if leak_scan.secret_count > 0 {
        blockers.push(format!("Blocked: {} secret finding(s) detected.", leak_scan.secret_count));
    }
    if leak_scan.pii_count > 0 {
        blockers.push(format!("Blocked: {} PII finding(s) detected.", leak_scan.pii_count));
    }
    if !leak_scan.private_term_hits.is_empty() {
        blockers.push(format!(
            "Blocked: {} private project term(s) matched.",
            leak_scan.private_term_hits.len()
        ));
    }
    if !leak_scan.corpus_overlap_hits.is_empty() {
        blockers.push(format!(
            "Blocked: {} verbatim overlap(s) with local private context.",
            leak_scan.corpus_overlap_hits.len()
        ));
    }
    if let Some(ref warn) = metadata_report.warning {
        blockers.push(format!("Metadata scrub warning: {warn}"));
    }
    let ready = blockers.is_empty();
    let report = PoidhProofPreflightReport {
        ready,
        file_name: file_name.to_string(),
        format: metadata_report.format.clone(),
        original_size_bytes: bytes.len(),
        scrubbed_size_bytes: scrubbed.len(),
        original_sha256,
        scrubbed_sha256,
        metadata_report,
        leak_scan,
        exported_path: None,
        blockers,
    };
    Ok((scrubbed, report))
}

fn infer_mime(file_name: &str) -> &'static str {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "txt" | "md" => "text/plain",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

/// Safely reads a local proof file (refusing symlinks, secret files, directories, and >25 MiB),
/// runs EXIF/metadata scrubbing + disclosure scanning, and optionally writes the scrubbed copy
/// atomically with `0600` permissions when `export_path` is provided and clean.
pub fn preflight_proof_file(
    source_path: &Path,
    private_terms: &[String],
    private_corpus: &[(String, String)],
    export_path: Option<&Path>,
) -> Result<PoidhProofPreflightReport, PoidhError> {
    reject_symlink_path(source_path).map_err(|e| PoidhError::UnsafePath(e.to_string()))?;
    if is_refused_secret_file(source_path) {
        return Err(PoidhError::UnsafePath(
            "Refused: credential, key, or vault files cannot be used as POIDH proof artifacts.".into(),
        ));
    }
    let meta = fs::symlink_metadata(source_path)
        .map_err(|e| PoidhError::UnsafePath(format!("Cannot inspect proof file: {e}")))?;
    if !meta.file_type().is_file() {
        return Err(PoidhError::UnsafePath("Proof path must point to a regular file.".into()));
    }
    if meta.len() > MAX_PROOF_PREFLIGHT_BYTES as u64 {
        return Err(PoidhError::OversizedFile);
    }
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts
        .open(source_path)
        .map_err(|e| PoidhError::UnsafePath(format!("Cannot read proof file: {e}")))?;
    let opened_meta = file
        .metadata()
        .map_err(|e| PoidhError::UnsafePath(format!("Cannot inspect proof file: {e}")))?;
    if !opened_meta.file_type().is_file() {
        return Err(PoidhError::UnsafePath("Proof path must point to a regular file.".into()));
    }
    if opened_meta.len() > MAX_PROOF_PREFLIGHT_BYTES as u64 {
        return Err(PoidhError::OversizedFile);
    }
    let mut buf = Vec::with_capacity((opened_meta.len() as usize).min(1024 * 1024));
    file.by_ref()
        .take((MAX_PROOF_PREFLIGHT_BYTES as u64) + 1)
        .read_to_end(&mut buf)
        .map_err(|e| PoidhError::UnsafePath(format!("Failed reading proof file: {e}")))?;
    if buf.len() > MAX_PROOF_PREFLIGHT_BYTES {
        return Err(PoidhError::OversizedFile);
    }
    let file_name = source_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("proof")
        .to_string();
    let mime = infer_mime(&file_name);
    let (scrubbed, mut report) =
        preflight_proof_bytes(&buf, mime, &file_name, private_terms, private_corpus)?;
    if let Some(dest) = export_path {
        if !report.ready {
            return Err(PoidhError::Blocked(
                "Refused to export proof copy while disclosure blockers remain.".into(),
            ));
        }
        reject_symlink_path(dest).map_err(|e| PoidhError::UnsafePath(e.to_string()))?;
        if is_refused_secret_file(dest) {
            return Err(PoidhError::UnsafePath(
                "Refused export destination matching secret/key file naming.".into(),
            ));
        }
        write_owner_only_atomically(dest, &scrubbed)
            .map_err(|e| PoidhError::UnsafePath(format!("Failed saving scrubbed copy: {e}")))?;
        report.exported_path = Some(dest.display().to_string());
    }
    Ok(report)
}
