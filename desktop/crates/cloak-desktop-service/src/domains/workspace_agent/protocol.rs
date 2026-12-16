//! Nanocode Wire Protocol v1, chunked large-document reassembly, windowed Stop-priority
//! backpressure, and Pi worker launch contract stripping all dangerous defaults (`PRD §6-§7`).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{self, Read, Write};
use thiserror::Error;

/// Negotiated wire protocol version for host <-> `cloak-agent` worker pipes.
pub const PROTOCOL_VERSION: u32 = 1;

/// Default maximum UTF-8 JSON payload per 4-byte big-endian length-prefixed frame (1 MiB).
pub const DEFAULT_MAX_FRAME_BYTES: usize = 1024 * 1024;

/// Maximum raw byte slice carried per chunked large-document message (256 KiB).
pub const MAX_CHUNK_BYTES: usize = 256 * 1024;

/// Maximum assembled chunked document size before rejection (8 MiB).
pub const MAX_ASSEMBLED_DOC_BYTES: usize = 8 * 1024 * 1024;

/// Session-only neutral model alias passed to Pi so local Gemma/Qwen/Llama names never
/// trigger Pi's heuristic Google/provider protocol routing (`PRD §7.2`).
pub const WORKER_NEUTRAL_MODEL_ALIAS: &str = "cloak-local-model";

/// Maximum subtask delegation depth supported in v1 (`PRD §7.1`).
pub const MAX_SUBTASK_DELEGATION_DEPTH: u8 = 1;

/// Fixed immutable worker profile chosen at process spawn (`--profile`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerProfile {
    ProjectAgent,
    SelectPassages,
}

impl WorkerProfile {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProjectAgent => "project_agent",
            Self::SelectPassages => "select_passages",
        }
    }

    /// Strict allowlist of host-bridged tool names for this immutable profile.
    pub const fn baseline_tools(self) -> &'static [&'static str] {
        match self {
            Self::ProjectAgent => &[
                "read_file",
                "propose_patch",
                "list_files",
                "search_files",
                "vcs_status_readonly",
                "code_mode_eval",
                "delegate_subtask",
            ],
            Self::SelectPassages => &["read_passages"],
        }
    }
}

/// Explicit 1:1 session-only binding from neutral Pi alias to the real answering model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelAliasBinding {
    pub session_alias: String,
    pub real_model_id: String,
    pub route_id: String,
    pub wire_protocol: String,
}

impl ModelAliasBinding {
    pub fn bind_session(route_id: &str, real_model_id: &str) -> Self {
        Self {
            session_alias: WORKER_NEUTRAL_MODEL_ALIAS.to_owned(),
            real_model_id: real_model_id.to_owned(),
            route_id: route_id.to_owned(),
            wire_protocol: "openai_responses_v1_via_cloakdoor".to_owned(),
        }
    }
}

/// Direct, host-controlled Code Mode boundary (`PRD §7.2` — Pi pins `DirectOnly`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeModePolicy {
    pub enabled: bool,
    pub max_steps: u8,
    pub max_output_bytes: usize,
    pub allow_writes: bool,
    pub allow_external_calls: bool,
    pub requires_execution_guest: bool,
}

impl Default for CodeModePolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            max_steps: 6,
            max_output_bytes: 128 * 1024,
            allow_writes: false,
            allow_external_calls: false,
            requires_execution_guest: true,
        }
    }
}

/// Bounded depth-1 subtask delegation policy with strictly narrowed grants & shared budget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubtaskDelegationSpec {
    pub parent_run_id: String,
    pub subtask_id: String,
    pub depth: u8,
    pub narrowed_rel_paths: Vec<String>,
    pub shared_remaining_budget_micros: u64,
    pub inherits_parent_cancellation: bool,
    pub can_approve_side_effects: bool,
}

