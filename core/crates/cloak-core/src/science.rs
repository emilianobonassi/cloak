//! Cohesive Bio Protocol & Molecule Labs core engine (Release Cut 1):
//! strict literature/evidence-only safety boundary, 5 isolated identities, Tor fail-closed gate,
//! compiled 10-entry contract manifest, honest non-ZK Molecule Labs & fail-closed envelope,
//! full-ancestor symlink + disclosure staging, crash-safe op journal (SM-1/SM-2/SM-3), and
//! 12 strictly typed `cloak_bio_*` / `cloak_mol_*` / `cloak_science_*` MCP tools.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use thiserror::Error;
use tiny_keccak::{Hasher, Keccak};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::remote_mcp::redact_remote_mcp_json_secrets;
use crate::security_profile::SecurityProfile;
use crate::spend_guard::SpendLedger;
use crate::storage;
use crate::taskmarket::{
    ArtifactLeakScan, MetadataScrubReport, read_safe_mcp_staging_bytes,
    scan_for_disclosure, scrub_deliverable_metadata, sha256_hex_bytes,
};
use crate::vault::is_valid_evm_address;

pub const MAX_REMOTE_SCIENCE_INLINE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_LOCAL_SCIENCE_STAGE_BYTES: usize = 32 * 1024 * 1024;
const MAX_STAGED_SCIENCE_UPLOADS: usize = 100;
pub const RIGHTS_INTERPRETATION_NOT_COMPUTED: &str = "Rights interpretation: Not computed by Cloak";
pub const MOLECULE_PRIVATE_ENCRYPTED_LABEL: &str =
    "Private · Encrypted locally · Key access: Contributors + Owner · Molecule key service involved";
pub const MOLECULE_PRIVATE_UNENCRYPTED_LABEL: &str =
    "Private label on server · Local encryption NOT verified (not zero-knowledge)";
pub const MOLECULE_LOCAL_CONFIDENTIAL_LABEL: &str = "Local confidential · Not uploaded";
pub const MOLECULE_PUBLIC_LABEL: &str = "Public · Plaintext visible to anyone";

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ScienceError {
    #[error("Blocked by scientific safety boundary: {0}")]
    ScientificSafetyBoundaryViolation(String),
    #[error("Blocked by network or privacy policy: {0}")]
    NetworkGateBlocked(String),
    #[error("Tor SOCKS5 proxy is required (no clearnet fallback): {0}")]
    TorRequired(String),
    #[error("Unverified or unknown contract failed closed: {0}")]
    UnverifiedContract(String),
    #[error("Legal authority cannot be delegated to agents: {0}")]
    LegalNonDelegable(String),
    #[error("Human approval required for exact immutable payload: {0}")]
    ApprovalRequired(String),
    #[error("Remote agent cannot access host filesystem paths: {0}")]
    RemoteHostPathForbidden(String),
    #[error("Symlink or unsafe path rejected: {0}")]
    UnsafePath(String),
    #[error("Disclosure firewall blocked staging: {0}")]
    DisclosureBlocked(String),
    #[error("Upstream encryption specification required: {0}")]
    UpstreamCryptoSpecRequired(String),
    #[error("Payment binding mismatch: {0}")]
    PaymentBindingMismatch(String),
    #[error("Operation journal persistence failed: {0}")]
    JournalPersistence(String),
    #[error("Invalid state or request: {0}")]
    InvalidState(String),
}

impl ScienceError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ScientificSafetyBoundaryViolation(_) => "scientific_safety_boundary_violation",
            Self::NetworkGateBlocked(_) => "network_gate_blocked",
            Self::TorRequired(_) => "tor_required",
            Self::UnverifiedContract(_) => "unverified_contract",
            Self::LegalNonDelegable(_) => "legal_non_delegable",
            Self::ApprovalRequired(_) => "approval_required",
            Self::RemoteHostPathForbidden(_) => "remote_host_path_forbidden",
            Self::UnsafePath(_) => "unsafe_path",
            Self::DisclosureBlocked(_) => "disclosure_blocked",
            Self::UpstreamCryptoSpecRequired(_) => "upstream_crypto_spec_required",
            Self::PaymentBindingMismatch(_) => "payment_binding_mismatch",
            Self::JournalPersistence(_) => "journal_persistence_failed",
            Self::InvalidState(_) => "invalid_state",
        }
    }

    pub const fn http_status(&self) -> u16 {
        match self {
            Self::UpstreamCryptoSpecRequired(_) => 501,
            Self::JournalPersistence(_) => 503,
            Self::PaymentBindingMismatch(_) | Self::InvalidState(_) => 400,
            _ => 403,
        }
    }
}

