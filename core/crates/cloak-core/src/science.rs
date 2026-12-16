//! Cohesive Bio Protocol & Molecule Labs core engine (Phases 1–4 & 6, macOS-first):
//! strict literature/evidence-only safety boundary, 5 isolated identities (owner-only 0600 custody),
//! Tor fail-closed gate, compiled 10-entry contract manifest, honest non-ZK Molecule Labs & fail-closed
//! envelope, persisted local labs/versions/provenance/roles, OpenLabs draft staging, Bio Launchpad
//! read-only discovery & unified IP/Tokenization inspector, crash-safe op journal (SM-1/SM-2/SM-3),
//! and all 20 strictly typed `cloak_bio_*` / `cloak_mol_*` / `cloak_science_*` MCP tools.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use thiserror::Error;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::app_platform::{OwnerOnlyJournal, read_bounded_json, reject_symlink_path};
use crate::remote_mcp::redact_remote_mcp_json_secrets;
use crate::security_profile::SecurityProfile;
use crate::spend_guard::{
    PaymentNetworkId, SpendDecision, SpendFundingKind, SpendLedger, SpendPolicy, SpendQuote,
};
use crate::storage;
use crate::taskmarket::{
    ArtifactLeakScan, MetadataScrubReport, read_safe_mcp_staging_bytes, scan_for_disclosure,
    scrub_deliverable_metadata, sha256_hex_bytes,
};
use crate::vault::is_valid_evm_address;

pub const MAX_REMOTE_SCIENCE_INLINE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_LOCAL_SCIENCE_STAGE_BYTES: usize = 32 * 1024 * 1024;
const MAX_STAGED_SCIENCE_UPLOADS: usize = 100;
const MAX_LOCAL_RESEARCH_NOTES: usize = 200;
const MAX_OPENLABS_DRAFTS: usize = 50;
const MAX_LOCAL_LABS: usize = 50;
const MAX_IDENTITY_SECRET_BYTES: usize = 4_096;
pub const RIGHTS_INTERPRETATION_NOT_COMPUTED: &str = "Rights interpretation: Not computed by Cloak";
pub const LEGAL_OWNERSHIP_WARNING: &str =
    "Holding a LabNFT or IP Token does not establish legal patent ownership.";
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
    #[error("Unverified or unknown contract blocked: {0}")]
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
    if hex_part.len() != 40 {
        return None;
    }
    hex::decode(hex_part).ok().map(|b| crate::credentials::to_eip55_checksum(&b))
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

impl ScienceIdentityKind {
    pub fn parse(raw: &str) -> Result<Self, ScienceError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cloakuser" | "cloak_user" => Ok(Self::CloakUser),
            "bioserviceidentity" | "bio_service_identity" => Ok(Self::BioServiceIdentity),
            "moleculeapicredential" | "molecule_api_credential" => Ok(Self::MoleculeApiCredential),
            "moleculeagentcontributor" | "molecule_agent_contributor" => {
                Ok(Self::MoleculeAgentContributor)
            }
            "cloakwallet" | "cloak_wallet" => Ok(Self::CloakWallet),
            other => Err(ScienceError::InvalidState(format!(
                "unknown science identity kind '{other}'"
            ))),
        }
    }

    pub const fn seal_filename(self) -> Option<&'static str> {
        match self {
            Self::CloakUser => None,
            Self::BioServiceIdentity => Some("bio-service.seal"),
            Self::MoleculeApiCredential => Some("molecule-api.seal"),
            Self::MoleculeAgentContributor => Some("molecule-agent-contributor.seal"),
            Self::CloakWallet => Some("bio-wallet.seal"),
        }
    }

    pub const fn configurable_in_gui(self) -> bool {
        matches!(
            self,
            Self::BioServiceIdentity
                | Self::MoleculeApiCredential
                | Self::MoleculeAgentContributor
        )
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::CloakUser => "Cloak User (Touch ID / GUI)",
            Self::BioServiceIdentity => "Bio Service Identity",
            Self::MoleculeApiCredential => "Molecule Owner API",
            Self::MoleculeAgentContributor => "Molecule Agent Contributor",
            Self::CloakWallet => "Dedicated Bio Wallet",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SealedScienceIdentityRecord {
    kind: ScienceIdentityKind,
    secret: String,
    updated_at: DateTime<Utc>,
}

impl std::fmt::Debug for SealedScienceIdentityRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedScienceIdentityRecord")
            .field("kind", &self.kind)
            .field("secret", &"[REDACTED]")
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

impl Drop for SealedScienceIdentityRecord {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.secret.zeroize();
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScienceIdentityStatus {
    pub kind: ScienceIdentityKind,
    pub label: String,
    pub configured: bool,
    pub isolated: bool,
    pub agent_accessible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_hint: Option<String>,
    #[serde(default)]
    pub configurable_in_gui: bool,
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
                    return block("Anon only requires active Tor SOCKS5 — blocked with zero clearnet fallback.");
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
    StageOpenLabsPost,
    MoleculeStageUpload,
    MoleculeRoleChange,
    LaunchpadAction,
    MoleculeTokenizationProposal,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_lab_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_visibility: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_member_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_role: Option<MoleculeRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_by: Option<String>,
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
            payment_outcome: if payment_binding.is_some() {
                ScienceOutcomeTrack::NotStarted
            } else {
                ScienceOutcomeTrack::NotApplicable
            },
            payment_binding,
            spend_reservation_id: None,
            action_outcome: ScienceOutcomeTrack::NotStarted,
            tx_hash: None,
            last_error: None,
            updated_at: Utc::now(),
            target_lab_id: None,
            stage_id: None,
            target_visibility: None,
            target_member_id: None,
            target_role: None,
            proposed_by: None,
        }
    }
}

/// Authorizes an immutable [`SciencePaymentBinding`] against Cloak's shared [`SpendLedger`].
pub fn authorize_science_payment_quote(
    op: &ScienceOperation,
    binding: &SciencePaymentBinding,
    spend_policy: &SpendPolicy,
    spend_ledger: &mut SpendLedger,
    now: DateTime<Utc>,
) -> Result<Uuid, ScienceError> {
    let network = match binding.chain_id {
        8453 => PaymentNetworkId::Base,
        1 => PaymentNetworkId::Ethereum,
        other => {
            return Err(ScienceError::PaymentBindingMismatch(format!(
                "unsupported science payment chain {other}"
            )));
        }
    };
    let quote = SpendQuote {
        idempotency_key: op.idempotency_key.clone(),
        app_id: None,
        service: "bio-science".into(),
        provider: binding.protocol.clone(),
        recipient: Some(binding.payee.clone()),
        network: Some(network),
        expected_chain_id: Some(binding.chain_id),
        asset: binding.asset.clone(),
        max_micro_usd: binding.max_cost_micro_usd,
        leaves_this_device: op.summary.clone(),
        funding_kind: SpendFundingKind::WalletPayment,
    };
    match spend_ledger.authorize(&quote, spend_policy, None, None, None, now) {
        SpendDecision::Approved { reservation_id } => Ok(reservation_id),
        SpendDecision::IdempotentReplay { .. } => Err(ScienceError::InvalidState(
            "payment already settled for this operation idempotency key".into(),
        )),
        SpendDecision::Rejected(rej) => Err(ScienceError::PaymentBindingMismatch(rej.to_string())),
    }
}

pub struct ScienceOpJournal {
    path: PathBuf,
    ops: Vec<ScienceOperation>,
}

static SCIENCE_BOOT_RECOVERED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

impl ScienceOpJournal {
    fn journal_path(data_dir: &Path) -> PathBuf {
        data_dir.join("science").join("ops-journal.json")
    }