impl SubtaskDelegationSpec {
    pub fn validate(
        &self,
        parent_allowed_paths: &BTreeSet<String>,
        parent_budget: u64,
    ) -> Result<(), ProtocolError> {
        if self.depth == 0 || self.depth > MAX_SUBTASK_DELEGATION_DEPTH {
            return Err(ProtocolError::InvalidDelegation(format!(
                "Subtask depth {} exceeds max depth {MAX_SUBTASK_DELEGATION_DEPTH}.",
                self.depth
            )));
        }
        if !self.inherits_parent_cancellation || self.can_approve_side_effects {
            return Err(ProtocolError::InvalidDelegation(
                "Subtask must inherit parent cancellation and cannot approve side effects.".into(),
            ));
        }
        if self.shared_remaining_budget_micros > parent_budget {
            return Err(ProtocolError::InvalidDelegation(
                "Subtask budget cannot exceed parent remaining budget.".into(),
            ));
        }
        for rel in &self.narrowed_rel_paths {
            let p = std::path::Path::new(rel);
            if rel.trim().is_empty()
                || p.is_absolute()
                || p.components().any(|c| {
                    matches!(
                        c,
                        std::path::Component::ParentDir
                            | std::path::Component::RootDir
                            | std::path::Component::Prefix(_)
                    )
                })
            {
                return Err(ProtocolError::InvalidDelegation(format!(
                    "Subtask path '{rel}' is invalid or escapes project scope."
                )));
            }
            if !parent_allowed_paths.contains(rel) {
                return Err(ProtocolError::InvalidDelegation(format!(
                    "Subtask path '{rel}' widens parent folder grant."
                )));
            }
        }
        Ok(())
    }
}

/// Complete worker spawn contract guaranteeing Pi dangerous defaults stay stripped (`PRD §7.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerLaunchContract {
    pub profile: WorkerProfile,
    pub tools_without_defaults: bool,
    pub allowed_tools: Vec<String>,
    pub model_alias: ModelAliasBinding,
    pub disable_ambient_config: bool,
    pub disable_user_home: bool,
    pub disable_auto_runner_discovery: bool,
    pub disable_shell_warmup: bool,
    pub disable_host_computer_use: bool,
    pub inherited_provider_creds: bool,
    pub direct_network: bool,
    pub memory_only_external_store: bool,
    pub code_mode: CodeModePolicy,
    pub max_frame_bytes: usize,
    pub max_subtask_depth: u8,
}

impl WorkerLaunchContract {
    pub fn for_project_agent(route_id: &str, model_id: &str, tools_enabled: bool) -> Self {
        let allowed_tools = if tools_enabled {
            WorkerProfile::ProjectAgent
                .baseline_tools()
                .iter()
                .map(|s| (*s).to_owned())
                .collect()
        } else {
            Vec::new()
        };
        Self {
            profile: WorkerProfile::ProjectAgent,
            tools_without_defaults: true,
            allowed_tools,
            model_alias: ModelAliasBinding::bind_session(route_id, model_id),
            disable_ambient_config: true,
            disable_user_home: true,
            disable_auto_runner_discovery: true,
            disable_shell_warmup: true,
            disable_host_computer_use: true,
            inherited_provider_creds: false,
            direct_network: false,
            memory_only_external_store: true,
            code_mode: CodeModePolicy::default(),
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            max_subtask_depth: MAX_SUBTASK_DELEGATION_DEPTH,
        }
    }

    pub fn for_select_passages(route_id: &str, model_id: &str) -> Self {
        Self {
            profile: WorkerProfile::SelectPassages,
            tools_without_defaults: true,
            allowed_tools: WorkerProfile::SelectPassages
                .baseline_tools()
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            model_alias: ModelAliasBinding::bind_session(route_id, model_id),
            disable_ambient_config: true,
            disable_user_home: true,
            disable_auto_runner_discovery: true,
            disable_shell_warmup: true,
            disable_host_computer_use: true,
            inherited_provider_creds: false,
            direct_network: false,
            memory_only_external_store: true,
            code_mode: CodeModePolicy {
                enabled: false,
                ..CodeModePolicy::default()
            },
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            max_subtask_depth: 0,
        }
    }