pub(crate) fn load_json_or_default<T: DeserializeOwned + Default>(path: &Path) -> T {
    fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub(crate) fn save_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), ScienceError> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| ScienceError::JournalPersistence(e.to_string()))?;
    storage::write_owner_only_atomically(path, &bytes).map_err(|e| ScienceError::JournalPersistence(e.to_string()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EvidenceState {
    Documented,
    SourceObserved,
    LiveVerified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractManifestEntry {
    pub protocol: &'static str,
    pub name: &'static str,
    pub chain_id: u64,
    pub address: &'static str,
    pub evidence_state: EvidenceState,
    pub write_supported: bool,
    pub note: &'static str,
}

const fn manifest(
    protocol: &'static str,
    name: &'static str,
    chain_id: u64,
    address: &'static str,
    evidence_state: EvidenceState,
    note: &'static str,
) -> ContractManifestEntry {
    ContractManifestEntry { protocol, name, chain_id, address, evidence_state, write_supported: false, note }
}

/// Hard-compiled contract manifest; runtime input or remote APIs can never widen this list.
pub const COMPILED_SCIENCE_CONTRACTS: &[ContractManifestEntry] = &[
    manifest("legacy-ipnft", "IP-NFT", 1, "0xcaD88677CA87a7815728C72D74B4ff4982d54Fc1", EvidenceState::Documented, "Official Molecule repo; read-only"),
    manifest("legacy-ipnft", "SignedMintAuthorizer", 1, "0xBc5FbB45A2bbB64d9B2EeBFa327284a35d5C5865", EvidenceState::Documented, "Official Molecule repo; read-only"),
    manifest("legacy-ipnft", "Tokenizer", 1, "0x58EB89C69CB389DBef0c130C6296ee271b82f436", EvidenceState::Documented, "Official Molecule repo; read-only"),
    manifest("legacy-ipnft", "Permissioner", 1, "0xC837E02982992B701A1B5e4E21fA01cEB0a628fA", EvidenceState::Documented, "Official Molecule repo; read-only"),
    manifest("legacy-ipnft", "Crowdsale", 1, "0xf0a8d23f38e9cbbe01c4ed37f23bd519b65bc6c2", EvidenceState::Documented, "Official Molecule repo; checksum pending"),
    manifest("base-labs", "OnChainLabFactory", 8453, "0xECdF4f05384056507485C90aeAb0a83268760D6E", EvidenceState::SourceObserved, "Observed Nov 12, 2026; read-only"),
    manifest("base-labs", "LabNFT", 8453, "0x9F96027eeAFb9ad5F2b5d7043B36Ee96B2EeBE92", EvidenceState::SourceObserved, "Observed Nov 12, 2026; read-only"),
    manifest("base-labs", "OclTokenizer", 8453, "0x62F532C3f563D974deEc103AAb8cC597f4f9c84E", EvidenceState::SourceObserved, "Observed Nov 12, 2026; read-only"),
    manifest("base-usdc", "USDC", 8453, "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913", EvidenceState::LiveVerified, "Canonical Base USDC (read-only)"),
    manifest("bios-x402", "x402GatewayPayee", 8453, "0xb016Eb733479874b67c6BeC2470e86a64b33AD76", EvidenceState::SourceObserved, "Observed Nov 12, 2026; pending BIOS pin"),
];

pub fn to_eip55_checksum(address: &str) -> Option<String> {
    let hex_part = address.trim().strip_prefix("0x").or_else(|| address.trim().strip_prefix("0X"))?;
    if hex_part.len() != 40 || !hex_part.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let lower = hex_part.to_ascii_lowercase();
    let mut hasher = Keccak::v256();
    let mut hash = [0u8; 32];
    hasher.update(lower.as_bytes());
    hasher.finalize(&mut hash);
    let mut out = String::with_capacity(42);
    out.push_str("0x");
    for (ch, h) in lower.chars().zip(hex::encode(hash).chars()) {
        out.push(if ch.is_ascii_alphabetic() && h >= '8' { ch.to_ascii_uppercase() } else { ch });
    }
    Some(out)
}

pub fn verify_manifest_contract(chain_id: u64, address: &str, require_write: bool) -> Result<&'static ContractManifestEntry, ScienceError> {
    let trimmed = address.trim();
    if !is_valid_evm_address(trimmed) {
        return Err(ScienceError::UnverifiedContract(format!("invalid EVM address '{trimmed}'")));
    }
    let entry = COMPILED_SCIENCE_CONTRACTS
        .iter()
        .find(|c| c.chain_id == chain_id && c.address.eq_ignore_ascii_case(trimmed))
        .ok_or_else(|| ScienceError::UnverifiedContract(format!("unknown contract {trimmed} on chain {chain_id}")))?;
    if require_write && (!entry.write_supported || entry.evidence_state != EvidenceState::LiveVerified) {
        return Err(ScienceError::UnverifiedContract(format!(
            "contract {} ({}) is {:?} (read-only); writes blocked until LiveVerified",
            entry.name, entry.address, entry.evidence_state
        )));
    }
    Ok(entry)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScienceIdentityKind {
    CloakUser,
    BioServiceIdentity,
    MoleculeApiCredential,
    MoleculeAgentContributor,
    CloakWallet,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScienceIdentityStatus {
    pub kind: ScienceIdentityKind,
    pub label: String,
    pub configured: bool,
    pub isolated: bool,
    pub agent_accessible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SciencePrivacyProfile {
    #[default]
    LocalOnly,
    ResearchNetwork,
    Publish,
    Financial,
    Legal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScienceRuntimeConfig {
    pub privacy_profile: SciencePrivacyProfile,
    pub security_profile: SecurityProfile,
    #[serde(default)]
    pub offline_session_enforced: bool,
    #[serde(default)]
    pub require_tor: bool,
    #[serde(default)]
    pub allow_anon_public_reads: bool,
    pub tor_socks_port: Option<u16>,
    pub tor_socks_unix_path: Option<String>,
    #[serde(default)]
    pub private_terms: Vec<String>,
}

impl Default for ScienceRuntimeConfig {
    fn default() -> Self {
        Self {
            privacy_profile: SciencePrivacyProfile::LocalOnly,
            security_profile: SecurityProfile::LocalOnly,
            offline_session_enforced: false,
            require_tor: false,
            allow_anon_public_reads: false,
            tor_socks_port: None,
            tor_socks_unix_path: None,
            private_terms: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScienceNetworkGate {
    pub allowed: bool,
    pub via_tor: bool,
    pub reason: Option<String>,
}

impl ScienceNetworkGate {
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate(
        security_profile: SecurityProfile,
        offline_session_enforced: bool,
        privacy_profile: SciencePrivacyProfile,
        require_tor: bool,
        tor_socks_port: Option<u16>,
        tor_socks_unix_path: Option<&str>,
        allow_anon_public_reads: bool,
    ) -> Self {
        let block = |msg: &str| Self { allowed: false, via_tor: false, reason: Some(msg.into()) };
        if offline_session_enforced {
            return block("Strict Offline Session is active — zero Bio/Molecule outbound traffic allowed.");
        }
        if privacy_profile == SciencePrivacyProfile::LocalOnly || security_profile == SecurityProfile::LocalOnly {
            return block("Local-only mode active — zero Bio/Molecule outbound traffic allowed.");
        }
        let has_tor = matches!(tor_socks_port, Some(p) if p > 0)
            || tor_socks_unix_path.map(str::trim).is_some_and(|p| !p.is_empty() && Path::new(p).exists());
        match security_profile {
            SecurityProfile::LocalOnly => unreachable!(),
            SecurityProfile::AnonCloud => {
                if !allow_anon_public_reads || privacy_profile != SciencePrivacyProfile::ResearchNetwork {
                    return block("Anon only blocks Bio/Molecule unless Tor-routed public reads are opted in.");
                }
                if !has_tor {
                    return block("Anon only requires active Tor SOCKS5 — failing closed with zero clearnet fallback.");
                }
                Self { allowed: true, via_tor: true, reason: None }
            }
            SecurityProfile::PrivateCloud => {
                if require_tor && !has_tor {
                    return block("Tor routing is required for Bio/Molecule but no active Tor SOCKS5 proxy was found.");
                }
                Self { allowed: true, via_tor: require_tor, reason: None }
            }
        }
    }

    pub fn ensure_allowed(&self) -> Result<(), ScienceError> {
        if self.allowed {
            return Ok(());
        }
        let msg = self.reason.clone().unwrap_or_else(|| "Outbound network blocked.".into());
        if msg.to_ascii_lowercase().contains("tor") {
            Err(ScienceError::TorRequired(msg))
        } else {
            Err(ScienceError::NetworkGateBlocked(msg))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScienceOpKind {
    BiosLiteratureResearch,
    MoleculeStageUpload,
    MoleculeRoleChange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScienceOpPhase {
    Prepared,
    Approved,
    ChallengeRequested,
    PaymentSigned,
    Dispatched,
    Reconciling,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScienceOutcomeTrack {
    #[default]
    NotStarted,
    Confirmed,
    Uncertain,
    Failed,
    NotApplicable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SciencePaymentBinding {
    pub protocol: String,
    pub chain_id: u64,
    pub asset: String,
    pub atomic_amount: String,
    pub payee: String,
    pub request_digest: String,
    pub max_cost_micro_usd: u64,
    pub expires_at: DateTime<Utc>,
}

impl SciencePaymentBinding {
    #[allow(clippy::too_many_arguments)]
    pub fn verify_against_challenge(
        &self,
        protocol: &str,
        chain_id: u64,
        asset: &str,
        atomic_amount: &str,
        payee: &str,
        request_digest: &str,
        now: DateTime<Utc>,
    ) -> Result<(), ScienceError> {
        for (ok, msg) in [
            (now < self.expires_at, "payment approval expired"),
            (self.protocol.eq_ignore_ascii_case(protocol.trim()), "protocol mismatch"),
            (self.chain_id == chain_id, "chain mismatch"),
            (self.asset.eq_ignore_ascii_case(asset.trim()), "asset mismatch"),
            (self.atomic_amount == atomic_amount.trim(), "atomic amount mismatch"),
            (self.payee.eq_ignore_ascii_case(payee.trim()), "payee mismatch"),
            (self.request_digest.eq_ignore_ascii_case(request_digest.trim()), "request digest mismatch"),
        ] {
            if !ok {
                return Err(ScienceError::PaymentBindingMismatch(msg.into()));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScienceOperation {
    pub op_id: Uuid,
    pub kind: ScienceOpKind,
    pub phase: ScienceOpPhase,
    pub privacy_profile: SciencePrivacyProfile,
    pub actor_identity: ScienceIdentityKind,
    pub idempotency_key: String,
    pub payload_sha256: String,
    pub summary: String,
    pub exact_effect: String,
    pub approved_by_human: bool,
    pub payment_binding: Option<SciencePaymentBinding>,
    pub spend_reservation_id: Option<Uuid>,
    pub payment_outcome: ScienceOutcomeTrack,
    pub action_outcome: ScienceOutcomeTrack,
    pub tx_hash: Option<String>,
    pub last_error: Option<String>,
    pub updated_at: DateTime<Utc>,
}

impl ScienceOperation {
    #[allow(clippy::too_many_arguments)]
    pub fn new_prepared(
        kind: ScienceOpKind,
        privacy_profile: SciencePrivacyProfile,
        actor_identity: ScienceIdentityKind,
        idempotency_key: String,
        payload_sha256: String,
        summary: String,
        exact_effect: String,
        payment_binding: Option<SciencePaymentBinding>,
    ) -> Self {
        Self {
            op_id: Uuid::new_v4(),
            kind,
            phase: ScienceOpPhase::Prepared,
            privacy_profile,
            actor_identity,
            idempotency_key,
            payload_sha256,
            summary,
            exact_effect,
            approved_by_human: false,
            payment_outcome: if payment_binding.is_some() { ScienceOutcomeTrack::NotStarted } else { ScienceOutcomeTrack::NotApplicable },
            payment_binding,
            spend_reservation_id: None,
            action_outcome: ScienceOutcomeTrack::NotStarted,
            tx_hash: None,
            last_error: None,
            updated_at: Utc::now(),
        }
    }
}

pub struct ScienceOpJournal {
    path: PathBuf,
    ops: Vec<ScienceOperation>,
}

impl ScienceOpJournal {
    pub fn open(data_dir: &Path) -> Result<Self, ScienceError> {
        let path = data_dir.join("science").join("ops-journal.json");
        let mut ops: Vec<ScienceOperation> = match fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| ScienceError::JournalPersistence(e.to_string()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(ScienceError::JournalPersistence(e.to_string())),
        };
        let now = Utc::now();
        let mut changed = false;
        for op in &mut ops {
            match op.phase {
                ScienceOpPhase::PaymentSigned | ScienceOpPhase::Dispatched => {
                    op.phase = ScienceOpPhase::Reconciling;
                    op.payment_outcome = ScienceOutcomeTrack::Uncertain;
                    op.action_outcome = ScienceOutcomeTrack::Uncertain;
                    op.last_error = Some("Interrupted in flight; reconciling before retry.".into());
                    op.updated_at = now;
                    changed = true;
                }
                ScienceOpPhase::ChallengeRequested => {
                    op.phase = if op.spend_reservation_id.is_some() {
                        op.payment_outcome = ScienceOutcomeTrack::Uncertain;
                        ScienceOpPhase::Reconciling
                    } else {
                        op.last_error = Some("Interrupted before signing; safe to cancel.".into());
                        ScienceOpPhase::Failed
                    };
                    op.updated_at = now;
                    changed = true;
                }
                _ => {}
            }
        }
        let journal = Self { path, ops };
        if changed {
            save_json_atomic(&journal.path, &journal.ops)?;
        }
        Ok(journal)
    }

    pub fn list(&self) -> &[ScienceOperation] {
        &self.ops
    }

    pub fn get(&self, op_id: Uuid) -> Option<&ScienceOperation> {
        self.ops.iter().find(|o| o.op_id == op_id)
    }

    fn require_op(&self, op_id: Uuid) -> Result<ScienceOperation, ScienceError> {
        self.get(op_id).cloned().ok_or_else(|| ScienceError::InvalidState(format!("op {op_id} not found")))
    }

    pub fn upsert(&mut self, op: ScienceOperation) -> Result<ScienceOperation, ScienceError> {
        let path = self.path.clone();
        let (merged, saved) = storage::with_file_lock::<(Vec<ScienceOperation>, ScienceOperation), std::io::Error>(
            &path,
            || {
                let mut cur: Vec<ScienceOperation> = load_json_or_default(&path);
                if let Some(slot) = cur.iter_mut().find(|x| x.op_id == op.op_id) {
                    *slot = op.clone();
                } else if let Some(existing) = cur.iter().find(|x| {
                    x.idempotency_key == op.idempotency_key
                        && !matches!(x.phase, ScienceOpPhase::Failed | ScienceOpPhase::Cancelled)
                }) {
                    return Ok((cur.clone(), existing.clone()));
                } else {
                    cur.insert(0, op.clone());
                }
                let bytes = serde_json::to_vec_pretty(&cur).map_err(std::io::Error::other)?;
                storage::write_owner_only_atomically(&path, &bytes)?;
                Ok((cur, op.clone()))
            },
        )
        .map_err(|e| ScienceError::JournalPersistence(e.to_string()))?;
        self.ops = merged;
        Ok(saved)
    }

    pub fn approve_op(&mut self, op_id: Uuid, expected_sha: &str, human_ok: bool, via_agent: bool) -> Result<ScienceOperation, ScienceError> {
        let mut op = self.require_op(op_id)?;
        if via_agent || !human_ok {
            return Err(ScienceError::ApprovalRequired("Human review of exact immutable payload is required.".into()));
        }
        if op.privacy_profile == SciencePrivacyProfile::Legal {
            return Err(ScienceError::LegalNonDelegable("Legal acts require human browser handoff.".into()));
        }
        if op.phase != ScienceOpPhase::Prepared {
            return Err(ScienceError::InvalidState(format!("cannot approve op in phase {:?}", op.phase)));
        }
        if !op.payload_sha256.eq_ignore_ascii_case(expected_sha.trim()) {
            return Err(ScienceError::ApprovalRequired("Staged payload hash changed; re-review first.".into()));
        }
        op.approved_by_human = true;
        op.phase = ScienceOpPhase::Approved;
        op.updated_at = Utc::now();
        self.upsert(op)
    }

    pub fn cancel_op(&mut self, op_id: Uuid, spend_ledger: Option<&mut SpendLedger>) -> Result<ScienceOperation, ScienceError> {
        let mut op = self.require_op(op_id)?;
        if matches!(op.phase, ScienceOpPhase::Completed | ScienceOpPhase::Failed | ScienceOpPhase::Cancelled) {
            return Ok(op);
        }
        if matches!(op.phase, ScienceOpPhase::PaymentSigned | ScienceOpPhase::Dispatched) {
            return Err(ScienceError::InvalidState("cannot cancel in-flight operation; reconcile first".into()));
        }
        if let (Some(res_id), Some(ledger)) = (op.spend_reservation_id, spend_ledger) {
            let _ = ledger.reconcile_reservation(res_id, None, None, None, true);
        }
        op.phase = ScienceOpPhase::Cancelled;
        op.action_outcome = ScienceOutcomeTrack::Failed;
        op.updated_at = Utc::now();
        self.upsert(op)
    }

    pub fn reconcile_op(
        &mut self,
        op_id: Uuid,
        remote_completed: Option<bool>,
        tx_hash: Option<String>,
        via_mcp: bool,
        spend_ledger: Option<&mut SpendLedger>,
    ) -> Result<ScienceOperation, ScienceError> {
        let mut op = self.require_op(op_id)?;
        if op.phase == ScienceOpPhase::Prepared {
            return Err(ScienceError::ApprovalRequired("cannot reconcile unapproved Prepared op".into()));
        }
        if via_mcp
            && !matches!(op.phase, ScienceOpPhase::ChallengeRequested | ScienceOpPhase::PaymentSigned | ScienceOpPhase::Dispatched | ScienceOpPhase::Reconciling)
        {
            return Err(ScienceError::ApprovalRequired(format!("cannot reconcile op in {:?} via MCP", op.phase)));
        }
        if matches!(op.phase, ScienceOpPhase::Completed | ScienceOpPhase::Failed | ScienceOpPhase::Cancelled) {
            return Ok(op);
        }
        let pay_track = |t| if op.payment_binding.is_some() { t } else { ScienceOutcomeTrack::NotApplicable };
        match remote_completed {
            Some(true) => {
                if let (Some(res_id), Some(ledger)) = (op.spend_reservation_id, spend_ledger) {
                    let amt = op.payment_binding.as_ref().map(|b| b.max_cost_micro_usd);
                    let _ = ledger.reconcile_reservation(res_id, amt, None, tx_hash.clone(), false);
                }
                op.phase = ScienceOpPhase::Completed;
                op.payment_outcome = pay_track(ScienceOutcomeTrack::Confirmed);
                op.action_outcome = ScienceOutcomeTrack::Confirmed;
                op.tx_hash = tx_hash.or(op.tx_hash);
                op.last_error = None;
            }
            Some(false) => {
                if let (Some(res_id), Some(ledger)) = (op.spend_reservation_id, spend_ledger) {
                    let _ = ledger.reconcile_reservation(res_id, None, None, None, true);
                }
                op.phase = ScienceOpPhase::Failed;
                op.payment_outcome = pay_track(ScienceOutcomeTrack::Failed);
                op.action_outcome = ScienceOutcomeTrack::Failed;
            }
            None => {
                op.phase = ScienceOpPhase::Reconciling;
                op.payment_outcome = pay_track(ScienceOutcomeTrack::Uncertain);
                op.action_outcome = ScienceOutcomeTrack::Uncertain;
            }
        }
        op.updated_at = Utc::now();
        self.upsert(op)
    }
}

/// Rejects `..` traversal and ANY symlink across every ancestor component and leaf
/// (allowing only macOS root OS-owned `/var` -> `private/var` and `/tmp` -> `private/tmp`).
pub fn reject_any_symlink_in_path(path: &Path) -> Result<(), ScienceError> {
    if path.as_os_str().is_empty() {
        return Err(ScienceError::UnsafePath("empty file path".into()));
    }
    let mut acc = PathBuf::new();
    for comp in path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(ScienceError::UnsafePath(format!("parent traversal '..' rejected in {}", path.display())));
        }
        acc.push(comp.as_os_str());
        if matches!(comp, Component::Normal(_)) {
            let meta = fs::symlink_metadata(&acc)
                .map_err(|e| ScienceError::UnsafePath(format!("cannot inspect {}: {e}", acc.display())))?;
            if meta.file_type().is_symlink() {
                #[cfg(target_os = "macos")]
                if matches!(acc.to_str(), Some("/var") | Some("/tmp"))
                    && fs::read_link(&acc).ok().as_deref().and_then(Path::to_str).is_some_and(|t| t == "private/var" || t == "private/tmp")
                {
                    continue;
                }
                return Err(ScienceError::UnsafePath(format!("symlink rejected at {}", acc.display())));
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisclosurePreview {
    pub destination: String,
    pub privacy_profile: SciencePrivacyProfile,
    pub payload_sha256: String,
    pub byte_len: usize,
    pub exact_preview: String,
    pub leak_scan: ArtifactLeakScan,
    pub metadata_scrubbed: Option<MetadataScrubReport>,
    pub reversible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedSciencePayload {
    pub stage_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lab_id: Option<String>,
    pub file_name: String,
    pub staged_path: PathBuf,
    pub size_bytes: usize,
    pub frozen_sha256: String,
    pub disclosure: DisclosurePreview,
    pub ready_for_review: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn stage_science_payload(
    data_dir: &Path,
    destination: &str,
    privacy_profile: SciencePrivacyProfile,
    source_path: Option<&Path>,
    inline_bytes: Option<&[u8]>,
    file_name: &str,
    mime_type: &str,
    is_remote: bool,
    private_terms: &[String],
    private_corpus: &[(String, String)],
    reversible: bool,
) -> Result<StagedSciencePayload, ScienceError> {
    if is_remote && source_path.is_some() {
        return Err(ScienceError::RemoteHostPathForbidden("Remote MCP leases cannot pass host sourcePath; use inlineContent.".into()));
    }
    let raw = match (source_path, inline_bytes) {
        (Some(path), None) => {
            reject_any_symlink_in_path(path)?;
            let (_safe, bytes) = read_safe_mcp_staging_bytes(data_dir, path, MAX_LOCAL_SCIENCE_STAGE_BYTES, false)
                .map_err(|e| match e {
                    crate::taskmarket::TaskmarketError::AuthorizationDenied(m) => ScienceError::UnsafePath(m),
                    other => ScienceError::InvalidState(other.to_string()),
                })?;
            bytes
        }
        (None, Some(bytes)) => {
            if bytes.len() > MAX_REMOTE_SCIENCE_INLINE_BYTES {
                return Err(ScienceError::InvalidState(format!("inline payload exceeds {MAX_REMOTE_SCIENCE_INLINE_BYTES} byte cap")));
            }
            bytes.to_vec()
        }
        _ => return Err(ScienceError::InvalidState("provide sourcePath or inlineContent".into())),
    };
    let (clean, scrub_report) = scrub_deliverable_metadata(&raw, mime_type, file_name);
    let leak_scan = scan_for_disclosure(&clean, private_terms, private_corpus);
    let frozen_sha256 = sha256_hex_bytes(&clean);
    let stage_id = Uuid::new_v4().to_string();
    let safe_name: String = file_name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect();
    let staged_path = data_dir.join("science").join("staging").join(format!("{stage_id}-{safe_name}"));
    storage::write_owner_only_atomically(&staged_path, &clean).map_err(|e| ScienceError::JournalPersistence(e.to_string()))?;
    let exact_preview = String::from_utf8(clean.iter().copied().take(4_000).collect())
        .unwrap_or_else(|_| format!("<binary {} bytes · sha256:{frozen_sha256}>", clean.len()));
    Ok(StagedSciencePayload {
        stage_id,
        lab_id: None,
        file_name: file_name.into(),
        staged_path,
        size_bytes: clean.len(),
        frozen_sha256: frozen_sha256.clone(),
        ready_for_review: leak_scan.secret_count == 0 && leak_scan.private_term_hits.is_empty() && leak_scan.corpus_overlap_hits.is_empty(),
        disclosure: DisclosurePreview {
            destination: destination.into(),
            privacy_profile,
            payload_sha256: frozen_sha256,
            byte_len: clean.len(),
            exact_preview,
            leak_scan,
            metadata_scrubbed: Some(scrub_report),
            reversible,
        },
    })
}

// --- Bio Literature Safety Boundary & OpenLabs Read-Only Discovery ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BiosResearchMode {
    LiteratureEvidenceOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LiteratureQueryKind {
    Papers,
    Patents,
    ClinicalTrials,
    PublicDatabase,
    EvidenceSynthesis,
}

impl LiteratureQueryKind {
    pub fn parse(raw: &str) -> Result<Self, ScienceError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "papers" | "literature" => Ok(Self::Papers),
            "patents" => Ok(Self::Patents),
            "clinicaltrials" | "clinical_trials" | "trials" => Ok(Self::ClinicalTrials),
            "publicdatabase" | "public_database" => Ok(Self::PublicDatabase),
            "evidencesynthesis" | "evidence_synthesis" | "synthesis" => Ok(Self::EvidenceSynthesis),
            other => Err(ScienceError::ScientificSafetyBoundaryViolation(format!(
                "unsupported BIOS queryKind '{other}'; literature/evidence only"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BioResearchRequest {
    pub question: String,
    pub query_kind: String,
    #[serde(default)]
    pub raw_capability_override: Option<String>,
}

const DISALLOWED_BIO_CAPABILITIES: &[&str] = &[
    "binder design", "design_binder", "protein design", "de novo protein",
    "sequence optimization", "optimize_sequence", "wet-lab", "wet lab", "wetlab",
    "protocol execution", "synthesis order", "dna synthesis", "rna synthesis",
    "pathogen", "virulence", "gain of function", "run_bios_tool", "execute_contract", "bio-design",
];

pub fn validate_scientific_safety_request(req: &BioResearchRequest) -> Result<LiteratureQueryKind, ScienceError> {
    if let Some(ref raw) = req.raw_capability_override
        && !raw.trim().is_empty()
    {
        return Err(ScienceError::ScientificSafetyBoundaryViolation(format!(
            "generic BIOS tool/capability override '{raw}' is permanently forbidden"
        )));
    }
    let kind = LiteratureQueryKind::parse(&req.query_kind)?;
    let q = req.question.trim();
    if q.is_empty() {
        return Err(ScienceError::InvalidState("research question is required".into()));
    }
    let low = q.to_ascii_lowercase();
    for term in DISALLOWED_BIO_CAPABILITIES {
        if low.contains(term) {
            return Err(ScienceError::ScientificSafetyBoundaryViolation(format!(
                "blocked by strict literature-only safety boundary (matched '{term}')"
            )));
        }
    }
    Ok(kind)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenLabsProject {
    pub project_id: String,
    pub title: String,
    pub hypothesis_summary: String,
    pub evidence_state: EvidenceState,
    pub citation_count: u32,
    pub browser_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BiosResearchResult {
    pub research_id: String,
    pub mode: BiosResearchMode,
    pub query_kind: LiteratureQueryKind,
    pub question: String,
    pub synthesis_markdown: String,
    pub author_identity: String,
    pub peer_review_status: String,
    pub correctness_assessment: String,
    pub citations: Vec<String>,
}

pub fn build_research_disclosure_preview(req: &BioResearchRequest, private_terms: &[String]) -> Result<DisclosurePreview, ScienceError> {
    let kind = validate_scientific_safety_request(req)?;
    let exact = format!("mode=literatureEvidenceOnly\nqueryKind={kind:?}\nquestion={}", req.question.trim());
    let payload_sha256 = sha256_hex_bytes(exact.as_bytes());
    let byte_len = exact.len();
    let leak_scan = scan_for_disclosure(exact.as_bytes(), private_terms, &[]);
    Ok(DisclosurePreview {
        destination: "BIOS Literature Evidence API (Phase 2 — preview only in Release Cut 1)".into(),
        privacy_profile: SciencePrivacyProfile::ResearchNetwork,
        payload_sha256,
        byte_len,
        exact_preview: exact,
        leak_scan,
        metadata_scrubbed: None,
        reversible: false,
    })
}

pub trait BioAdapter: Send + Sync {
    fn fetch_openlabs(&self, query: &str) -> Result<Vec<OpenLabsProject>, ScienceError>;
}

pub struct CachedReadOnlyBioAdapter;

impl BioAdapter for CachedReadOnlyBioAdapter {
    fn fetch_openlabs(&self, query: &str) -> Result<Vec<OpenLabsProject>, ScienceError> {
        let q = query.trim().to_ascii_lowercase();
        Ok(baseline_openlabs_catalog()
            .into_iter()
            .filter(|p| q.is_empty() || p.title.to_ascii_lowercase().contains(&q) || p.hypothesis_summary.to_ascii_lowercase().contains(&q))
            .collect())
    }
}

pub fn baseline_openlabs_catalog() -> Vec<OpenLabsProject> {
    vec![
        OpenLabsProject {
            project_id: "ol-longevity-senolytics-2026".into(),
            title: "Comparative Senolytic Biomarker Meta-Analysis".into(),
            hypothesis_summary: "Systematic literature synthesis comparing phase-2 clinical trial biomarker endpoints across open cohorts.".into(),
            evidence_state: EvidenceState::Documented,
            citation_count: 14,
            browser_url: "https://openlabs.bio".into(),
        },
        OpenLabsProject {
            project_id: "ol-neuro-proteomics-index".into(),
            title: "Open Proteomics Reproducibility Index".into(),
            hypothesis_summary: "Bibliographic audit of open-access mass-spectrometry datasets and metadata provenance standards.".into(),
            evidence_state: EvidenceState::Documented,
            citation_count: 9,
            browser_url: "https://openlabs.bio".into(),
        },
    ]
}

// --- Molecule Labs Honest Non-ZK Data Room & Legal/Onchain Separation ---

pub trait MoleculeEnvelope: Send + Sync {
    fn scheme_id(&self) -> &'static str;
    fn is_upstream_verified(&self) -> bool;
    fn seal_for_lab(&self, plaintext: &[u8], lab_id: &str, recipients: &[String]) -> Result<Vec<u8>, ScienceError>;
    fn open_from_lab(&self, ciphertext: &[u8], credential_id: &str) -> Result<Zeroizing<Vec<u8>>, ScienceError>;
}

pub struct UnverifiedProtocolEnvelope;

impl MoleculeEnvelope for UnverifiedProtocolEnvelope {
    fn scheme_id(&self) -> &'static str {
        "unverified-molecule-envelope-pending-upstream-spec"
    }

    fn is_upstream_verified(&self) -> bool {
        false
    }

    fn seal_for_lab(&self, _: &[u8], _: &str, _: &[String]) -> Result<Vec<u8>, ScienceError> {
        Err(ScienceError::UpstreamCryptoSpecRequired(
            "Molecule Labs upstream envelope cipher & key-service spec not verified; refusing to invent encryption.".into(),
        ))
    }

    fn open_from_lab(&self, _: &[u8], _: &str) -> Result<Zeroizing<Vec<u8>>, ScienceError> {
        Err(ScienceError::UpstreamCryptoSpecRequired(
            "Molecule Labs upstream envelope decryption requires verified protocol specification.".into(),
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileVisibility {
    #[default]
    LocalConfidential,
    Public,
    PrivateEncryptedLocally,
}

impl FileVisibility {
    pub fn from_remote_metadata(remote_vis: Option<&str>, enc_verified: bool, scheme: Option<&str>) -> (Self, &'static str, bool) {
        match remote_vis.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("public") => (Self::Public, MOLECULE_PUBLIC_LABEL, false),
            Some("private") | Some("privateencryptedlocally") => {
                if enc_verified && scheme.is_some_and(|s| !s.trim().is_empty()) {
                    (Self::PrivateEncryptedLocally, MOLECULE_PRIVATE_ENCRYPTED_LABEL, true)
                } else {
                    (Self::LocalConfidential, MOLECULE_PRIVATE_UNENCRYPTED_LABEL, false)
                }
            }
            _ => (Self::LocalConfidential, MOLECULE_LOCAL_CONFIDENTIAL_LABEL, false),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MoleculeRole {
    Owner,
    Contributor,
    Viewer,
    AgentContributor,
}

impl MoleculeRole {
    pub fn parse_delegable_target(raw: &str) -> Result<Self, ScienceError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "contributor" => Ok(Self::Contributor),
            "viewer" => Ok(Self::Viewer),
            "agentcontributor" | "agent_contributor" => Ok(Self::AgentContributor),
            "owner" => Err(ScienceError::LegalNonDelegable("Lab ownership transfer is strictly non-delegable to agents.".into())),
            other => Err(ScienceError::InvalidState(format!("unknown Molecule role '{other}'"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoleculeLab {
    pub lab_id: String,
    pub name: String,
    pub category: String,
    pub summary: String,
    pub chain_id: u64,
    pub contract_address: String,
    pub evidence_state: EvidenceState,
    pub privacy_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabFileEntry {
    pub file_id: String,
    pub lab_id: String,
    pub path: String,
    pub version: u32,
    pub size_bytes: u64,
    pub content_sha256: String,
    pub visibility: FileVisibility,
    pub encrypted_locally: bool,
    pub is_zero_knowledge: bool,
    pub encryption_label: String,
    pub agent_contribution_badge: Option<String>,
}

pub fn baseline_molecule_labs() -> Vec<MoleculeLab> {
    vec![
        MoleculeLab {
            lab_id: "mol-local-draft-lab".into(),
            name: "Local Research Data Room (Draft)".into(),
            category: "localDraft".into(),
            summary: "Local confidential research bibliography and staged upload room (zero outbound in LocalOnly).".into(),
            chain_id: 8453,
            contract_address: "0xECdF4f05384056507485C90aeAb0a83268760D6E".into(),
            evidence_state: EvidenceState::SourceObserved,
            privacy_note: "Unknown files default to Local confidential. Private encrypted files involve Molecule's key service and are NOT zero-knowledge.".into(),
        },
        MoleculeLab {
            lab_id: "mol-watched-base-lab-01".into(),
            name: "Watched Public Base Lab (Observed)".into(),
            category: "watchedPublic".into(),
            summary: "Read-only observation of Base Labs contracts observed Nov 12, 2026 (uncorroborated registry).".into(),
            chain_id: 8453,
            contract_address: "0x9F96027eeAFb9ad5F2b5d7043B36Ee96B2EeBE92".into(),
            evidence_state: EvidenceState::SourceObserved,
            privacy_note: "Read-only contract observation until corroborated against an official Molecule deployment registry.".into(),
        },
    ]
}

pub fn baseline_lab_files(lab_id: &str) -> Vec<LabFileEntry> {
    let mk = |fid: &str, p: &str, sz: u64, sha: &str, vis: Option<&str>, badge: Option<&str>| {
        let (visibility, label, encrypted_locally) = FileVisibility::from_remote_metadata(vis, false, None);
        LabFileEntry {
            file_id: fid.into(),
            lab_id: lab_id.into(),
            path: p.into(),
            version: 1,
            size_bytes: sz,
            content_sha256: sha.into(),
            visibility,
            encrypted_locally,
            is_zero_knowledge: false,
            encryption_label: label.into(),
            agent_contribution_badge: badge.map(str::to_string),
        }
    };
    if lab_id == "mol-local-draft-lab" {
        return vec![
            mk("file-bib-001", "bibliography/senolytics-evidence-table.md", 1_420, "b1946ac92492d2347c6235b4d2611184b1946ac92492d2347c6235b4d2611184", None, Some("Agent Contribution · Literature Synthesis Agent")),
            mk("file-notes-002", "notes/unverified-private-example.md", 512, "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae", Some("private"), None),
        ];
    }
    vec![mk("file-pub-001", "README.md", 256, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", Some("public"), None)]
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScienceWorkspaceSnapshot {
    pub network_gate: ScienceNetworkGate,
    pub bios_mode: BiosResearchMode,
    pub envelope_verified: bool,
    pub rights_interpretation: &'static str,
    pub computes_patent_ownership_pct: bool,
    pub identities: Vec<ScienceIdentityStatus>,
    pub openlabs: Vec<OpenLabsProject>,
    pub cached_research: Vec<BiosResearchResult>,
    pub labs: Vec<MoleculeLab>,
    pub contracts: Vec<ContractManifestEntry>,
    pub operations: Vec<ScienceOperation>,
}

pub struct ScienceController {
    data_dir: PathBuf,
    pub config: ScienceRuntimeConfig,
    adapter: Arc<dyn BioAdapter>,
}

impl ScienceController {
    pub fn open(data_dir: &Path) -> Result<Self, ScienceError> {
        let config = load_json_or_default(&data_dir.join("science").join("config.json"));
        Ok(Self { data_dir: data_dir.to_path_buf(), config, adapter: Arc::new(CachedReadOnlyBioAdapter) })
    }

    pub fn with_adapter(mut self, adapter: Arc<dyn BioAdapter>) -> Self {
        self.adapter = adapter;
        self
    }

    pub fn sync_runtime_gate(&mut self, sp: SecurityProfile, offline: bool, port: Option<u16>, unix: Option<String>) {
        self.config.security_profile = sp;
        self.config.offline_session_enforced = offline;
        self.config.tor_socks_port = port;
        self.config.tor_socks_unix_path = unix;
    }

    pub fn network_gate(&self) -> ScienceNetworkGate {
        ScienceNetworkGate::evaluate(
            self.config.security_profile,
            self.config.offline_session_enforced,
            self.config.privacy_profile,
            self.config.require_tor,
            self.config.tor_socks_port,
            self.config.tor_socks_unix_path.as_deref(),
            self.config.allow_anon_public_reads,
        )
    }

    pub fn save_config(&self) -> Result<(), ScienceError> {
        save_json_atomic(&self.data_dir.join("science").join("config.json"), &self.config)
    }

    pub fn identities(&self) -> Vec<ScienceIdentityStatus> {
        let has = |f: &str| self.data_dir.join("science").join(f).is_file();
        [
            (ScienceIdentityKind::CloakUser, "Cloak User (Touch ID / GUI)", true),
            (ScienceIdentityKind::BioServiceIdentity, "Bio Service Identity", has("bio-service.seal")),
            (ScienceIdentityKind::MoleculeApiCredential, "Molecule Owner API", has("molecule-api.seal")),
            (ScienceIdentityKind::MoleculeAgentContributor, "Molecule Agent Contributor", has("molecule-agent-contributor.seal")),
            (ScienceIdentityKind::CloakWallet, "Dedicated Bio Wallet", has("bio-wallet.seal")),
        ]
        .into_iter()
        .map(|(kind, label, configured)| ScienceIdentityStatus {
            kind,
            label: label.into(),
            configured,
            isolated: true,
            agent_accessible: false,
        })
        .collect()
    }

    pub fn snapshot(&self) -> Result<ScienceWorkspaceSnapshot, ScienceError> {
        Ok(ScienceWorkspaceSnapshot {
            network_gate: self.network_gate(),
            bios_mode: BiosResearchMode::LiteratureEvidenceOnly,
            envelope_verified: UnverifiedProtocolEnvelope.is_upstream_verified(),
            rights_interpretation: RIGHTS_INTERPRETATION_NOT_COMPUTED,
            computes_patent_ownership_pct: false,
            identities: self.identities(),
            openlabs: baseline_openlabs_catalog(),
            cached_research: self.load_research_cache(),
            labs: baseline_molecule_labs(),
            contracts: COMPILED_SCIENCE_CONTRACTS.to_vec(),
            operations: ScienceOpJournal::open(&self.data_dir)?.list().to_vec(),
        })
    }

    pub fn search_research(&self, query: &str, limit: usize) -> Result<Vec<OpenLabsProject>, ScienceError> {
        let mut items = if self.network_gate().allowed {
            self.adapter.fetch_openlabs(query)?
        } else {
            CachedReadOnlyBioAdapter.fetch_openlabs(query)?
        };
        items.truncate(limit.clamp(1, 50));
        Ok(items)
    }

    pub fn get_project(&self, project_id: &str) -> Result<OpenLabsProject, ScienceError> {
        self.search_research("", 50)?
            .into_iter()
            .find(|p| p.project_id == project_id)
            .ok_or_else(|| ScienceError::InvalidState(format!("OpenLabs project '{project_id}' not found")))
    }

    pub fn preview_literature_research(&self, req: &BioResearchRequest) -> Result<Value, ScienceError> {
        let preview = build_research_disclosure_preview(req, &self.config.private_terms)?;
        self.network_gate().ensure_allowed()?;
        Ok(json!({
            "phase": "releaseCut1ReadOnlyDisclosurePreview",
            "mode": BiosResearchMode::LiteratureEvidenceOnly,
            "disclosurePreview": preview,
            "remoteExecutionAllowed": false,
            "note": "Exact outgoing query previewed. Release Cut 1 is read-only; live BIOS dispatch activates after endpoint pinning."
        }))
    }

    pub fn get_research_result(&self, research_id: &str) -> Result<BiosResearchResult, ScienceError> {
        self.load_research_cache()
            .into_iter()
            .find(|r| r.research_id == research_id)
            .ok_or_else(|| ScienceError::InvalidState(format!("research result '{research_id}' not found")))
    }

    pub fn get_lab(&self, lab_id: &str) -> Result<MoleculeLab, ScienceError> {
        baseline_molecule_labs()
            .into_iter()
            .find(|l| l.lab_id == lab_id)
            .ok_or_else(|| ScienceError::InvalidState(format!("Molecule Lab '{lab_id}' not found")))
    }

    pub fn list_files(&self, lab_id: &str) -> Result<Vec<LabFileEntry>, ScienceError> {
        let _ = self.get_lab(lab_id)?;
        Ok(baseline_lab_files(lab_id))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stage_upload(
        &self,
        lab_id: &str,
        file_name: &str,
        mime_type: &str,
        source_path: Option<&Path>,
        inline_bytes: Option<&[u8]>,
        is_remote: bool,
        private_corpus: &[(String, String)],
    ) -> Result<StagedSciencePayload, ScienceError> {
        let _ = self.get_lab(lab_id)?;
        let mut staged = stage_science_payload(
            &self.data_dir, &format!("Molecule Lab {lab_id}"), SciencePrivacyProfile::Publish,
            source_path, inline_bytes, file_name, mime_type, is_remote, &self.config.private_terms, private_corpus, false,
        )?;
        staged.lab_id = Some(lab_id.to_string());
        let path = self.data_dir.join("science").join("staged-uploads.json");
        let mut all: Vec<StagedSciencePayload> = load_json_or_default(&path);
        all.insert(0, staged.clone());
        all.truncate(MAX_STAGED_SCIENCE_UPLOADS);
        save_json_atomic(&path, &all)?;
        Ok(staged)
    }

    pub fn propose_upload(&self, lab_id: &str, stage_id: &str, visibility: &str) -> Result<ScienceOperation, ScienceError> {
        let _ = self.get_lab(lab_id)?;
        let all: Vec<StagedSciencePayload> = load_json_or_default(&self.data_dir.join("science").join("staged-uploads.json"));
        let staged = all.into_iter().find(|s| s.stage_id == stage_id)
            .ok_or_else(|| ScienceError::InvalidState(format!("staged upload '{stage_id}' not found")))?;
        if let Some(staged_lab) = staged.lab_id.as_deref()
            && staged_lab != lab_id
        {
            return Err(ScienceError::InvalidState(format!("staged upload '{stage_id}' belongs to lab '{staged_lab}', not '{lab_id}'")));
        }
        if !staged.ready_for_review {
            return Err(ScienceError::DisclosureBlocked("Staged Lab artifact blocked by PrivacyShield.".into()));
        }
        if visibility.eq_ignore_ascii_case("privateEncryptedLocally") && !UnverifiedProtocolEnvelope.is_upstream_verified() {
            return Err(ScienceError::UpstreamCryptoSpecRequired(
                "Cannot publish PrivateEncryptedLocally until upstream MoleculeEnvelope spec is verified.".into(),
            ));
        }
        let op = ScienceOperation::new_prepared(
            ScienceOpKind::MoleculeStageUpload,
            SciencePrivacyProfile::Publish,
            ScienceIdentityKind::MoleculeAgentContributor,
            format!("mol-upload-{stage_id}"),
            staged.frozen_sha256.clone(),
            format!("Molecule upload · {} -> {} ({visibility})", staged.file_name, lab_id),
            format!("Publish {} (sha256:{}) to Lab {lab_id} ({visibility})", staged.file_name, staged.frozen_sha256),
            None,
        );
        ScienceOpJournal::open(&self.data_dir)?.upsert(op)
    }

    pub fn propose_role_change(&self, lab_id: &str, member_id: &str, role: &str) -> Result<ScienceOperation, ScienceError> {
        let _ = self.get_lab(lab_id)?;
        let target = MoleculeRole::parse_delegable_target(role)?;
        let op = ScienceOperation::new_prepared(
            ScienceOpKind::MoleculeRoleChange,
            SciencePrivacyProfile::Publish,
            ScienceIdentityKind::MoleculeApiCredential,
            format!("mol-role-{}", Uuid::new_v4()),
            sha256_hex_bytes(format!("{lab_id}|{member_id}|{target:?}").as_bytes()),
            format!("Molecule role proposal · {member_id} -> {target:?} in {lab_id}"),
            format!("Owner approval required to set role {target:?} for {member_id} in Lab {lab_id}"),
            None,
        );
        ScienceOpJournal::open(&self.data_dir)?.upsert(op)
    }

    fn load_research_cache(&self) -> Vec<BiosResearchResult> {
        let cached: Vec<BiosResearchResult> = load_json_or_default(&self.data_dir.join("science").join("research-cache.json"));
        if !cached.is_empty() {
            return cached;
        }
        vec![BiosResearchResult {
            research_id: "bio-res-sample-001".into(),
            mode: BiosResearchMode::LiteratureEvidenceOnly,
            query_kind: LiteratureQueryKind::EvidenceSynthesis,
            question: "Summarize open-access clinical biomarker concordance in published senolytic trials.".into(),
            synthesis_markdown: "Cached local research notebook entry. Configure ResearchNetwork to preview BIOS literature queries.".into(),
            author_identity: "Cloak User (Local Notebook)".into(),
            peer_review_status: "Preprint (Not Peer-Reviewed)".into(),
            correctness_assessment: "Not Evaluated by Cloak".into(),
            citations: vec!["DOI:10.0000/cloak-local-placeholder".into()],
        }]
    }
}

// --- Strictly Typed Science MCP Tools (Release Cut 1: 12 Core Tools) ---

#[derive(Debug, Clone, Default)]
pub struct ScienceMcpContext {
    pub caller_label: Option<String>,
    pub is_remote: bool,
    pub security_profile: Option<SecurityProfile>,
    pub offline_session_enforced: Option<bool>,
    pub tor_socks_port: Option<u16>,
    pub tor_socks_unix_path: Option<String>,
    pub private_corpus: Vec<(String, String)>,
}

pub(crate) fn mcp_tool_def(name: &str, desc: &str, props: Value, req: &[&str]) -> Value {
    let mut schema = json!({ "type": "object", "properties": props });
    if !req.is_empty() {
        schema["required"] = json!(req);
    }
    json!({ "name": name, "description": desc, "inputSchema": schema })
}

pub(crate) fn mcp_req_str<'a>(args: &'a Value, k: &str) -> Result<&'a str, (u16, &'static str, String)> {
    args.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| (400, "invalid_request", format!("missing required string '{k}'")))
}

pub(crate) fn build_string_props(keys: &[&str]) -> Value {
    Value::Object(keys.iter().map(|k| ((*k).into(), json!({"type": "string"}))).collect())
}

pub fn science_mcp_tool_definitions() -> Vec<Value> {
    let simple: &[(&str, &str, &[&str], &[&str])] = &[
        ("cloak_bio_search_research", "Search OpenLabs & local literature.", &["query"], &["query"]),
        ("cloak_bio_get_project", "Inspect an OpenLabs project.", &["projectId"], &["projectId"]),
        ("cloak_bio_get_research_result", "Fetch cached literature synthesis.", &["researchId"], &["researchId"]),
        ("cloak_mol_list_labs", "List Molecule Labs.", &[], &[]),
        ("cloak_mol_get_lab", "Inspect Molecule Lab & contract evidence.", &["labId"], &["labId"]),
        ("cloak_mol_list_files", "List Molecule Lab files with honest non-ZK labels.", &["labId"], &["labId"]),
        ("cloak_science_list_ops", "List durable Bio/Molecule operations.", &[], &[]),
        ("cloak_science_reconcile_op", "Reconcile in-flight op without duplicate retry.", &["opId"], &["opId"]),
    ];
    let mut out: Vec<Value> = simple.iter().map(|(n, d, p, r)| mcp_tool_def(n, d, build_string_props(p), r)).collect();
    out.extend([
        mcp_tool_def("cloak_bio_research", "Literature/evidence ONLY (never design or wet-lab).", json!({"question":{"type":"string"},"queryKind":{"type":"string","enum":["papers","patents","clinicalTrials","publicDatabase","evidenceSynthesis"]}}), &["question"]),
        mcp_tool_def("cloak_mol_stage_upload", "Stage upload: reject symlinks, scan secrets/privateTerms, freeze SHA-256.", json!({"labId":{"type":"string"},"fileName":{"type":"string"},"mimeType":{"type":"string"},"sourcePath":{"type":"string"},"inlineContent":{"type":"string"},"privateTerms":{"type":"array","items":{"type":"string"}}}), &["labId", "fileName"]),
        mcp_tool_def("cloak_mol_propose_upload", "Queue staged Molecule upload for human review.", json!({"labId":{"type":"string"},"stageId":{"type":"string"},"visibility":{"type":"string","enum":["localConfidential","public","privateEncryptedLocally"]}}), &["labId", "stageId"]),
        mcp_tool_def("cloak_mol_propose_role_change", "Propose Contributor/Viewer/AgentContributor role.", json!({"labId":{"type":"string"},"memberId":{"type":"string"},"role":{"type":"string","enum":["contributor","viewer","agentContributor"]}}), &["labId", "memberId", "role"]),
    ]);
    out
}

pub fn sanitize_mcp_json(val: Value) -> Value {
    let raw = serde_json::to_vec(&val).unwrap_or_default();
    let (clean, _) = redact_remote_mcp_json_secrets(&raw);
    serde_json::from_slice(&clean).unwrap_or(val)
}

pub fn dispatch_science_mcp_tool_with_context(
    data_dir: &Path,
    name: &str,
    args: &Value,
    ctx: &ScienceMcpContext,
) -> Result<Value, (u16, &'static str, String)> {
    let err = |e: ScienceError| (e.http_status(), e.code(), e.to_string());
    let opt = |k: &str| args.get(k).and_then(Value::as_str);
    let req = |k: &str| mcp_req_str(args, k);
    let mut ctrl = ScienceController::open(data_dir).map_err(err)?;
    let eff_sp = ctx.security_profile.unwrap_or(ctrl.config.security_profile);
    let eff_off = ctx.offline_session_enforced.unwrap_or(false) || ctrl.config.offline_session_enforced;
    let eff_port = ctx.tor_socks_port.or(ctrl.config.tor_socks_port);
    let eff_unix = ctx.tor_socks_unix_path.clone().or_else(|| ctrl.config.tor_socks_unix_path.clone());
    ctrl.sync_runtime_gate(eff_sp, eff_off, eff_port, eff_unix);
    let out = match name {
        "cloak_bio_search_research" => json!({"results": ctrl.search_research(req("query")?, args.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize).map_err(err)?}),
        "cloak_bio_get_project" => json!({"project": ctrl.get_project(req("projectId")?).map_err(err)?}),
        "cloak_bio_research" => {
            let r = BioResearchRequest {
                question: req("question")?.into(),
                query_kind: opt("queryKind").unwrap_or("papers").into(),
                raw_capability_override: opt("tool").or_else(|| opt("capability")).or_else(|| opt("workflow")).map(str::to_string),
            };
            validate_scientific_safety_request(&r).map_err(err)?;
            ctrl.preview_literature_research(&r).map_err(err)?
        }
        "cloak_bio_get_research_result" => json!({"result": ctrl.get_research_result(req("researchId")?).map_err(err)?}),
        "cloak_mol_list_labs" => json!({"labs": baseline_molecule_labs()}),
        "cloak_mol_get_lab" => json!({"lab": ctrl.get_lab(req("labId")?).map_err(err)?}),
        "cloak_mol_list_files" => json!({"files": ctrl.list_files(req("labId")?).map_err(err)?}),
        "cloak_mol_stage_upload" => {
            if let Some(terms) = args.get("privateTerms").and_then(Value::as_array) {
                for t in terms.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    if !ctrl.config.private_terms.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                        ctrl.config.private_terms.push(t.into());
                    }
                }
            }
            json!({"staged": ctrl.stage_upload(req("labId")?, req("fileName")?, opt("mimeType").unwrap_or("text/plain"), opt("sourcePath").map(PathBuf::from).as_deref(), opt("inlineContent").map(str::as_bytes), ctx.is_remote, &ctx.private_corpus).map_err(err)?})
        }
        "cloak_mol_propose_upload" => json!({"operation": ctrl.propose_upload(req("labId")?, req("stageId")?, opt("visibility").unwrap_or("localConfidential")).map_err(err)?}),
        "cloak_mol_propose_role_change" => json!({"operation": ctrl.propose_role_change(req("labId")?, req("memberId")?, req("role")?).map_err(err)?}),
        "cloak_science_list_ops" => json!({"operations": ScienceOpJournal::open(data_dir).map_err(err)?.list()}),
        "cloak_science_reconcile_op" => {
            let id = Uuid::parse_str(req("opId")?).map_err(|e| (400, "invalid_request", e.to_string()))?;
            let mut j = ScienceOpJournal::open(data_dir).map_err(err)?;
            json!({"operation": j.reconcile_op(id, None, None, true, None).map_err(err)?})
        }
        _ => return Err((400, "unknown_tool", format!("Unknown science MCP tool '{name}'"))),
    };
    Ok(sanitize_mcp_json(out))
}