    fn recover_interrupted_ops(ops: &mut [ScienceOperation]) -> bool {
        let now = Utc::now();
        let mut changed = false;
        for op in ops.iter_mut() {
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
        changed
    }

    /// Runs file-locked crash recovery at most once per process boot per `data_dir`.
    pub fn recover_once_per_boot(data_dir: &Path) -> Result<(), ScienceError> {
        storage::recover_once_per_boot(&SCIENCE_BOOT_RECOVERED, data_dir, || Self::open(data_dir).map(|_| ()))
    }

    /// Explicit restart/boot open: atomically recovers any interrupted in-flight ops under file lock.
    pub fn open(data_dir: &Path) -> Result<Self, ScienceError> {
        let path = Self::journal_path(data_dir);
        let (ops, _) = OwnerOnlyJournal::<Vec<ScienceOperation>>::new(path.clone())
            .read_or_reconcile(|ops| Self::recover_interrupted_ops(ops))
            .map_err(|e| ScienceError::JournalPersistence(e.to_string()))?;
        storage::mark_boot_recovered(&SCIENCE_BOOT_RECOVERED, data_dir);
        Ok(Self { path, ops })
    }

    /// Pure read-only live open: never mutates active in-flight ops on snapshot/list/get calls.
    pub fn open_live(data_dir: &Path) -> Result<Self, ScienceError> {
        let path = Self::journal_path(data_dir);
        let ops = OwnerOnlyJournal::<Vec<ScienceOperation>>::new(path.clone())
            .load_read_only()
            .map_err(|e| ScienceError::JournalPersistence(e.to_string()))?;
        Ok(Self { path, ops })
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

    fn mutate_op_locked<F>(&mut self, op_id: Uuid, f: F) -> Result<ScienceOperation, ScienceError>
    where
        F: FnOnce(&mut ScienceOperation) -> Result<bool, ScienceError>,
    {
        let (merged, saved) = OwnerOnlyJournal::<Vec<ScienceOperation>>::new(self.path.clone()).mutate_typed(
            |cur| {
                let slot = cur
                    .iter_mut()
                    .find(|x| x.op_id == op_id)
                    .ok_or_else(|| ScienceError::InvalidState(format!("op {op_id} not found")))?;
                let changed = f(slot)?;
                Ok((changed, slot.clone()))
            },
            |e| ScienceError::UnsafePath(e.to_string()),
            |e| ScienceError::JournalPersistence(e.to_string()),
        )?;
        self.ops = merged;
        Ok(saved)
    }

    pub fn upsert(&mut self, op: ScienceOperation) -> Result<ScienceOperation, ScienceError> {
        let (merged, saved) = OwnerOnlyJournal::<Vec<ScienceOperation>>::new(self.path.clone()).mutate_typed(
            |cur| {
                if let Some(slot) = cur.iter_mut().find(|x| x.op_id == op.op_id) {
                    *slot = op.clone();
                } else if let Some(existing) = cur.iter().find(|x| {
                    x.idempotency_key == op.idempotency_key
                        && !matches!(x.phase, ScienceOpPhase::Failed | ScienceOpPhase::Cancelled)
                }) {
                    return Ok((false, existing.clone()));
                } else {
                    cur.insert(0, op.clone());
                }
                Ok((true, op.clone()))
            },
            |e| ScienceError::UnsafePath(e.to_string()),
            |e| ScienceError::JournalPersistence(e.to_string()),
        )?;
        self.ops = merged;
        Ok(saved)
    }

    pub fn approve_op(&mut self, op_id: Uuid, expected_sha: &str, human_ok: bool, via_agent: bool) -> Result<ScienceOperation, ScienceError> {
        if via_agent || !human_ok {
            return Err(ScienceError::ApprovalRequired("Human review of exact immutable payload is required.".into()));
        }
        let expected_clean = expected_sha.trim().to_string();
        self.mutate_op_locked(op_id, |op| {
            if op.privacy_profile == SciencePrivacyProfile::Legal {
                return Err(ScienceError::LegalNonDelegable("Legal acts require human browser handoff.".into()));
            }
            if op.phase != ScienceOpPhase::Prepared {
                return Err(ScienceError::InvalidState(format!("cannot approve op in phase {:?}", op.phase)));
            }
            if !op.payload_sha256.eq_ignore_ascii_case(&expected_clean) {
                return Err(ScienceError::ApprovalRequired("Staged payload hash changed; re-review first.".into()));
            }
            op.approved_by_human = true;
            op.phase = ScienceOpPhase::Approved;
            op.updated_at = Utc::now();
            Ok(true)
        })
    }

    pub fn cancel_op(&mut self, op_id: Uuid, spend_ledger: Option<&mut SpendLedger>) -> Result<ScienceOperation, ScienceError> {
        self.mutate_op_locked(op_id, |op| {
            if matches!(op.phase, ScienceOpPhase::Completed | ScienceOpPhase::Failed | ScienceOpPhase::Cancelled) {
                return Ok(false);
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
            Ok(true)
        })
    }

    pub fn reconcile_op(
        &mut self,
        op_id: Uuid,
        remote_completed: Option<bool>,
        tx_hash: Option<String>,
        via_mcp: bool,
        spend_ledger: Option<&mut SpendLedger>,
    ) -> Result<ScienceOperation, ScienceError> {
        self.mutate_op_locked(op_id, |op| {
            if op.phase == ScienceOpPhase::Prepared {
                return Err(ScienceError::ApprovalRequired("cannot reconcile unapproved Prepared op".into()));
            }
            if via_mcp
                && !matches!(op.phase, ScienceOpPhase::ChallengeRequested | ScienceOpPhase::PaymentSigned | ScienceOpPhase::Dispatched | ScienceOpPhase::Reconciling)
            {
                return Err(ScienceError::ApprovalRequired(format!("cannot reconcile op in {:?} via MCP", op.phase)));
            }
            if matches!(op.phase, ScienceOpPhase::Completed | ScienceOpPhase::Failed | ScienceOpPhase::Cancelled) {
                return Ok(false);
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
                    op.tx_hash = tx_hash.or(op.tx_hash.clone());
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
            Ok(true)
        })
    }
}

/// Rejects `..` traversal and ANY symlink across every ancestor component and leaf
/// (allowing only macOS root OS-owned `/var` -> `private/var` and `/tmp` -> `private/tmp`).
pub fn reject_any_symlink_in_path(path: &Path) -> Result<(), ScienceError> {
    reject_symlink_path(path).map_err(|e| ScienceError::UnsafePath(e.to_string()))?;
    let meta = fs::symlink_metadata(path)
        .map_err(|e| ScienceError::UnsafePath(format!("cannot inspect {}: {e}", path.display())))?;
    if meta.file_type().is_symlink() {
        return Err(ScienceError::UnsafePath(format!("symlink rejected at {}", path.display())));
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

fn check_disallowed_bio_text(text: &str) -> Result<(), ScienceError> {
    let low = text.to_ascii_lowercase();
    for term in DISALLOWED_BIO_CAPABILITIES {
        if low.contains(term) {
            return Err(ScienceError::ScientificSafetyBoundaryViolation(format!(
                "blocked by strict literature-only safety boundary (matched '{term}')"
            )));
        }
    }
    Ok(())
}

pub fn validate_scientific_safety_request(
    req: &BioResearchRequest,
) -> Result<LiteratureQueryKind, ScienceError> {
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
        return Err(ScienceError::InvalidState(
            "research question is required".into(),
        ));
    }
    check_disallowed_bio_text(q)?;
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenLabsPostDraft {
    pub draft_id: String,
    pub title: String,
    pub body: String,
    pub citations: Vec<String>,
    pub frozen_sha256: String,
    pub ready_for_review: bool,
    pub disclosure: DisclosurePreview,
    pub browser_url: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BioLaunchListing {
    pub launch_id: String,
    pub name: String,
    pub thesis_summary: String,
    pub funding_status: String,
    pub chain_id: u64,
    pub contract_address: String,
    pub evidence_state: EvidenceState,
    pub write_supported: bool,
    pub watched: bool,
    pub browser_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabRoleAssignment {
    pub lab_id: String,
    pub member_id: String,
    pub role: MoleculeRole,
    pub assigned_by: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabFileRevision {
    pub version: u32,
    pub content_sha256: String,
    pub size_bytes: u64,
    pub author_identity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_contribution_badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_model_provenance: Option<String>,
    pub recorded_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabProvenanceRecord {
    pub file_id: String,
    pub lab_id: String,
    pub path: String,
    pub latest_version: u32,
    pub author_identity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_contribution_badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_model_provenance: Option<String>,
    pub citations: Vec<String>,
    pub revisions: Vec<LabFileRevision>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnchainIpState {
    pub protocol: String,
    pub chain_id: u64,
    pub chain_name: String,
    pub contract_name: String,
    pub contract_address: String,
    pub eip55_verified: bool,
    pub evidence_state: EvidenceState,
    pub write_supported: bool,
    pub observed_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegalRightsNotice {
    pub rights_interpretation: String,
    pub computes_patent_ownership_pct: bool,
    pub agent_can_accept_legal_terms: bool,
    pub ownership_warning: String,
    pub browser_handoff_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoleculeTokenizationInspection {
    pub target_id: String,
    pub title: String,
    pub onchain_state: OnchainIpState,
    pub legal_rights: LegalRightsNotice,
}

pub fn baseline_launch_listings() -> Vec<BioLaunchListing> {
    vec![
        BioLaunchListing {
            launch_id: "bio-launch-senolytics-meta".into(),
            name: "Senolytic Biomarker Replication Initiative".into(),
            thesis_summary: "Open meta-analysis & biomarker harmonization for published senolytic phase-2 clinical endpoints (science-first discovery).".into(),
            funding_status: "Read-only preview · Funding writes disabled until contracts are Live-verified".into(),
            chain_id: 8453,
            contract_address: "0xECdF4f05384056507485C90aeAb0a83268760D6E".into(),
            evidence_state: EvidenceState::SourceObserved,
            write_supported: false,
            watched: false,
            browser_url: "https://app.bio.xyz".into(),
        },
        BioLaunchListing {
            launch_id: "bio-launch-proteomics-open".into(),
            name: "Open Proteomics Reference Commons".into(),
            thesis_summary: "Public bibliographic index and open-access mass-spectrometry reproducibility benchmarks.".into(),
            funding_status: "Read-only preview · Browser handoff only".into(),
            chain_id: 8453,
            contract_address: "0x9F96027eeAFb9ad5F2b5d7043B36Ee96B2EeBE92".into(),
            evidence_state: EvidenceState::SourceObserved,
            write_supported: false,
            watched: false,
            browser_url: "https://app.bio.xyz".into(),
        },
    ]
}

pub fn baseline_tokenization_inspections() -> Vec<MoleculeTokenizationInspection> {
    let legal = || LegalRightsNotice {
        rights_interpretation: RIGHTS_INTERPRETATION_NOT_COMPUTED.into(),
        computes_patent_ownership_pct: false,
        agent_can_accept_legal_terms: false,
        ownership_warning: LEGAL_OWNERSHIP_WARNING.into(),
        browser_handoff_url: "https://app.molecule.xyz".into(),
    };
    vec![
        MoleculeTokenizationInspection {
            target_id: "mol-base-labs-8453".into(),
            title: "Molecule Base Labs (OclTokenizer · Chain 8453)".into(),
            onchain_state: OnchainIpState {
                protocol: "base-labs".into(),
                chain_id: 8453,
                chain_name: "Base".into(),
                contract_name: "OclTokenizer".into(),
                contract_address: "0x62F532C3f563D974deEc103AAb8cC597f4f9c84E".into(),
                eip55_verified: true,
                evidence_state: EvidenceState::SourceObserved,
                write_supported: false,
                observed_summary: "Third-party observed Base Labs tokenizer (Nov 12, 2026); strictly read-only until corroborated by an official Molecule deployment registry.".into(),
            },
            legal_rights: legal(),
        },
        MoleculeTokenizationInspection {
            target_id: "mol-legacy-ipnft-1".into(),
            title: "Legacy Molecule IP-NFT (Ethereum · Chain 1)".into(),
            onchain_state: OnchainIpState {
                protocol: "legacy-ipnft".into(),
                chain_id: 1,
                chain_name: "Ethereum".into(),
                contract_name: "IP-NFT".into(),
                contract_address: "0xcaD88677CA87a7815728C72D74B4ff4982d54Fc1".into(),
                eip55_verified: true,
                evidence_state: EvidenceState::Documented,
                write_supported: false,
                observed_summary: "Documented in official Molecule repository; read-only inspection with human browser handoff for legal/tokenization actions.".into(),
            },
            legal_rights: legal(),
        },
        MoleculeTokenizationInspection {
            target_id: "mol-legacy-crowdsale-1".into(),
            title: "Legacy Molecule Crowdsale (Ethereum · Chain 1)".into(),
            onchain_state: OnchainIpState {
                protocol: "legacy-ipnft".into(),
                chain_id: 1,
                chain_name: "Ethereum".into(),
                contract_name: "Crowdsale".into(),
                contract_address: "0xf0a8d23f38e9cbbe01c4ed37f23bd519b65bc6c2".into(),
                eip55_verified: false,
                evidence_state: EvidenceState::Documented,
                write_supported: false,
                observed_summary: "Documented lowercase address pending official EIP-55 checksum corroboration; read-only.".into(),
            },
            legal_rights: legal(),
        },
    ]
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
    pub openlabs_drafts: Vec<OpenLabsPostDraft>,
    pub cached_research: Vec<BiosResearchResult>,
    pub labs: Vec<MoleculeLab>,
    pub launches: Vec<BioLaunchListing>,
    pub tokenization: Vec<MoleculeTokenizationInspection>,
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
        Ok(Self {
            data_dir: data_dir.to_path_buf(),
            config,
            adapter: Arc::new(CachedReadOnlyBioAdapter),
        })
    }

    pub fn with_adapter(mut self, adapter: Arc<dyn BioAdapter>) -> Self {
        self.adapter = adapter;
        self
    }

    fn mutate_journal<T, R>(
        &self,
        file: &str,
        f: impl FnOnce(&mut T) -> Result<R, String>,
    ) -> Result<R, ScienceError>
    where
        T: Serialize + DeserializeOwned + Default,
    {
        self.journal::<T>(file)
            .mutate_typed(
                |v| f(v).map(|r| (true, r)).map_err(ScienceError::JournalPersistence),
                |e| ScienceError::JournalPersistence(e.to_string()),
                |e| ScienceError::JournalPersistence(e.to_string()),
            )
            .map(|(_, r)| r)
    }

    fn clean_actor(raw: Option<&str>) -> Option<String> {
        raw.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
    }

    fn clean_citations(citations: Vec<String>) -> Vec<String> {
        citations.into_iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).take(50).collect()
    }

    fn journal<T: Serialize + DeserializeOwned + Default>(&self, file: &str) -> OwnerOnlyJournal<T> {
        OwnerOnlyJournal::new(self.data_dir.join("science").join(file))
    }

    pub fn sync_runtime_gate(
        &mut self,
        sp: SecurityProfile,
        offline: bool,
        port: Option<u16>,
        unix: Option<String>,
    ) {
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
        let all = [
            ScienceIdentityKind::CloakUser,
            ScienceIdentityKind::BioServiceIdentity,
            ScienceIdentityKind::MoleculeApiCredential,
            ScienceIdentityKind::MoleculeAgentContributor,
            ScienceIdentityKind::CloakWallet,
        ];
        all.into_iter()
            .map(|kind| {
                let (configured, configured_hint) = match kind.seal_filename() {
                    None => (true, Some("Touch ID / macOS user".into())),
                    Some(file) => {
                        let path = self.data_dir.join("science").join(file);
                        if reject_symlink_path(&path).is_ok() && path.is_file() {
                            let hint = read_bounded_json::<SealedScienceIdentityRecord>(&path, 16_384)
                                .ok()
                                .flatten()
                                .map(|r| format!("Saved {}", r.updated_at.format("%Y-%m-%d")))
                                .unwrap_or_else(|| "Saved locally".into());
                            (true, Some(hint))
                        } else {
                            (false, None)
                        }
                    }
                };
                ScienceIdentityStatus {
                    kind,
                    label: kind.display_label().into(),
                    configured,
                    isolated: true,
                    agent_accessible: false,
                    configured_hint,
                    configurable_in_gui: kind.configurable_in_gui(),
                }
            })
            .collect()
    }

    pub fn configure_identity(
        &self,
        kind: ScienceIdentityKind,
        raw_secret: &str,
    ) -> Result<ScienceIdentityStatus, ScienceError> {
        if !kind.configurable_in_gui() {
            return Err(ScienceError::InvalidState(format!(
                "{} cannot be configured via credential key slot.",
                kind.display_label()
            )));
        }
        let secret = Zeroizing::new(raw_secret.trim().to_string());
        if secret.is_empty() || secret.len() > MAX_IDENTITY_SECRET_BYTES {
            return Err(ScienceError::InvalidState(
                "credential secret must be 1..=4096 bytes".into(),
            ));
        }
        if secret.chars().any(|c| c.is_control()) {
            return Err(ScienceError::InvalidState(
                "credential secret must not contain control characters".into(),
            ));
        }
        let file = kind
            .seal_filename()
            .ok_or_else(|| ScienceError::InvalidState("missing seal path".into()))?;
        let sci_dir = self.data_dir.join("science");
        storage::make_owner_only_dir(&sci_dir)
            .map_err(|e| ScienceError::JournalPersistence(e.to_string()))?;
        let path = sci_dir.join(file);
        reject_symlink_path(&path).map_err(|e| ScienceError::UnsafePath(e.to_string()))?;
        let record = SealedScienceIdentityRecord {
            kind,
            secret: secret.as_str().to_string(),
            updated_at: Utc::now(),
        };
        let encoded = Zeroizing::new(
            serde_json::to_vec_pretty(&record)
                .map_err(|e| ScienceError::JournalPersistence(e.to_string()))?,
        );
        storage::write_owner_only_atomically(&path, encoded.as_slice())
            .map_err(|e| ScienceError::JournalPersistence(e.to_string()))?;
        self.identities()
            .into_iter()
            .find(|i| i.kind == kind)
            .ok_or_else(|| ScienceError::InvalidState("identity status missing".into()))
    }

    pub fn clear_identity(
        &self,
        kind: ScienceIdentityKind,
    ) -> Result<ScienceIdentityStatus, ScienceError> {
        if !kind.configurable_in_gui() {
            return Err(ScienceError::InvalidState(format!(
                "{} cannot be cleared via credential key slot.",
                kind.display_label()
            )));
        }
        if let Some(file) = kind.seal_filename() {
            let path = self.data_dir.join("science").join(file);
            reject_symlink_path(&path).map_err(|e| ScienceError::UnsafePath(e.to_string()))?;
            if path.exists() {
                fs::remove_file(&path)
                    .map_err(|e| ScienceError::JournalPersistence(e.to_string()))?;
            }
        }
        self.identities()
            .into_iter()
            .find(|i| i.kind == kind)
            .ok_or_else(|| ScienceError::InvalidState("identity status missing".into()))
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
            openlabs_drafts: self.list_openlabs_drafts(),
            cached_research: self.load_research_cache(),
            labs: self.list_labs(),
            launches: self.list_launches(),
            tokenization: baseline_tokenization_inspections(),
            contracts: COMPILED_SCIENCE_CONTRACTS.to_vec(),
            operations: ScienceOpJournal::open_live(&self.data_dir)?.list().to_vec(),
        })
    }

    pub fn search_research(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<OpenLabsProject>, ScienceError> {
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
            .ok_or_else(|| {
                ScienceError::InvalidState(format!("OpenLabs project '{project_id}' not found"))
            })
    }

    pub fn preview_literature_research(
        &self,
        req: &BioResearchRequest,
    ) -> Result<Value, ScienceError> {
        let preview = build_research_disclosure_preview(req, &self.config.private_terms)?;
        self.network_gate().ensure_allowed()?;
        Ok(json!({
            "phase": "phase2ReadOnlyDisclosurePreview",
            "mode": BiosResearchMode::LiteratureEvidenceOnly,
            "disclosurePreview": preview,
            "remoteExecutionAllowed": false,
            "note": "Exact outgoing query previewed. Live BIOS remote dispatch activates once upstream literature-only endpoints & x402 payee are pinned."
        }))
    }

    pub fn save_research_note(
        &self,
        question: &str,
        query_kind: &str,
        synthesis_markdown: &str,
        citations: Vec<String>,
        peer_review_status: Option<&str>,
    ) -> Result<BiosResearchResult, ScienceError> {
        let req = BioResearchRequest {
            question: question.into(),
            query_kind: query_kind.into(),
            raw_capability_override: None,
        };
        let kind = validate_scientific_safety_request(&req)?;
        let synth = synthesis_markdown.trim();
        if synth.len() > 64 * 1024 {
            return Err(ScienceError::InvalidState(
                "research note synthesis exceeds 64 KiB cap".into(),
            ));
        }
        check_disallowed_bio_text(synth)?;
        let clean_cites = Self::clean_citations(citations);
        let entry = BiosResearchResult {
            research_id: format!("bio-res-{}", &Uuid::new_v4().simple().to_string()[..12]),
            mode: BiosResearchMode::LiteratureEvidenceOnly,
            query_kind: kind,
            question: question.trim().into(),
            synthesis_markdown: if synth.is_empty() {
                "Saved local literature question (pending BIOS synthesis or local review).".into()
            } else {
                synth.into()
            },
            author_identity: "Cloak User (Local Notebook)".into(),
            peer_review_status: peer_review_status
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Local Draft (Not Peer-Reviewed)")
                .into(),
            correctness_assessment: "Not Evaluated by Cloak".into(),
            citations: clean_cites,
        };
        self.mutate_journal::<Vec<BiosResearchResult>, _>("research-cache.json", |list| {
            list.insert(0, entry.clone());
            list.truncate(MAX_LOCAL_RESEARCH_NOTES);
            Ok(())
        })?;
        Ok(entry)
    }

    pub fn delete_research_note(&self, research_id: &str) -> Result<bool, ScienceError> {
        let removed = self
            .journal::<Vec<BiosResearchResult>>("research-cache.json")
            .mutate(|list| {
                let before = list.len();
                list.retain(|r| r.research_id != research_id);
                Ok(list.len() < before)
            })
            .map_err(|e| ScienceError::JournalPersistence(e.to_string()))?;
        Ok(removed)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn verify_payment_challenge(
        &self,
        op_id: Uuid,
        protocol: &str,
        chain_id: u64,
        asset: &str,
        atomic_amount: &str,
        payee: &str,
        request_digest: &str,
        spend_policy: &SpendPolicy,
        spend_ledger: &mut SpendLedger,
        now: DateTime<Utc>,
    ) -> Result<Uuid, ScienceError> {
        let journal = ScienceOpJournal::open_live(&self.data_dir)?;
        let op = journal.require_op(op_id)?;
        if op.phase != ScienceOpPhase::Approved || !op.approved_by_human {
            return Err(ScienceError::ApprovalRequired(
                "Payment execution requires prior human approval.".into(),
            ));
        }
        let binding = op.payment_binding.as_ref().ok_or_else(|| {
            ScienceError::PaymentBindingMismatch("operation has no immutable payment binding".into())
        })?;
        binding.verify_against_challenge(
            protocol,
            chain_id,
            asset,
            atomic_amount,
            payee,
            request_digest,
            now,
        )?;
        verify_manifest_contract(chain_id, payee, true)?;
        authorize_science_payment_quote(&op, binding, spend_policy, spend_ledger, now)
    }

    pub fn get_research_result(
        &self,
        research_id: &str,
    ) -> Result<BiosResearchResult, ScienceError> {
        self.load_research_cache()
            .into_iter()
            .find(|r| r.research_id == research_id)
            .ok_or_else(|| {
                ScienceError::InvalidState(format!("research result '{research_id}' not found"))
            })
    }

    pub fn list_labs(&self) -> Vec<MoleculeLab> {
        let mut labs = baseline_molecule_labs();
        let custom: Vec<MoleculeLab> = self
            .journal::<Vec<MoleculeLab>>("local-labs.json")
            .load_read_only()
            .unwrap_or_default();
        for lab in custom {
            if !labs.iter().any(|x| x.lab_id == lab.lab_id) {
                labs.push(lab);
            }
        }
        labs
    }

    pub fn create_local_lab(
        &self,
        name: &str,
        summary: &str,
    ) -> Result<MoleculeLab, ScienceError> {
        let clean_name = name.trim();
        if clean_name.is_empty() || clean_name.len() > 120 {
            return Err(ScienceError::InvalidState(
                "lab name must be 1..=120 characters".into(),
            ));
        }
        let clean_summary = summary.trim();
        if clean_summary.len() > 500 {
            return Err(ScienceError::InvalidState(
                "lab summary must be <= 500 characters".into(),
            ));
        }
        check_disallowed_bio_text(clean_name)?;
        check_disallowed_bio_text(clean_summary)?;
        let lab = MoleculeLab {
            lab_id: format!("mol-local-{}", &Uuid::new_v4().simple().to_string()[..12]),
            name: clean_name.into(),
            category: "localDraft".into(),
            summary: if clean_summary.is_empty() {
                "Local confidential research data room on this Mac (zero outbound in LocalOnly)."
                    .into()
            } else {
                clean_summary.into()
            },
            chain_id: 8453,
            contract_address: "0xECdF4f05384056507485C90aeAb0a83268760D6E".into(),
            evidence_state: EvidenceState::SourceObserved,
            privacy_note: "Local confidential room. Private encrypted sync stays blocked until upstream MoleculeEnvelope is verified (never zero-knowledge).".into(),
        };
        self.journal::<Vec<MoleculeLab>>("local-labs.json")
            .mutate(|list| {
                list.insert(0, lab.clone());
                list.truncate(MAX_LOCAL_LABS);
                Ok(())
            })
            .map_err(|e| ScienceError::JournalPersistence(e.to_string()))?;
        Ok(lab)
    }

    fn ensure_lab_writable(&self, lab: &MoleculeLab, action: &str) -> Result<(), ScienceError> {
        if lab.category == "localDraft" {
            return Ok(());
        }
        verify_manifest_contract(lab.chain_id, &lab.contract_address, true).map_err(|_| {
            ScienceError::UnverifiedContract(format!(
                "Lab '{}' is a read-only observed Base contract until verified against an official Molecule deployment registry. {action}",
                lab.name
            ))
        })?;
        Ok(())
    }

    pub fn get_lab(&self, lab_id: &str) -> Result<MoleculeLab, ScienceError> {
        self.list_labs()
            .into_iter()
            .find(|l| l.lab_id == lab_id)
            .ok_or_else(|| ScienceError::InvalidState(format!("Molecule Lab '{lab_id}' not found")))
    }

    pub fn list_files(&self, lab_id: &str) -> Result<Vec<LabFileEntry>, ScienceError> {
        let _ = self.get_lab(lab_id)?;
        let persisted: Vec<LabFileEntry> = self
            .journal::<Vec<LabFileEntry>>("lab-files.json")
            .load_read_only()
            .unwrap_or_default()
            .into_iter()
            .filter(|f| f.lab_id == lab_id)
            .collect();
        let mut merged = persisted;
        for base in baseline_lab_files(lab_id) {
            if !merged.iter().any(|f| f.path.eq_ignore_ascii_case(&base.path)) {
                merged.push(base);
            }
        }
        Ok(merged)
    }

    pub fn list_roles(&self, lab_id: &str) -> Result<Vec<LabRoleAssignment>, ScienceError> {
        let _ = self.get_lab(lab_id)?;
        let epoch = DateTime::<Utc>::from_timestamp(0, 0).unwrap_or_else(Utc::now);
        let mut roles = vec![LabRoleAssignment {
            lab_id: lab_id.into(),
            member_id: "Cloak User (Human Owner)".into(),
            role: MoleculeRole::Owner,
            assigned_by: "Desktop Owner Authority".into(),
            updated_at: epoch,
        }];
        let persisted: Vec<LabRoleAssignment> = self
            .journal::<Vec<LabRoleAssignment>>("lab-roles.json")
            .load_read_only()
            .unwrap_or_default();
        for entry in persisted.into_iter().filter(|r| r.lab_id == lab_id) {
            if !roles
                .iter()
                .any(|x| x.member_id.eq_ignore_ascii_case(&entry.member_id))
            {
                roles.push(entry);
            }
        }
        Ok(roles)
    }

    pub fn get_provenance(
        &self,
        lab_id: &str,
        file_id: Option<&str>,
    ) -> Result<Vec<LabProvenanceRecord>, ScienceError> {
        let files = self.list_files(lab_id)?;
        let persisted: Vec<LabProvenanceRecord> = self
            .journal::<Vec<LabProvenanceRecord>>("lab-provenance.json")
            .load_read_only()
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.lab_id == lab_id)
            .collect();
        let mut out = persisted;
        for f in files {
            if !out.iter().any(|p| p.file_id == f.file_id) {
                let author = if f.agent_contribution_badge.is_some() {
                    "Molecule Agent Contributor (Human-Reviewed)".to_string()
                } else {
                    "Cloak User (Human Author)".to_string()
                };
                out.push(LabProvenanceRecord {
                    file_id: f.file_id.clone(),
                    lab_id: f.lab_id.clone(),
                    path: f.path.clone(),
                    latest_version: f.version,
                    author_identity: author.clone(),
                    agent_contribution_badge: f.agent_contribution_badge.clone(),
                    service_model_provenance: None,
                    citations: vec![format!("sha256:{}", f.content_sha256)],
                    revisions: vec![LabFileRevision {
                        version: f.version,
                        content_sha256: f.content_sha256,
                        size_bytes: f.size_bytes,
                        author_identity: author,
                        agent_contribution_badge: f.agent_contribution_badge,
                        service_model_provenance: None,
                        recorded_at: DateTime::<Utc>::from_timestamp(0, 0).unwrap_or_else(Utc::now),
                    }],
                });
            }
        }
        if let Some(target) = file_id.map(str::trim).filter(|s| !s.is_empty()) {
            out.retain(|p| p.file_id == target);
        }
        Ok(out)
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
            &self.data_dir,
            &format!("Molecule Lab {lab_id}"),
            SciencePrivacyProfile::Publish,
            source_path,
            inline_bytes,
            file_name,
            mime_type,
            is_remote,
            &self.config.private_terms,
            private_corpus,
            false,
        )?;
        staged.lab_id = Some(lab_id.to_string());
        let active_stage_ids: HashSet<String> = ScienceOpJournal::open_live(&self.data_dir)
            .map(|j| {
                j.list()
                    .iter()
                    .filter(|op| matches!(op.phase, ScienceOpPhase::Prepared | ScienceOpPhase::Approved))
                    .filter_map(|op| op.stage_id.clone())
                    .collect()
            })
            .unwrap_or_default();
        let evicted_paths = self
            .journal::<Vec<StagedSciencePayload>>("staged-uploads.json")
            .mutate(|all| {
                all.insert(0, staged.clone());
                let mut evicted = Vec::new();
                if all.len() > MAX_STAGED_SCIENCE_UPLOADS {
                    let mut kept = Vec::with_capacity(all.len());
                    let mut non_referenced_count = 0usize;
                    for entry in all.drain(..) {
                        if active_stage_ids.contains(&entry.stage_id) {
                            kept.push(entry);
                        } else if non_referenced_count < MAX_STAGED_SCIENCE_UPLOADS {
                            non_referenced_count += 1;
                            kept.push(entry);
                        } else {
                            evicted.push(entry.staged_path);
                        }
                    }
                    *all = kept;
                }
                Ok(evicted)
            })
            .map_err(|e| ScienceError::JournalPersistence(e.to_string()))?;
        for path in evicted_paths {
            self.remove_staged_file_if_owned(&path);
        }
        Ok(staged)
    }

    pub fn propose_upload(
        &self,
        lab_id: &str,
        stage_id: &str,
        visibility: &str,
    ) -> Result<ScienceOperation, ScienceError> {
        self.propose_upload_with_actor(lab_id, stage_id, visibility, None)
    }

    pub fn propose_upload_with_actor(
        &self,
        lab_id: &str,
        stage_id: &str,
        visibility: &str,
        proposed_by: Option<&str>,
    ) -> Result<ScienceOperation, ScienceError> {
        let lab = self.get_lab(lab_id)?;
        let all: Vec<StagedSciencePayload> = self
            .journal::<Vec<StagedSciencePayload>>("staged-uploads.json")
            .load_read_only()
            .unwrap_or_default();
        let staged = all
            .into_iter()
            .find(|s| s.stage_id == stage_id)
            .ok_or_else(|| {
                ScienceError::InvalidState(format!("staged upload '{stage_id}' not found"))
            })?;
        if let Some(staged_lab) = staged.lab_id.as_deref()
            && staged_lab != lab_id
        {
            return Err(ScienceError::InvalidState(format!(
                "staged upload '{stage_id}' belongs to lab '{staged_lab}', not '{lab_id}'"
            )));
        }
        if !staged.ready_for_review {
            return Err(ScienceError::DisclosureBlocked(
                concat!(
                    "Staged Lab artifact blocked by PrivacyShield. Remove flagged secrets, ",
                    "personal info, or private terms and re-stage before proposing.",
                )
                .into(),
            ));
        }
        self.ensure_lab_writable(
            &lab,
            "Switch to or create a local room (e.g. 'mol-local-draft-lab') to stage and commit files.",
        )?;
        if visibility.eq_ignore_ascii_case("privateEncryptedLocally")
            && !UnverifiedProtocolEnvelope.is_upstream_verified()
        {
            return Err(ScienceError::UpstreamCryptoSpecRequired(
                concat!(
                    "Cannot publish PrivateEncryptedLocally until upstream MoleculeEnvelope ",
                    "spec is verified. Use visibility 'localConfidential' for local rooms ",
                    "or 'public' for intentionally public artifacts.",
                )
                .into(),
            ));
        }
        let mut op = ScienceOperation::new_prepared(
            ScienceOpKind::MoleculeStageUpload,
            SciencePrivacyProfile::Publish,
            if proposed_by.is_some() {
                ScienceIdentityKind::MoleculeAgentContributor
            } else {
                ScienceIdentityKind::CloakUser
            },
            format!("mol-upload-{stage_id}-{}", visibility.trim().to_ascii_lowercase()),
            staged.frozen_sha256.clone(),
            format!(
                "Molecule upload · {} -> {} ({visibility})",
                staged.file_name, lab_id
            ),
            format!(
                "Publish {} (sha256:{}) to Lab {lab_id} ({visibility})",
                staged.file_name, staged.frozen_sha256
            ),
            None,
        );
        op.target_lab_id = Some(lab_id.into());
        op.stage_id = Some(stage_id.into());
        op.target_visibility = Some(visibility.into());
        op.proposed_by = Self::clean_actor(proposed_by);
        ScienceOpJournal::open_live(&self.data_dir)?.upsert(op)
    }

    pub fn propose_role_change(
        &self,
        lab_id: &str,
        member_id: &str,
        role: &str,
    ) -> Result<ScienceOperation, ScienceError> {
        self.propose_role_change_with_actor(lab_id, member_id, role, None)
    }

    pub fn propose_role_change_with_actor(
        &self,
        lab_id: &str,
        member_id: &str,
        role: &str,
        proposed_by: Option<&str>,
    ) -> Result<ScienceOperation, ScienceError> {
        let lab = self.get_lab(lab_id)?;
        self.ensure_lab_writable(
            &lab,
            "Role updates are only enabled on local rooms (e.g. 'mol-local-draft-lab').",
        )?;
        let clean_member = member_id.trim();
        if clean_member.is_empty() || clean_member.len() > 120 {
            return Err(ScienceError::InvalidState(
                "memberId must be 1..=120 characters".into(),
            ));
        }
        let target = MoleculeRole::parse_delegable_target(role)?;
        let mut op = ScienceOperation::new_prepared(
            ScienceOpKind::MoleculeRoleChange,
            SciencePrivacyProfile::Publish,
            ScienceIdentityKind::MoleculeApiCredential,
            format!("mol-role-{}", Uuid::new_v4()),
            sha256_hex_bytes(format!("{lab_id}|{clean_member}|{target:?}").as_bytes()),
            format!("Molecule role proposal · {clean_member} -> {target:?} in {lab_id}"),
            format!("Owner approval required to set role {target:?} for {clean_member} in Lab {lab_id}"),
            None,
        );
        op.target_lab_id = Some(lab_id.into());
        op.target_member_id = Some(clean_member.into());
        op.target_role = Some(target);
        op.proposed_by = Self::clean_actor(proposed_by);
        ScienceOpJournal::open_live(&self.data_dir)?.upsert(op)
    }

    fn remove_staged_file_if_owned(&self, path: &Path) {
        let staging_root = self.data_dir.join("science").join("staging");
        if path.starts_with(&staging_root)
            && reject_any_symlink_in_path(path).is_ok()
            && path.is_file()
        {
            let _ = fs::remove_file(path);
        }
    }

    fn cleanup_consumed_stage(&self, stage_id: &str) {
        if let Ok(removed) = self
            .journal::<Vec<StagedSciencePayload>>("staged-uploads.json")
            .mutate(|all| {
                let mut paths = Vec::new();
                all.retain(|entry| {
                    if entry.stage_id == stage_id {
                        paths.push(entry.staged_path.clone());
                        false
                    } else {
                        true
                    }
                });
                Ok(paths)
            })
        {
            for path in removed {
                self.remove_staged_file_if_owned(&path);
            }
        }
    }

    fn cleanup_stage_if_unreferenced(
        &self,
        journal: &ScienceOpJournal,
        exclude_op_id: Uuid,
        stage_id: &str,
    ) {
        let still_referenced = journal.list().iter().any(|other| {
            other.op_id != exclude_op_id
                && other.stage_id.as_deref() == Some(stage_id)
                && matches!(other.phase, ScienceOpPhase::Prepared | ScienceOpPhase::Approved)
        });
        if !still_referenced {
            self.cleanup_consumed_stage(stage_id);
        }
    }

    fn open_op_journal_and_ledger(
        &self,
        op_id: Uuid,
    ) -> Result<(ScienceOpJournal, Option<SpendLedger>), ScienceError> {
        let journal = ScienceOpJournal::open_live(&self.data_dir)?;
        let needs_ledger = journal
            .get(op_id)
            .and_then(|o| o.spend_reservation_id)
            .is_some();
        let ledger = needs_ledger
            .then(|| SpendLedger::open_live(Some(self.data_dir.join("spend-ledger.json")), 200));
        Ok((journal, ledger))
    }

    fn mark_op_completed(
        journal: &mut ScienceOpJournal,
        op_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<ScienceOperation, ScienceError> {
        journal.mutate_op_locked(op_id, |slot| {
            slot.phase = ScienceOpPhase::Completed;
            slot.action_outcome = ScienceOutcomeTrack::Confirmed;
            slot.updated_at = now;
            Ok(true)
        })
    }

    pub fn cancel_op_with_ledger(&self, op_id: Uuid) -> Result<ScienceOperation, ScienceError> {
        let (mut journal, mut ledger) = self.open_op_journal_and_ledger(op_id)?;
        let op = journal.cancel_op(op_id, ledger.as_mut())?;
        if op.kind == ScienceOpKind::MoleculeStageUpload
            && let Some(ref sid) = op.stage_id
        {
            self.cleanup_stage_if_unreferenced(&journal, op.op_id, sid);
        }
        Ok(op)
    }

    pub fn reconcile_op_with_ledger(
        &self,
        op_id: Uuid,
        remote_completed: Option<bool>,
        tx_hash: Option<String>,
        via_mcp: bool,
    ) -> Result<ScienceOperation, ScienceError> {
        let (mut journal, mut ledger) = self.open_op_journal_and_ledger(op_id)?;
        journal.reconcile_op(op_id, remote_completed, tx_hash, via_mcp, ledger.as_mut())
    }

    /// Human-only approval binding exact SHA-256, then applying local-draft data-room or role changes.
    /// Runs ALL pre-checks BEFORE mutating `ops-journal.json` so rejected calls never
    /// leave forbidden or drifted operations persisted as `Approved`.
    pub fn approve_and_apply_op(
        &self,
        op_id: Uuid,
        expected_sha: &str,
        human_ok: bool,
        via_agent: bool,
    ) -> Result<ScienceOperation, ScienceError> {
        let mut journal = ScienceOpJournal::open_live(&self.data_dir)?;
        let preview = journal.require_op(op_id)?;
        if via_agent || !human_ok {
            return Err(ScienceError::ApprovalRequired(
                "Human review of exact immutable payload is required.".into(),
            ));
        }
        if preview.privacy_profile == SciencePrivacyProfile::Legal {
            return Err(ScienceError::LegalNonDelegable(
                "Legal acts require human browser handoff.".into(),
            ));
        }
        if preview.phase != ScienceOpPhase::Prepared {
            return Err(ScienceError::InvalidState(format!(
                "cannot approve op in phase {:?}",
                preview.phase
            )));
        }
        if !preview
            .payload_sha256
            .eq_ignore_ascii_case(expected_sha.trim())
        {
            return Err(ScienceError::ApprovalRequired(
                "Staged payload hash changed; re-review first.".into(),
            ));
        }

        // Pre-validate all domain-specific invariants BEFORE persisting `Approved` to disk.
        let mut verified_local_stage: Option<(String, StagedSciencePayload)> = None;
        let mut verified_role_apply: Option<(String, String, MoleculeRole)> = None;
        match preview.kind {
            ScienceOpKind::MoleculeStageUpload => {
                if preview
                    .target_visibility
                    .as_deref()
                    .is_some_and(|v| v.eq_ignore_ascii_case("privateEncryptedLocally"))
                    && !UnverifiedProtocolEnvelope.is_upstream_verified()
                {
                    return Err(ScienceError::UpstreamCryptoSpecRequired(
                        "Cannot apply PrivateEncryptedLocally upload before MoleculeEnvelope spec is verified.".into(),
                    ));
                }
                if let (Some(lab_id), Some(stage_id)) =
                    (preview.target_lab_id.clone(), preview.stage_id.clone())
                {
                    let lab = self.get_lab(&lab_id)?;
                    if lab.category == "localDraft" {
                        let staged = self
                            .journal::<Vec<StagedSciencePayload>>("staged-uploads.json")
                            .load_read_only()
                            .unwrap_or_default()
                            .into_iter()
                            .find(|s| s.stage_id == stage_id)
                            .ok_or_else(|| {
                                ScienceError::InvalidState(format!(
                                    "staged upload '{stage_id}' missing during commit"
                                ))
                            })?;
                        if !staged
                            .frozen_sha256
                            .eq_ignore_ascii_case(&preview.payload_sha256)
                        {
                            return Err(ScienceError::ApprovalRequired(
                                "Staged payload hash drifted before local commit.".into(),
                            ));
                        }
                        reject_any_symlink_in_path(&staged.staged_path)?;
                        let disk_bytes = fs::read(&staged.staged_path).map_err(|e| {
                            ScienceError::InvalidState(format!(
                                "staged payload file missing or unreadable during commit: {e}"
                            ))
                        })?;
                        let actual_disk_sha = sha256_hex_bytes(&disk_bytes);
                        if !actual_disk_sha.eq_ignore_ascii_case(&preview.payload_sha256) {
                            return Err(ScienceError::ApprovalRequired(
                                "Staged file bytes on disk changed since review; re-stage before approving.".into(),
                            ));
                        }
                        verified_local_stage = Some((lab_id, staged));
                    } else {
                        self.ensure_lab_writable(&lab, "Use a local room to commit files.")?;
                    }
                }
            }
            ScienceOpKind::MoleculeRoleChange => {
                if let (Some(lab_id), Some(member_id), Some(role)) = (
                    preview.target_lab_id.clone(),
                    preview.target_member_id.clone(),
                    preview.target_role,
                ) {
                    if role == MoleculeRole::Owner {
                        return Err(ScienceError::LegalNonDelegable(
                            "Lab ownership transfer is strictly non-delegable.".into(),
                        ));
                    }
                    let lab = self.get_lab(&lab_id)?;
                    if lab.category != "localDraft" {
                        return Err(ScienceError::UnverifiedContract(
                            "Remote Molecule lab role updates are read-only until verified against an official Molecule deployment registry.".into(),
                        ));
                    }
                    verified_role_apply = Some((lab_id, member_id, role));
                }
            }
            _ => {}
        }

        // All pre-checks succeeded; atomically transition Prepared -> Approved under file lock.
        let mut op = journal.approve_op(op_id, expected_sha, human_ok, via_agent)?;
        if let Some((lab_id, staged)) = verified_local_stage {
            let (visibility, enc_label, encrypted_locally) = FileVisibility::from_remote_metadata(
                op.target_visibility.as_deref(),
                false,
                None,
            );
            let badge = op
                .proposed_by
                .as_ref()
                .map(|p| format!("Agent Contribution · {p}"));
            let author = if op.proposed_by.is_some() {
                "Molecule Agent Contributor (Owner-Approved)".to_string()
            } else {
                "Cloak User (Human Owner)".to_string()
            };
            let now = Utc::now();
            let baseline_ver = baseline_lab_files(&lab_id)
                .into_iter()
                .find(|b| b.path.eq_ignore_ascii_case(&staged.file_name))
                .map(|b| b.version)
                .unwrap_or(0);
            let committed = self
                .journal::<Vec<LabFileEntry>>("lab-files.json")
                .mutate(|files| {
                    if let Some(existing) = files.iter_mut().find(|f| {
                        f.lab_id == lab_id && f.path.eq_ignore_ascii_case(&staged.file_name)
                    }) {
                        existing.version = existing.version.saturating_add(1);
                        existing.size_bytes = staged.size_bytes as u64;
                        existing.content_sha256 = staged.frozen_sha256.clone();
                        existing.visibility = visibility;
                        existing.encrypted_locally = encrypted_locally;
                        existing.is_zero_knowledge = false;
                        existing.encryption_label = enc_label.into();
                        existing.agent_contribution_badge = badge.clone();
                        Ok(existing.clone())
                    } else {
                        let entry = LabFileEntry {
                            file_id: format!(
                                "file-{}",
                                &Uuid::new_v4().simple().to_string()[..12]
                            ),
                            lab_id: lab_id.clone(),
                            path: staged.file_name.clone(),
                            version: baseline_ver.saturating_add(1),
                            size_bytes: staged.size_bytes as u64,
                            content_sha256: staged.frozen_sha256.clone(),
                            visibility,
                            encrypted_locally,
                            is_zero_knowledge: false,
                            encryption_label: enc_label.into(),
                            agent_contribution_badge: badge.clone(),
                        };
                        files.insert(0, entry.clone());
                        Ok(entry)
                    }
                })
                .map_err(|e| ScienceError::JournalPersistence(e.to_string()))?;
            self.journal::<Vec<LabProvenanceRecord>>("lab-provenance.json")
                .mutate(|records| {
                    let rev = LabFileRevision {
                        version: committed.version,
                        content_sha256: committed.content_sha256.clone(),
                        size_bytes: committed.size_bytes,
                        author_identity: author.clone(),
                        agent_contribution_badge: badge.clone(),
                        service_model_provenance: op.proposed_by.clone(),
                        recorded_at: now,
                    };
                    if let Some(rec) = records
                        .iter_mut()
                        .find(|r| r.file_id == committed.file_id)
                    {
                        rec.latest_version = committed.version;
                        rec.author_identity = author.clone();
                        rec.agent_contribution_badge = badge.clone();
                        rec.service_model_provenance = op.proposed_by.clone();
                        rec.revisions.insert(0, rev);
                    } else {
                        records.insert(
                            0,
                            LabProvenanceRecord {
                                file_id: committed.file_id.clone(),
                                lab_id: lab_id.clone(),
                                path: committed.path.clone(),
                                latest_version: committed.version,
                                author_identity: author,
                                agent_contribution_badge: badge,
                                service_model_provenance: op.proposed_by.clone(),
                                citations: vec![format!("sha256:{}", committed.content_sha256)],
                                revisions: vec![rev],
                            },
                        );
                    }
                    Ok(())
                })
                .map_err(|e| ScienceError::JournalPersistence(e.to_string()))?;
            let consumed_stage = staged.stage_id.clone();
            op = Self::mark_op_completed(&mut journal, op_id, now)?;
            self.cleanup_stage_if_unreferenced(&journal, op_id, &consumed_stage);
            return Ok(op);
        }
        if let Some((lab_id, member_id, role)) = verified_role_apply {
            let now = Utc::now();
            self.journal::<Vec<LabRoleAssignment>>("lab-roles.json")
                .mutate(|roles| {
                    if let Some(slot) = roles.iter_mut().find(|r| {
                        r.lab_id == lab_id && r.member_id.eq_ignore_ascii_case(&member_id)
                    }) {
                        slot.role = role;
                        slot.updated_at = now;
                    } else {
                        roles.push(LabRoleAssignment {
                            lab_id: lab_id.clone(),
                            member_id: member_id.clone(),
                            role,
                            assigned_by: "Cloak User (Human Owner)".into(),
                            updated_at: now,
                        });
                    }
                    Ok(())
                })
                .map_err(|e| ScienceError::JournalPersistence(e.to_string()))?;
            return Self::mark_op_completed(&mut journal, op_id, now);
        }
        Ok(op)
    }

    pub fn stage_openlabs_post(
        &self,
        title: &str,
        body: &str,
        citations: Vec<String>,
        private_corpus: &[(String, String)],
    ) -> Result<OpenLabsPostDraft, ScienceError> {
        let clean_title = title.trim();
        let clean_body = body.trim();
        if clean_title.is_empty() || clean_body.is_empty() {
            return Err(ScienceError::InvalidState(
                "OpenLabs post title and body are required".into(),
            ));
        }
        if clean_title.len() + clean_body.len() > 256 * 1024 {
            return Err(ScienceError::InvalidState(
                "OpenLabs post draft exceeds 256 KiB cap".into(),
            ));
        }
        let combined = format!("{clean_title}\n{clean_body}");
        validate_scientific_safety_request(&BioResearchRequest {
            question: combined,
            query_kind: "evidenceSynthesis".into(),
            raw_capability_override: None,
        })?;
        let clean_cites = Self::clean_citations(citations);
        let cite_section = if clean_cites.is_empty() {
            String::new()
        } else {
            format!("\n\nReferences:\n- {}", clean_cites.join("\n- "))
        };
        let canonical = format!("# {clean_title}\n\n{clean_body}{cite_section}");
        let leak_scan =
            scan_for_disclosure(canonical.as_bytes(), &self.config.private_terms, private_corpus);
        let frozen_sha256 = sha256_hex_bytes(canonical.as_bytes());
        let ready = leak_scan.secret_count == 0
            && leak_scan.private_term_hits.is_empty()
            && leak_scan.corpus_overlap_hits.is_empty();
        let draft = OpenLabsPostDraft {
            draft_id: format!("ol-draft-{}", &Uuid::new_v4().simple().to_string()[..12]),
            title: clean_title.into(),
            body: clean_body.into(),
            citations: clean_cites,
            frozen_sha256: frozen_sha256.clone(),
            ready_for_review: ready,
            disclosure: DisclosurePreview {
                destination: "OpenLabs Public Post (Browser Handoff)".into(),
                privacy_profile: SciencePrivacyProfile::Publish,
                payload_sha256: frozen_sha256,
                byte_len: canonical.len(),
                exact_preview: canonical.chars().take(4_000).collect(),
                leak_scan,
                metadata_scrubbed: None,
                reversible: false,
            },
            browser_url: "https://openlabs.bio".into(),
            created_at: Utc::now(),
        };
        self.mutate_journal::<Vec<OpenLabsPostDraft>, _>("staged-openlabs.json", |all| {
            all.insert(0, draft.clone());
            all.truncate(MAX_OPENLABS_DRAFTS);
            Ok(())
        })?;
        Ok(draft)
    }

    pub fn list_openlabs_drafts(&self) -> Vec<OpenLabsPostDraft> {
        self.journal::<Vec<OpenLabsPostDraft>>("staged-openlabs.json")
            .load_read_only()
            .unwrap_or_default()
    }

    pub fn propose_openlabs_post(
        &self,
        draft_id: &str,
        proposed_by: Option<&str>,
    ) -> Result<ScienceOperation, ScienceError> {
        let draft = self
            .list_openlabs_drafts()
            .into_iter()
            .find(|d| d.draft_id == draft_id)
            .ok_or_else(|| {
                ScienceError::InvalidState(format!("OpenLabs draft '{draft_id}' not found"))
            })?;
        if !draft.ready_for_review {
            return Err(ScienceError::DisclosureBlocked(
                "OpenLabs draft blocked by Two-Way Disclosure Firewall.".into(),
            ));
        }
        let mut op = ScienceOperation::new_prepared(
            ScienceOpKind::StageOpenLabsPost,
            SciencePrivacyProfile::Publish,
            ScienceIdentityKind::BioServiceIdentity,
            format!("openlabs-post-{draft_id}"),
            draft.frozen_sha256.clone(),
            format!("OpenLabs post draft · {}", draft.title),
            format!(
                "Human review required before copying frozen draft (sha256:{}) to OpenLabs in browser.",
                draft.frozen_sha256
            ),
            None,
        );
        op.stage_id = Some(draft_id.into());
        op.proposed_by = Self::clean_actor(proposed_by);
        ScienceOpJournal::open_live(&self.data_dir)?.upsert(op)
    }

    pub fn list_launches(&self) -> Vec<BioLaunchListing> {
        let watched: Vec<String> = self
            .journal::<Vec<String>>("launch-watchlist.json")
            .load_read_only()
            .unwrap_or_default();
        baseline_launch_listings()
            .into_iter()
            .map(|mut item| {
                item.watched = watched.iter().any(|id| id == &item.launch_id);
                item
            })
            .collect()
    }

    pub fn toggle_launch_watchlist(
        &self,
        launch_id: &str,
    ) -> Result<Vec<BioLaunchListing>, ScienceError> {
        let valid = baseline_launch_listings()
            .iter()
            .any(|l| l.launch_id == launch_id);
        if !valid {
            return Err(ScienceError::InvalidState(format!(
                "Bio Launchpad listing '{launch_id}' not found"
            )));
        }
        self.mutate_journal::<Vec<String>, _>("launch-watchlist.json", |list| {
            if let Some(pos) = list.iter().position(|x| x == launch_id) {
                list.remove(pos);
            } else {
                list.push(launch_id.to_string());
            }
            Ok(())
        })?;
        Ok(self.list_launches())
    }

    pub fn propose_launch_action(
        &self,
        launch_id: &str,
        action: &str,
        contract_override: Option<&str>,
        chain_id_override: Option<u64>,
    ) -> Result<ScienceOperation, ScienceError> {
        let clean_action = action.trim();
        if clean_action.is_empty() {
            return Err(ScienceError::InvalidState(
                "launch action is required".into(),
            ));
        }
        if let Some(addr) = contract_override {
            let cid = chain_id_override.unwrap_or(8453);
            verify_manifest_contract(cid, addr, true)?;
        }
        let listing = self
            .list_launches()
            .into_iter()
            .find(|l| l.launch_id == launch_id)
            .ok_or_else(|| {
                ScienceError::InvalidState(format!("Bio Launchpad listing '{launch_id}' not found"))
            })?;
        verify_manifest_contract(listing.chain_id, &listing.contract_address, true)?;
        let op = ScienceOperation::new_prepared(
            ScienceOpKind::LaunchpadAction,
            SciencePrivacyProfile::Financial,
            ScienceIdentityKind::CloakWallet,
            format!("bio-launch-{launch_id}-{clean_action}"),
            sha256_hex_bytes(
                format!("{launch_id}|{clean_action}|{}", listing.contract_address).as_bytes(),
            ),
            format!("Bio Launchpad · {clean_action} on {}", listing.name),
            format!("Human Touch ID + SpendGuard approval required for {clean_action}."),
            None,
        );
        ScienceOpJournal::open_live(&self.data_dir)?.upsert(op)
    }

    pub fn inspect_tokenization(
        &self,
        target_id: Option<&str>,
    ) -> Result<Vec<MoleculeTokenizationInspection>, ScienceError> {
        let mut all = baseline_tokenization_inspections();
        if let Some(id) = target_id.map(str::trim).filter(|s| !s.is_empty()) {
            all.retain(|t| t.target_id.eq_ignore_ascii_case(id));
            if all.is_empty() {
                return Err(ScienceError::InvalidState(format!(
                    "tokenization target '{id}' not found"
                )));
            }
        }
        Ok(all)
    }

    pub fn propose_tokenization(
        &self,
        lab_id: &str,
        summary: &str,
        accept_legal_terms: bool,
        proposed_by: Option<&str>,
    ) -> Result<ScienceOperation, ScienceError> {
        if accept_legal_terms {
            return Err(ScienceError::LegalNonDelegable(
                "Agents cannot accept legal terms, assign IP, or execute tokenization.".into(),
            ));
        }
        let lab = self.get_lab(lab_id)?;
        let clean = summary.trim();
        let label = if clean.is_empty() {
            format!("Browser handoff review for {}", lab.name)
        } else {
            clean.chars().take(240).collect()
        };
        let mut op = ScienceOperation::new_prepared(
            ScienceOpKind::MoleculeTokenizationProposal,
            SciencePrivacyProfile::Legal,
            ScienceIdentityKind::CloakUser,
            format!("mol-tokenize-{lab_id}-{}", Uuid::new_v4()),
            sha256_hex_bytes(format!("{lab_id}|{label}").as_bytes()),
            format!("Molecule tokenization handoff · {}", lab.name),
            format!(
                "{RIGHTS_INTERPRETATION_NOT_COMPUTED}. Open https://app.molecule.xyz in your browser to review legal documents directly."
            ),
            None,
        );
        op.target_lab_id = Some(lab_id.into());
        op.proposed_by = Self::clean_actor(proposed_by);
        ScienceOpJournal::open_live(&self.data_dir)?.upsert(op)
    }

    /// Structured action-graph readiness summary so agents and UI never hit dead ends blindly.
    pub fn action_graph_readiness(&self) -> Value {
        let gate = self.network_gate();
        let labs = self.list_labs();
        let (writable, readonly): (Vec<&MoleculeLab>, Vec<&MoleculeLab>) =
            labs.iter().partition(|l| l.category == "localDraft");
        let ops = ScienceOpJournal::open_live(&self.data_dir)
            .map(|j| j.list().to_vec())
            .unwrap_or_default();
        let is_legal = |o: &ScienceOperation| o.privacy_profile == SciencePrivacyProfile::Legal;
        let pending_approval = ops.iter().filter(|o| o.phase == ScienceOpPhase::Prepared && !is_legal(o)).count();
        let pending_legal = ops.iter().filter(|o| o.phase == ScienceOpPhase::Prepared && is_legal(o)).count();
        let reconciling = ops
            .iter()
            .filter(|o| matches!(o.phase, ScienceOpPhase::Reconciling | ScienceOpPhase::ChallengeRequested))
            .count();
        let idents = self.identities();
        let configured: Vec<&str> = idents.iter().filter(|i| i.configured).map(|i| i.label.as_str()).collect();
        let missing: Vec<Value> = idents
            .iter()
            .filter(|i| !i.configured)
            .map(|i| {
                let unblock = match i.kind {
                    ScienceIdentityKind::CloakWallet => "Create or fund a wallet in Cloud & Funds when live paid writes open.",
                    ScienceIdentityKind::CloakUser => "Uses macOS Touch ID / owner sign-in.",
                    _ => "Optional: set in Work → Bio → Setup, Keys & Activity when live remote sync is needed.",
                };
                json!({ "kind": i.kind, "label": i.label, "unblock": unblock })
            })
            .collect();
        let mut next_steps: Vec<String> = Vec::new();
        if !gate.allowed {
            let why = gate.reason.as_deref().unwrap_or("Local-only mode");
            next_steps.push(format!("Outbound research preview paused ({why}). Open Settings → General → Security, or continue offline."));
        }
        if pending_approval > 0 {
            next_steps.push(format!("{pending_approval} operation(s) awaiting human Touch ID approval in Work → Bio."));
        }
        if pending_legal > 0 {
            next_steps.push(format!("{pending_legal} legal handoff item(s) require browser review at https://app.molecule.xyz."));
        }
        if reconciling > 0 {
            next_steps.push(format!(
                "{reconciling} interrupted operation(s) need reconciliation in Work → Bio or cloak_science_reconcile_op."
            ));
        }
        json!({
            "networkGate": gate,
            "envelopeVerified": UnverifiedProtocolEnvelope.is_upstream_verified(),
            "envelopeHint": concat!(
                "Use 'localConfidential' or 'public' for local rooms; ",
                "'privateEncryptedLocally' awaits upstream MoleculeEnvelope verification.",
            ),
            "writableLabIds": writable.iter().map(|l| l.lab_id.as_str()).collect::<Vec<_>>(),
            "readOnlyLabIds": readonly.iter().map(|l| l.lab_id.as_str()).collect::<Vec<_>>(),
            "pendingApprovalCount": pending_approval,
            "pendingLegalHandoffCount": pending_legal,
            "reconcilingCount": reconciling,
            "configuredIdentities": configured,
            "missingIdentities": missing,
            "worksOfflineWithZeroAccountOrFunds": [
                "cloak_bio_search_research", "cloak_bio_stage_openlabs_post",
                "cloak_mol_list_labs", "cloak_mol_stage_upload", "cloak_mol_propose_upload",
                "cloak_mol_propose_role_change", "cloak_bio_list_launches", "cloak_mol_get_tokenization"
            ],
            "nextSteps": next_steps,
        })
    }

    pub fn get_op(&self, op_id: Uuid) -> Result<ScienceOperation, ScienceError> {
        ScienceOpJournal::open_live(&self.data_dir)?.require_op(op_id)
    }

    fn load_research_cache(&self) -> Vec<BiosResearchResult> {
        let cached: Vec<BiosResearchResult> = self
            .journal::<Vec<BiosResearchResult>>("research-cache.json")
            .load_read_only()
            .unwrap_or_default();
        if !cached.is_empty() {
            return cached;
        }
        vec![BiosResearchResult {
            research_id: "bio-res-sample-001".into(),
            mode: BiosResearchMode::LiteratureEvidenceOnly,
            query_kind: LiteratureQueryKind::EvidenceSynthesis,
            question: "Summarize open-access clinical biomarker concordance in published senolytic trials.".into(),
            synthesis_markdown: "Cached local research notebook entry. Save your own local literature notes or configure ResearchNetwork to preview BIOS queries.".into(),
            author_identity: "Cloak User (Local Notebook)".into(),
            peer_review_status: "Preprint (Not Peer-Reviewed)".into(),
            correctness_assessment: "Not Evaluated by Cloak".into(),
            citations: vec!["DOI:10.0000/cloak-local-placeholder".into()],
        }]
    }
}

// --- Strictly Typed Science MCP Tools (All 20 PRD Tools; Zero Arbitrary Sign/Tx Tools) ---

#[derive(Debug, Clone, Default)]
pub struct ScienceMcpContext {
    pub caller_label: Option<String>,
    pub is_remote: bool,
    pub security_profile: Option<SecurityProfile>,
    pub offline_session_enforced: Option<bool>,
    pub require_tor: Option<bool>,
    pub tor_socks_port: Option<u16>,
    pub tor_socks_unix_path: Option<String>,
    pub private_terms: Vec<String>,
    pub private_corpus: Vec<(String, String)>,
}

pub(crate) fn mcp_tool_def(name: &str, desc: &str, props: Value, req: &[&str]) -> Value {
    crate::app_platform::mcp_tool_def(name, desc, props, req, false)
}

pub(crate) fn mcp_req_str<'a>(args: &'a Value, k: &str) -> Result<&'a str, (u16, &'static str, String)> {
    args.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| (400, "invalid_request", format!("missing required string '{k}'")))
}

pub(crate) fn build_string_props(keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .map(|k| ((*k).into(), json!({"type": "string"})))
            .collect(),
    )
}

pub(crate) fn extend_unique_terms<S: AsRef<str>>(dst: &mut Vec<String>, src: impl IntoIterator<Item = S>) {
    for raw in src {
        let t = raw.as_ref().trim();
        if !t.is_empty() && !dst.iter().any(|x| x.eq_ignore_ascii_case(t)) {
            dst.push(t.into());
        }
    }
}

fn merge_arg_private_terms(cfg: &mut ScienceRuntimeConfig, args: &Value) {
    if let Some(terms) = args.get("privateTerms").and_then(Value::as_array) {
        extend_unique_terms(&mut cfg.private_terms, terms.iter().filter_map(Value::as_str));
    }
}

pub fn science_mcp_tool_definitions() -> Vec<Value> {
    let simple: &[(&str, &str, &[&str], &[&str])] = &[
        ("cloak_bio_search_research", "Search OpenLabs & local literature.", &["query"], &["query"]),
        ("cloak_bio_get_project", "Inspect an OpenLabs project.", &["projectId"], &["projectId"]),
        ("cloak_bio_get_research_result", "Fetch cached literature synthesis.", &["researchId"], &["researchId"]),
        ("cloak_bio_list_launches", "List Bio Launchpad studies (science thesis first; read-only).", &[], &[]),
        ("cloak_bio_propose_openlabs_post", "Queue staged OpenLabs draft for human review & browser handoff.", &["draftId"], &["draftId"]),
        ("cloak_mol_list_labs", "List Molecule Labs.", &[], &[]),
        ("cloak_mol_get_lab", "Inspect Molecule Lab, roles & contract evidence.", &["labId"], &["labId"]),
        ("cloak_mol_list_files", "List Molecule Lab files with honest non-ZK labels.", &["labId"], &["labId"]),
        ("cloak_mol_get_provenance", "Inspect human vs agent contributor provenance, citations & version hashes.", &["labId", "fileId"], &["labId"]),
        ("cloak_mol_get_tokenization", "Inspect Base Labs & Legacy IPNFT onchain state separately from legal rights.", &["targetId"], &[]),
        ("cloak_science_list_ops", "List durable Bio/Molecule operations.", &[], &[]),
        ("cloak_science_get_op", "Inspect one durable Bio/Molecule operation without secrets.", &["opId"], &["opId"]),
        ("cloak_science_reconcile_op", "Reconcile in-flight op without duplicate retry.", &["opId"], &["opId"]),
    ];
    let mut out: Vec<Value> = simple
        .iter()
        .map(|(n, d, p, r)| mcp_tool_def(n, d, build_string_props(p), r))
        .collect();
    out.extend([
        mcp_tool_def("cloak_bio_research", "Literature/evidence ONLY (never design or wet-lab).", json!({"question":{"type":"string"},"queryKind":{"type":"string","enum":["papers","patents","clinicalTrials","publicDatabase","evidenceSynthesis"]}}), &["question"]),
        mcp_tool_def("cloak_bio_stage_openlabs_post", "Stage OpenLabs post draft with Two-Way Disclosure scan & frozen SHA-256.", json!({"title":{"type":"string"},"body":{"type":"string"},"citations":{"type":"array","items":{"type":"string"}},"privateTerms":{"type":"array","items":{"type":"string"}}}), &["title", "body"]),
        mcp_tool_def("cloak_bio_propose_launch_action", "Prepare Launchpad intent (blocks unverified contracts automatically; never signs).", json!({"launchId":{"type":"string"},"action":{"type":"string"},"contractAddress":{"type":"string"},"chainId":{"type":"integer"}}), &["launchId", "action"]),
        mcp_tool_def("cloak_mol_stage_upload", "Stage upload: reject symlinks, scan secrets/privateTerms, freeze SHA-256.", json!({"labId":{"type":"string"},"fileName":{"type":"string"},"mimeType":{"type":"string"},"sourcePath":{"type":"string"},"inlineContent":{"type":"string"},"privateTerms":{"type":"array","items":{"type":"string"}}}), &["labId", "fileName"]),
        mcp_tool_def("cloak_mol_propose_upload", "Queue staged Molecule upload for human review.", json!({"labId":{"type":"string"},"stageId":{"type":"string"},"visibility":{"type":"string","enum":["localConfidential","public","privateEncryptedLocally"]}}), &["labId", "stageId"]),
        mcp_tool_def("cloak_mol_propose_role_change", "Propose Contributor/Viewer/AgentContributor role (Owner non-delegable).", json!({"labId":{"type":"string"},"memberId":{"type":"string"},"role":{"type":"string","enum":["contributor","viewer","agentContributor"]}}), &["labId", "memberId", "role"]),
        mcp_tool_def("cloak_mol_propose_tokenization", "Queue human browser-handoff tokenization proposal (cannot accept legal terms).", json!({"labId":{"type":"string"},"summary":{"type":"string"},"acceptLegalTerms":{"type":"boolean"}}), &["labId"]),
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
    let str_vec = |k: &str| -> Vec<String> {
        args.get(k)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default()
    };
    ScienceOpJournal::recover_once_per_boot(data_dir).map_err(err)?;
    let mut ctrl = ScienceController::open(data_dir).map_err(err)?;
    let eff_sp = ctx.security_profile.unwrap_or(ctrl.config.security_profile);
    let eff_off = match ctx.offline_session_enforced {
        Some(live_off) => live_off,
        None => ctrl.config.offline_session_enforced,
    };
    let eff_port = ctx.tor_socks_port.or(ctrl.config.tor_socks_port);
    let eff_unix = ctx
        .tor_socks_unix_path
        .clone()
        .or_else(|| ctrl.config.tor_socks_unix_path.clone());
    ctrl.sync_runtime_gate(eff_sp, eff_off, eff_port, eff_unix);
    if ctx.security_profile.is_some()
        || ctx.offline_session_enforced.is_some()
        || ctx.require_tor.is_some()
    {
        if ctx.security_profile.is_some() || ctx.offline_session_enforced.is_some() {
            ctrl.config.privacy_profile = if eff_off || eff_sp == SecurityProfile::LocalOnly {
                SciencePrivacyProfile::LocalOnly
            } else {
                SciencePrivacyProfile::ResearchNetwork
            };
            ctrl.config.allow_anon_public_reads = !eff_off && eff_sp != SecurityProfile::LocalOnly;
        }
        ctrl.config.require_tor = (eff_sp != SecurityProfile::PrivateCloud)
            || eff_off
            || ctx.require_tor.unwrap_or(ctrl.config.require_tor);
    }
    let actor = ctx.caller_label.as_deref();
    extend_unique_terms(&mut ctrl.config.private_terms, &ctx.private_terms);
    let out = match name {
        "cloak_bio_search_research" => json!({"results": ctrl.search_research(req("query")?, args.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize).map_err(err)?}),
        "cloak_bio_get_project" => json!({"project": ctrl.get_project(req("projectId")?).map_err(err)?}),
        "cloak_bio_research" => {
            merge_arg_private_terms(&mut ctrl.config, args);
            let r = BioResearchRequest {
                question: req("question")?.into(),
                query_kind: opt("queryKind").unwrap_or("papers").into(),
                raw_capability_override: opt("tool")
                    .or_else(|| opt("capability"))
                    .or_else(|| opt("workflow"))
                    .map(str::to_string),
            };
            validate_scientific_safety_request(&r).map_err(err)?;
            ctrl.preview_literature_research(&r).map_err(err)?
        }
        "cloak_bio_get_research_result" => json!({"result": ctrl.get_research_result(req("researchId")?).map_err(err)?}),
        "cloak_bio_list_launches" => json!({"launches": ctrl.list_launches()}),
        "cloak_bio_stage_openlabs_post" => {
            merge_arg_private_terms(&mut ctrl.config, args);
            json!({"draft": ctrl.stage_openlabs_post(req("title")?, req("body")?, str_vec("citations"), &ctx.private_corpus).map_err(err)?})
        }
        "cloak_bio_propose_openlabs_post" => json!({"operation": ctrl.propose_openlabs_post(req("draftId")?, actor).map_err(err)?}),
        "cloak_bio_propose_launch_action" => {
            let cid = args.get("chainId").and_then(Value::as_u64);
            json!({"operation": ctrl.propose_launch_action(req("launchId")?, req("action")?, opt("contractAddress"), cid).map_err(err)?})
        }
        "cloak_mol_list_labs" => {
            let labs = ctrl.list_labs();
            let writable_ids: Vec<&str> = labs.iter().filter(|l| l.category == "localDraft").map(|l| l.lab_id.as_str()).collect();
            json!({
                "labs": labs,
                "writableLabIds": writable_ids,
                "envelopeVerified": UnverifiedProtocolEnvelope.is_upstream_verified(),
            })
        }
        "cloak_mol_get_lab" => {
            let lab_id = req("labId")?;
            let lab = ctrl.get_lab(lab_id).map_err(err)?;
            let writable = lab.category == "localDraft";
            let blocked: Vec<&str> = if writable {
                vec![
                    "privateEncryptedLocally upload (awaiting upstream MoleculeEnvelope verification)",
                    "owner role transfer (legal non-delegable)",
                ]
            } else {
                vec![
                    "propose_upload (observed Base contract is read-only)",
                    "propose_role_change (observed Base contract is read-only)",
                    "owner role transfer (legal non-delegable)",
                ]
            };
            json!({
                "lab": lab,
                "roles": ctrl.list_roles(lab_id).map_err(err)?,
                "writableLocally": writable,
                "envelopeVerified": UnverifiedProtocolEnvelope.is_upstream_verified(),
                "blockedActions": blocked,
            })
        }
        "cloak_mol_list_files" => json!({"files": ctrl.list_files(req("labId")?).map_err(err)?}),
        "cloak_mol_get_provenance" => json!({"provenance": ctrl.get_provenance(req("labId")?, opt("fileId")).map_err(err)?}),
        "cloak_mol_get_tokenization" => json!({"inspections": ctrl.inspect_tokenization(opt("targetId")).map_err(err)?}),
        "cloak_mol_stage_upload" => {
            merge_arg_private_terms(&mut ctrl.config, args);
            json!({"staged": ctrl.stage_upload(req("labId")?, req("fileName")?, opt("mimeType").unwrap_or("text/plain"), opt("sourcePath").map(PathBuf::from).as_deref(), opt("inlineContent").map(str::as_bytes), ctx.is_remote, &ctx.private_corpus).map_err(err)?})
        }
        "cloak_mol_propose_upload" => json!({"operation": ctrl.propose_upload_with_actor(req("labId")?, req("stageId")?, opt("visibility").unwrap_or("localConfidential"), actor).map_err(err)?}),
        "cloak_mol_propose_role_change" => json!({"operation": ctrl.propose_role_change_with_actor(req("labId")?, req("memberId")?, req("role")?, actor).map_err(err)?}),
        "cloak_mol_propose_tokenization" => {
            let accept_legal = args
                .get("acceptLegalTerms")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            json!({"operation": ctrl.propose_tokenization(req("labId")?, opt("summary").unwrap_or(""), accept_legal, actor).map_err(err)?})
        }
        "cloak_science_list_ops" => json!({
            "operations": ScienceOpJournal::open_live(data_dir).map_err(err)?.list(),
            "readiness": ctrl.action_graph_readiness(),
        }),
        "cloak_science_get_op" => {
            let id = Uuid::parse_str(req("opId")?).map_err(|e| (400, "invalid_request", e.to_string()))?;
            json!({"operation": ctrl.get_op(id).map_err(err)?})
        }
        "cloak_science_reconcile_op" => {
            let id = Uuid::parse_str(req("opId")?).map_err(|e| (400, "invalid_request", e.to_string()))?;
            json!({"operation": ctrl.reconcile_op_with_ledger(id, None, None, true).map_err(err)?})
        }
        _ => return Err((400, "unknown_tool", format!("Unknown science MCP tool '{name}'"))),
    };
    Ok(sanitize_mcp_json(out))
}

// --- Shared Cross-OS Action Dispatcher (macOS FFI + Windows/Linux Tauri) ---

#[derive(Debug, Clone)]
pub struct ScienceActionPolicy {
    pub security_profile: SecurityProfile,
    pub offline_session_enforced: bool,
    pub require_tor: Option<bool>,
    pub allow_anon_public_reads: Option<bool>,
    pub tor_socks_port: Option<u16>,
    pub tor_socks_unix_path: Option<String>,
    pub private_terms: Vec<String>,
    pub private_corpus: Vec<(String, String)>,
    pub allow_param_gate: bool,
    pub allow_param_corpus: bool,
    pub human_confirmed_override: Option<bool>,
}

impl Default for ScienceActionPolicy {
    fn default() -> Self {
        Self {
            security_profile: SecurityProfile::LocalOnly,
            offline_session_enforced: false,
            require_tor: None,
            allow_anon_public_reads: None,
            tor_socks_port: None,
            tor_socks_unix_path: None,
            private_terms: Vec::new(),
            private_corpus: Vec::new(),
            allow_param_gate: false,
            allow_param_corpus: false,
            human_confirmed_override: None,
        }
    }
}

pub(crate) fn action_req_str<'a>(params: &'a Value, key: &str) -> Result<&'a str, ScienceError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ScienceError::InvalidState(format!("{key} is required")))
}

pub(crate) fn action_opt_str<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn action_str_vec(params: &Value, key: &str) -> Vec<String> {
    params
        .get(key)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn action_private_corpus(
    params: &Value,
    policy: &ScienceActionPolicy,
) -> Vec<(String, String)> {
    if !policy.allow_param_corpus {
        return policy.private_corpus.clone();
    }
    let mut out = policy.private_corpus.clone();
    if let Some(arr) = params.get("privateCorpus").and_then(Value::as_array) {
        for pair in arr {
            let Some(items) = pair.as_array() else {
                continue;
            };
            if let (Some(label), Some(text)) = (
                items.first().and_then(Value::as_str),
                items.get(1).and_then(Value::as_str),
            ) {
                out.push((label.to_string(), text.to_string()));
            }
        }
    }
    out
}

pub(crate) fn action_json_val<T: Serialize>(value: T) -> Result<Value, ScienceError> {
    serde_json::to_value(value).map_err(|e| ScienceError::JournalPersistence(e.to_string()))
}

pub fn dispatch_science_action(
    data_dir: &Path,
    op: &str,
    params: &Value,
    policy: &ScienceActionPolicy,
) -> Result<Value, ScienceError> {
    let _ = ScienceOpJournal::recover_once_per_boot(data_dir);
    let open_ctrl = || ScienceController::open(data_dir);
    let merge_terms = |ctrl: &mut ScienceController| {
        extend_unique_terms(&mut ctrl.config.private_terms, &policy.private_terms);
        extend_unique_terms(
            &mut ctrl.config.private_terms,
            action_str_vec(params, "privateTerms"),
        );
    };
    let apply_gate = |cfg: &mut ScienceRuntimeConfig| {
        cfg.security_profile = policy.security_profile;
        cfg.offline_session_enforced = policy.offline_session_enforced;
        if let Some(req_tor) = policy.require_tor {
            cfg.require_tor = req_tor;
        }
        if let Some(anon) = policy.allow_anon_public_reads {
            cfg.allow_anon_public_reads = anon;
        }
        cfg.tor_socks_port = policy.tor_socks_port;
        cfg.tor_socks_unix_path = policy.tor_socks_unix_path.clone();
        if policy.allow_param_gate {
            if let Some(pp) = params
                .get("privacyProfile")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
            {
                cfg.privacy_profile = pp;
            }
            if let Some(req_tor) = params.get("requireTor").and_then(Value::as_bool) {
                cfg.require_tor = req_tor;
            }
            if let Some(anon) = params.get("allowAnonPublicReads").and_then(Value::as_bool) {
                cfg.allow_anon_public_reads = anon;
            }
            if let Some(port) = params
                .get("torSocksPort")
                .and_then(Value::as_u64)
                .and_then(|v| u16::try_from(v).ok())
            {
                cfg.tor_socks_port = Some(port);
            }
            if let Some(unix) = action_opt_str(params, "torSocksUnixPath") {
                cfg.tor_socks_unix_path = Some(unix.to_string());
            }
        } else {
            cfg.privacy_profile = if cfg.offline_session_enforced
                || cfg.security_profile == SecurityProfile::LocalOnly
            {
                SciencePrivacyProfile::LocalOnly
            } else {
                SciencePrivacyProfile::ResearchNetwork
            };
            cfg.allow_anon_public_reads =
                !cfg.offline_session_enforced && cfg.security_profile != SecurityProfile::LocalOnly;
        }
    };
    let parse_op_id = || {
        Uuid::parse_str(action_req_str(params, "opId")?)
            .map_err(|e| ScienceError::InvalidState(e.to_string()))
    };
    let bool_param = |k: &str, def: bool| params.get(k).and_then(Value::as_bool).unwrap_or(def);
    match op {
        "science.snapshot" | "science.update_config" => {
            let mut ctrl = open_ctrl()?;
            apply_gate(&mut ctrl.config);
            if op == "science.update_config" {
                ctrl.save_config()?;
            }
            action_json_val(ctrl.snapshot()?)
        }
        "bio.preview_research" => {
            let mut ctrl = open_ctrl()?;
            apply_gate(&mut ctrl.config);
            merge_terms(&mut ctrl);
            let req = BioResearchRequest {
                question: action_req_str(params, "question")?.into(),
                query_kind: action_opt_str(params, "queryKind")
                    .unwrap_or("papers")
                    .into(),
                raw_capability_override: action_opt_str(params, "tool")
                    .or_else(|| action_opt_str(params, "capability"))
                    .map(str::to_string),
            };
            ctrl.preview_literature_research(&req)
        }
        "bio.save_research_note" => action_json_val(open_ctrl()?.save_research_note(
            action_req_str(params, "question")?,
            action_opt_str(params, "queryKind").unwrap_or("papers"),
            action_opt_str(params, "synthesisMarkdown").unwrap_or(""),
            action_str_vec(params, "citations"),
            action_opt_str(params, "peerReviewStatus"),
        )?),
        "bio.delete_research_note" => Ok(json!({
            "deleted": open_ctrl()?.delete_research_note(action_req_str(params, "researchId")?)?
        })),
        "bio.stage_openlabs_post" => {
            let mut ctrl = open_ctrl()?;
            merge_terms(&mut ctrl);
            let corpus = action_private_corpus(params, policy);
            action_json_val(ctrl.stage_openlabs_post(
                action_req_str(params, "title")?,
                action_req_str(params, "body")?,
                action_str_vec(params, "citations"),
                &corpus,
            )?)
        }
        "bio.propose_openlabs_post" => action_json_val(
            open_ctrl()?.propose_openlabs_post(action_req_str(params, "draftId")?, None)?,
        ),
        "bio.toggle_launch_watchlist" => Ok(json!({
            "launches": open_ctrl()?.toggle_launch_watchlist(action_req_str(params, "launchId")?)?
        })),
        "molecule.create_local_lab" => action_json_val(open_ctrl()?.create_local_lab(
            action_req_str(params, "name")?,
            action_opt_str(params, "summary").unwrap_or(""),
        )?),
        "molecule.list_files" => {
            let ctrl = open_ctrl()?;
            let lab_id = action_req_str(params, "labId")?;
            Ok(json!({
                "files": ctrl.list_files(lab_id)?,
                "roles": ctrl.list_roles(lab_id)?,
                "provenance": ctrl.get_provenance(lab_id, None)?,
            }))
        }
        "molecule.get_provenance" => {
            let prov = open_ctrl()?.get_provenance(
                action_req_str(params, "labId")?,
                action_opt_str(params, "fileId"),
            )?;
            Ok(json!({ "provenance": prov }))
        }
        "molecule.get_tokenization" => Ok(json!({
            "inspections": open_ctrl()?.inspect_tokenization(action_opt_str(params, "targetId"))?
        })),
        "molecule.stage_upload" => {
            let mut ctrl = open_ctrl()?;
            merge_terms(&mut ctrl);
            let corpus = action_private_corpus(params, policy);
            let is_remote = if policy.allow_param_gate {
                bool_param("isRemote", false)
            } else {
                false
            };
            action_json_val(
                ctrl.stage_upload(
                    action_req_str(params, "labId")?,
                    action_req_str(params, "fileName")?,
                    action_opt_str(params, "mimeType").unwrap_or("text/plain"),
                    action_opt_str(params, "sourcePath")
                        .map(PathBuf::from)
                        .as_deref(),
                    params
                        .get("inlineContent")
                        .and_then(Value::as_str)
                        .map(str::as_bytes),
                    is_remote,
                    &corpus,
                )?,
            )
        }
        "molecule.propose_upload" => action_json_val(open_ctrl()?.propose_upload(
            action_req_str(params, "labId")?,
            action_req_str(params, "stageId")?,
            action_opt_str(params, "visibility").unwrap_or("localConfidential"),
        )?),
        "molecule.propose_role_change" => action_json_val(open_ctrl()?.propose_role_change(
            action_req_str(params, "labId")?,
            action_req_str(params, "memberId")?,
            action_req_str(params, "role")?,
        )?),
        "science.configure_identity" => {
            let kind = ScienceIdentityKind::parse(action_req_str(params, "kind")?)?;
            action_json_val(
                open_ctrl()?.configure_identity(kind, action_req_str(params, "secret")?)?,
            )
        }
        "science.clear_identity" => {
            let kind = ScienceIdentityKind::parse(action_req_str(params, "kind")?)?;
            action_json_val(open_ctrl()?.clear_identity(kind)?)
        }
        "science.mcp_tools" => Ok(json!({ "tools": science_mcp_tool_definitions() })),
        "science.approve_op" => {
            let human_ok = policy
                .human_confirmed_override
                .unwrap_or_else(|| bool_param("humanConfirmed", false));
            action_json_val(open_ctrl()?.approve_and_apply_op(
                parse_op_id()?,
                action_req_str(params, "expectedPayloadSha256")?,
                human_ok,
                false,
            )?)
        }
        "science.cancel_op" => action_json_val(open_ctrl()?.cancel_op_with_ledger(parse_op_id()?)?),
        "science.reconcile_op" => action_json_val(open_ctrl()?.reconcile_op_with_ledger(
            parse_op_id()?,
            params.get("remoteCompleted").and_then(Value::as_bool),
            action_opt_str(params, "txHash").map(str::to_string),
            false,
        )?),
        "science.verify_contract" => {
            let chain_id = params
                .get("chainId")
                .and_then(Value::as_u64)
                .ok_or_else(|| ScienceError::InvalidState("chainId is required".into()))?;
            action_json_val(verify_manifest_contract(
                chain_id,
                action_req_str(params, "address")?,
                bool_param("requireWrite", false),
            )?)
        }
        _ => Err(ScienceError::InvalidState(format!(
            "unsupported science op: {op}"
        ))),
    }
}