    /// Verifies that no dangerous Pi default or forbidden host tool can slip past launch.
    pub fn verify_hardened(&self) -> Result<(), ProtocolError> {
        if !self.tools_without_defaults
            || !self.disable_ambient_config
            || !self.disable_user_home
            || !self.disable_auto_runner_discovery
            || !self.disable_shell_warmup
            || !self.disable_host_computer_use
            || self.inherited_provider_creds
            || self.direct_network
            || !self.memory_only_external_store
            || self.model_alias.session_alias != WORKER_NEUTRAL_MODEL_ALIAS
            || self.code_mode.allow_writes
            || self.code_mode.allow_external_calls
            || self.max_subtask_depth > MAX_SUBTASK_DELEGATION_DEPTH
        {
            return Err(ProtocolError::UnsafeLaunchContract);
        }
        let baseline = self.profile.baseline_tools();
        for tool in &self.allowed_tools {
            if !baseline.contains(&tool.as_str()) {
                return Err(ProtocolError::DisallowedTool(tool.clone()));
            }
        }
        if self.profile == WorkerProfile::SelectPassages && self.code_mode.enabled {
            return Err(ProtocolError::UnsafeLaunchContract);
        }
        Ok(())
    }
}

/// Capabilities negotiated during `hello` (host always intersects with live policy).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NegotiatedCapabilities {
    pub build_identity: String,
    pub profile: WorkerProfile,
    pub tools: Vec<String>,
    pub max_frame_bytes: usize,
    pub supports_steer: bool,
    pub supports_code_mode: bool,
    pub max_subtask_depth: u8,
    pub event_log_read_grant: bool,
    pub event_log_write_grant: bool,
    pub checkpoint_grant: bool,
}

impl NegotiatedCapabilities {
    pub fn intersect(worker: &Self, host_policy: &Self) -> Result<Self, ProtocolError> {
        if worker.profile != host_policy.profile {
            return Err(ProtocolError::ProfileMismatch {
                expected: host_policy.profile,
                got: worker.profile,
            });
        }
        let host_tools: BTreeSet<&str> = host_policy.tools.iter().map(String::as_str).collect();
        let tools = worker
            .tools
            .iter()
            .filter(|t| host_tools.contains(t.as_str()))
            .cloned()
            .collect();
        Ok(Self {
            build_identity: worker.build_identity.clone(),
            profile: host_policy.profile,
            tools,
            max_frame_bytes: worker
                .max_frame_bytes
                .min(host_policy.max_frame_bytes)
                .clamp(16 * 1024, DEFAULT_MAX_FRAME_BYTES),
            supports_steer: worker.supports_steer && host_policy.supports_steer,
            supports_code_mode: worker.supports_code_mode && host_policy.supports_code_mode,
            max_subtask_depth: worker.max_subtask_depth.min(host_policy.max_subtask_depth),
            event_log_read_grant: worker.event_log_read_grant && host_policy.event_log_read_grant,
            event_log_write_grant: worker.event_log_write_grant
                && host_policy.event_log_write_grant,
            checkpoint_grant: worker.checkpoint_grant && host_policy.checkpoint_grant,
        })
    }
}

/// Framed envelope from host -> worker (`PRD §6.2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostWireEnvelope {
    pub version: u32,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub seq: u64,
    pub correlation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    pub body: HostWireMessage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HostWireMessage {
    Hello {
        capabilities: NegotiatedCapabilities,
        model_alias: ModelAliasBinding,
    },
    OpenSession {
        opaque_grant_id: Option<String>,
        preference_revision: u64,
        selected_preferences: Vec<String>,
        saved_history: bool,
    },
    StartTurn {
        prompt: String,
        mode: String,
        max_cost_micros: u64,
    },
    Steer {
        followup_text: String,
    },
    ModelDelta {
        delta_text: String,
        tool_call_fragment: Option<Value>,
    },
    ModelEnd {
        finish_reason: String,
        input_tokens: u64,
        output_tokens: u64,
    },
    ToolResult {
        call_id: String,
        tool_name: String,
        ok: bool,
        output_json: String,
        staged_proposal: bool,
    },
    DocumentChunk {
        doc_id: String,
        chunk_index: u32,
        total_chunks: u32,
        expected_sha256: String,
        payload_utf8: String,
    },
    Cancel {
        reason: String,
    },
    CloseSession,
}

/// Framed envelope from worker -> host (`PRD §6.2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerWireEnvelope {
    pub version: u32,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub seq: u64,
    pub correlation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    pub body: WorkerWireMessage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkerWireMessage {
    Hello {
        capabilities: NegotiatedCapabilities,
    },
    ModelRequest {
        neutral_model_alias: String,
        messages_digest_sha256: String,
        max_tokens: u32,
    },
    ToolRequest {
        call_id: String,
        parent_call_id: Option<String>,
        tool_name: String,
        args: Value,
    },
    AssistantDelta {
        text: String,
    },
    Activity {
        plain_line: String,
        step: u8,
    },
    Usage {
        input_tokens: u64,
        output_tokens: u64,
        model_calls: u32,
        tool_calls: u32,
    },
    TurnEnded {
        status: String,
        staged_proposal: bool,
        idle: bool,
    },
    Stopped {
        quiescent: bool,
    },
    Error {
        code: String,
        message: String,
        fatal: bool,
    },
}

/// Authoritative service -> UI notifications (`PRD §6.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HostToUiEvent {
    RunSnapshot {
        thread_id: String,
        run_generation: u64,
        state_label: String,
    },
    ReviewReady {
        thread_id: String,
        patch_id: String,
        candidate_digest: String,
    },
    ApprovalRequired {
        thread_id: String,
        operation_id: String,
        reason: String,
    },
    ActionOutcome {
        thread_id: String,
        operation_id: String,
        verified: bool,
        summary: String,
    },
    UsageUpdated {
        thread_id: String,
        cost_micros: u64,
    },
    RouteBlocked {
        thread_id: String,
        route_id: String,
        reason: String,
    },
    RunFinished {
        thread_id: String,
        run_generation: u64,
        stopped: bool,
    },
}

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("unsupported wire protocol version {0} (expected {PROTOCOL_VERSION})")]
    UnsupportedVersion(u32),
    #[error("frame length {size} exceeds negotiated limit {limit} bytes")]
    OversizedFrame { size: usize, limit: usize },
    #[error("empty 0-byte frame rejected")]
    EmptyFrame,
    #[error("session mismatch (expected {expected}, got {got})")]
    SessionMismatch { expected: String, got: String },
    #[error("out-of-run frame rejected (expected {expected:?}, got {got:?})")]
    RunMismatch {
        expected: Option<String>,
        got: Option<String>,
    },
    #[error("non-monotonic sequence (last={last}, got={got})")]
    NonMonotonicSeq { last: u64, got: u64 },
    #[error("duplicate correlation ID '{0}' rejected before side effects")]
    DuplicateCorrelationId(String),
    #[error("duplicate mutating operation ID '{0}' rejected before side effects")]
    DuplicateOperationId(String),
    #[error("profile mismatch (expected {expected:?}, got {got:?})")]
    ProfileMismatch {
        expected: WorkerProfile,
        got: WorkerProfile,
    },
    #[error("disallowed worker tool '{0}'")]
    DisallowedTool(String),
    #[error("worker launch contract left a dangerous Pi default enabled")]
    UnsafeLaunchContract,
    #[error("invalid subtask delegation: {0}")]
    InvalidDelegation(String),
    #[error("chunk integrity failure: {0}")]
    ChunkIntegrity(String),
    #[error("UTF-8 / JSON decode failed: {0}")]
    Json(#[from] serde_json::Error),
    #[error("pipe I/O error: {0}")]
    Io(#[from] io::Error),
}

/// Encodes a message into a 4-byte big-endian length-prefixed UTF-8 JSON frame.
pub fn encode_wire_frame<T: Serialize>(
    msg: &T,
    max_frame_bytes: usize,
) -> Result<Vec<u8>, ProtocolError> {
    let payload = serde_json::to_vec(msg)?;
    let limit = max_frame_bytes.min(DEFAULT_MAX_FRAME_BYTES);
    if payload.is_empty() {
        return Err(ProtocolError::EmptyFrame);
    }
    if payload.len() > limit {
        return Err(ProtocolError::OversizedFrame {
            size: payload.len(),
            limit,
        });
    }
    let len_u32 = u32::try_from(payload.len()).map_err(|_| ProtocolError::OversizedFrame {
        size: payload.len(),
        limit,
    })?;
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&len_u32.to_be_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Writes one framed message synchronously without touching stdout logs.
pub fn write_wire_frame_sync<W: Write, T: Serialize>(
    writer: &mut W,
    msg: &T,
    max_frame_bytes: usize,
) -> Result<(), ProtocolError> {
    let bytes = encode_wire_frame(msg, max_frame_bytes)?;
    writer.write_all(&bytes)?;
    writer.flush()?;
    Ok(())
}

/// Reads one 4-byte BE length-prefixed JSON frame, rejecting oversized payloads before allocation.
pub fn read_wire_frame_sync<R: Read, T: for<'de> Deserialize<'de>>(
    reader: &mut R,
    max_frame_bytes: usize,
) -> Result<Option<T>, ProtocolError> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(ProtocolError::Io(e)),
    }
    let size = u32::from_be_bytes(len_buf) as usize;
    let limit = max_frame_bytes.min(DEFAULT_MAX_FRAME_BYTES);
    if size == 0 {
        return Err(ProtocolError::EmptyFrame);
    }
    if size > limit {
        return Err(ProtocolError::OversizedFrame { size, limit });
    }
    let mut payload = vec![0u8; size];
    reader.read_exact(&mut payload)?;
    let decoded = serde_json::from_slice(&payload)?;
    Ok(Some(decoded))
}

/// Per-direction sequence, session, correlation, and mutating-operation validator.
#[derive(Debug, Clone)]
pub struct WireFrameValidator {
    session_id: String,
    active_run_id: Option<String>,
    last_host_seq: u64,
    last_worker_seq: u64,
    seen_host_correlations: BTreeSet<String>,
    seen_worker_correlations: BTreeSet<String>,
    seen_operations: BTreeSet<String>,
}

impl WireFrameValidator {
    pub fn new(session_id: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            active_run_id: None,
            last_host_seq: 0,
            last_worker_seq: 0,
            seen_host_correlations: BTreeSet::new(),
            seen_worker_correlations: BTreeSet::new(),
            seen_operations: BTreeSet::new(),
        }
    }

    pub fn set_active_run(&mut self, run_id: Option<String>) {
        self.active_run_id = run_id;
    }

    pub fn validate_host(&mut self, env: &HostWireEnvelope) -> Result<(), ProtocolError> {
        let requires_run = matches!(
            env.body,
            HostWireMessage::StartTurn { .. }
                | HostWireMessage::Steer { .. }
                | HostWireMessage::ModelDelta { .. }
                | HostWireMessage::ModelEnd { .. }
                | HostWireMessage::ToolResult { .. }
        );
        self.check_common(FrameHeaderRef {
            version: env.version,
            session_id: &env.session_id,
            run_id: env.run_id.as_deref(),
            requires_run,
            seq: env.seq,
            correlation_id: &env.correlation_id,
            operation_id: env.operation_id.as_deref(),
            is_host: true,
        })
    }

    pub fn validate_worker(&mut self, env: &WorkerWireEnvelope) -> Result<(), ProtocolError> {
        let requires_run = matches!(
            env.body,
            WorkerWireMessage::ModelRequest { .. }
                | WorkerWireMessage::ToolRequest { .. }
                | WorkerWireMessage::AssistantDelta { .. }
                | WorkerWireMessage::Activity { .. }
                | WorkerWireMessage::Usage { .. }
                | WorkerWireMessage::TurnEnded { .. }
        );
        self.check_common(FrameHeaderRef {
            version: env.version,
            session_id: &env.session_id,
            run_id: env.run_id.as_deref(),
            requires_run,
            seq: env.seq,
            correlation_id: &env.correlation_id,
            operation_id: env.operation_id.as_deref(),
            is_host: false,
        })
    }

    fn check_common(&mut self, hdr: FrameHeaderRef<'_>) -> Result<(), ProtocolError> {
        if hdr.version != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion(hdr.version));
        }
        if hdr.session_id != self.session_id {
            return Err(ProtocolError::SessionMismatch {
                expected: self.session_id.clone(),
                got: hdr.session_id.to_owned(),
            });
        }
        if hdr.requires_run {
            if self.active_run_id.is_none() || hdr.run_id != self.active_run_id.as_deref() {
                return Err(ProtocolError::RunMismatch {
                    expected: self.active_run_id.clone(),
                    got: hdr.run_id.map(str::to_owned),
                });
            }
        } else if let Some(expected_run) = self.active_run_id.as_deref()
            && let Some(got_run) = hdr.run_id
            && got_run != expected_run
        {
            return Err(ProtocolError::RunMismatch {
                expected: Some(expected_run.to_owned()),
                got: Some(got_run.to_owned()),
            });
        }
        let last_seq = if hdr.is_host {
            self.last_host_seq
        } else {
            self.last_worker_seq
        };
        if hdr.seq <= last_seq {
            return Err(ProtocolError::NonMonotonicSeq {
                last: last_seq,
                got: hdr.seq,
            });
        }
        let seen_corrs = if hdr.is_host {
            &self.seen_host_correlations
        } else {
            &self.seen_worker_correlations
        };
        if !hdr.correlation_id.is_empty() && seen_corrs.contains(hdr.correlation_id) {
            return Err(ProtocolError::DuplicateCorrelationId(
                hdr.correlation_id.to_owned(),
            ));
        }
        if let Some(op) = hdr.operation_id
            && !op.is_empty()
            && self.seen_operations.contains(op)
        {
            return Err(ProtocolError::DuplicateOperationId(op.to_owned()));
        }
        // Commit validator state atomically only after ALL checks pass!
        if !hdr.correlation_id.is_empty() {
            if hdr.is_host {
                self.seen_host_correlations
                    .insert(hdr.correlation_id.to_owned());
            } else {
                self.seen_worker_correlations
                    .insert(hdr.correlation_id.to_owned());
            }
        }
        if let Some(op) = hdr.operation_id
            && !op.is_empty()
        {
            self.seen_operations.insert(op.to_owned());
        }
        if hdr.is_host {
            self.last_host_seq = hdr.seq;
        } else {
            self.last_worker_seq = hdr.seq;
        }
        Ok(())
    }
}

struct FrameHeaderRef<'a> {
    version: u32,
    session_id: &'a str,
    run_id: Option<&'a str>,
    requires_run: bool,
    seq: u64,
    correlation_id: &'a str,
    operation_id: Option<&'a str>,
    is_host: bool,
}

/// Bounded SHA-256 integrity-checked reassembler for chunked large documents (`PRD §6.2`).
#[derive(Debug, Default)]
pub struct ChunkedDocAssembler {
    in_flight: BTreeMap<String, PendingChunkedDoc>,
}

#[derive(Debug)]
struct PendingChunkedDoc {
    total_chunks: u32,
    expected_sha256: String,
    received: BTreeMap<u32, String>,
    total_bytes: usize,
}

impl ChunkedDocAssembler {
    pub fn push_chunk(
        &mut self,
        doc_id: &str,
        chunk_index: u32,
        total_chunks: u32,
        expected_sha256: &str,
        payload_utf8: &str,
    ) -> Result<Option<String>, ProtocolError> {
        if total_chunks == 0 || chunk_index >= total_chunks {
            return Err(ProtocolError::ChunkIntegrity(
                "Chunk index out of bounds.".into(),
            ));
        }
        if payload_utf8.len() > MAX_CHUNK_BYTES {
            return Err(ProtocolError::ChunkIntegrity(
                "Single chunk exceeds 256 KiB limit.".into(),
            ));
        }
        if !self.in_flight.contains_key(doc_id) && self.in_flight.len() >= 16 {
            return Err(ProtocolError::ChunkIntegrity(
                "Too many concurrent in-flight chunked documents.".into(),
            ));
        }
        let entry = self
            .in_flight
            .entry(doc_id.to_owned())
            .or_insert_with(|| PendingChunkedDoc {
                total_chunks,
                expected_sha256: expected_sha256.to_owned(),
                received: BTreeMap::new(),
                total_bytes: 0,
            });
        if entry.total_chunks != total_chunks || entry.expected_sha256 != expected_sha256 {
            self.in_flight.remove(doc_id);
            return Err(ProtocolError::ChunkIntegrity(
                "Chunk metadata mismatch mid-transfer.".into(),
            ));
        }
        if entry.received.contains_key(&chunk_index) {
            return Err(ProtocolError::ChunkIntegrity(
                "Duplicate chunk index rejected.".into(),
            ));
        }
        let next_total = entry.total_bytes.saturating_add(payload_utf8.len());
        if next_total > MAX_ASSEMBLED_DOC_BYTES {
            self.in_flight.remove(doc_id);
            return Err(ProtocolError::ChunkIntegrity(
                "Assembled document exceeds 8 MiB ceiling.".into(),
            ));
        }
        entry.total_bytes = next_total;
        entry.received.insert(chunk_index, payload_utf8.to_owned());
        if entry.received.len() == total_chunks as usize {
            let done = self.in_flight.remove(doc_id).expect("entry present");
            let mut full = String::with_capacity(done.total_bytes);
            for idx in 0..done.total_chunks {
                let piece = done
                    .received
                    .get(&idx)
                    .ok_or_else(|| ProtocolError::ChunkIntegrity("Missing chunk index.".into()))?;
                full.push_str(piece);
            }
            let mut hasher = Sha256::new();
            hasher.update(full.as_bytes());
            let actual = hex::encode(hasher.finalize());
            if actual != done.expected_sha256 {
                return Err(ProtocolError::ChunkIntegrity(
                    "Assembled document SHA-256 mismatch.".into(),
                ));
            }
            return Ok(Some(full));
        }
        Ok(None)
    }
}

/// Windowed outbound queue where `Cancel` / Stop ALWAYS bypasses queued transcript traffic.
#[derive(Debug, Clone)]
pub struct BackpressureControlQueue {
    window_limit: usize,
    priority_cancel: Option<HostWireEnvelope>,
    normal_queue: VecDeque<HostWireEnvelope>,
}

impl BackpressureControlQueue {
    pub fn new(window_limit: usize) -> Self {
        Self {
            window_limit: window_limit.max(4),
            priority_cancel: None,
            normal_queue: VecDeque::new(),
        }
    }

    pub fn enqueue(&mut self, env: HostWireEnvelope) -> bool {
        if matches!(env.body, HostWireMessage::Cancel { .. }) {
            // Stop ALWAYS takes precedence and drops stale pending transcript payloads.
            self.normal_queue.clear();
            self.priority_cancel = Some(env);
            return true;
        }
        if self.normal_queue.len() >= self.window_limit {
            return false;
        }
        self.normal_queue.push_back(env);
        true
    }

    pub fn pop_next(&mut self) -> Option<HostWireEnvelope> {
        if let Some(cancel) = self.priority_cancel.take() {
            return Some(cancel);
        }
        self.normal_queue.pop_front()
    }

    pub fn pending_count(&self) -> usize {
        self.normal_queue.len() + usize::from(self.priority_cancel.is_some())
    }
}
