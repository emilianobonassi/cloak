//! UI-agnostic Rust application service for the Cloak GPUI desktop shell.
//!
//! Boundary rules:
//! - Owns principal/policy checks, `ApprovalBindingV3` execution-time revalidation, durable SQLite
//!   WAL host commits, single-winner CAS decisions, worker fencing, `MemoryGovernor` prover
//!   coordination, redacted snapshots/projections, lifecycle teardown, crash reconciliation, and
//!   the single shared Tokio <-> `smol::channel` runtime bridge.
//! - Zero dependency on GPUI or any GUI widget type.
//! - Never holds a database write lock while waiting for an OS prompt or worker call.

pub mod domains;
#[cfg(any(test, feature = "fixture-pilot"))]
pub mod fake_worker;
pub mod host_readonly;
pub mod ledger;
pub mod offline_docs;
pub mod preferences;
pub mod runtime_bridge;
pub mod service;

pub use domains::workspace_agent::catalog::LocalPickerModel;
pub use domains::workspace_agent::{
    AgentRunState, AppliedUndoRecord, ChatMode, ConversationThread, GuestCheckState, ProjectGrant,
    RouteLock, StagedFileEdit, StagedFileStatus, StagedPatch, ThreadSidebarSummary,
    ToolChronologyItem, TurnPreferenceAudit, TurnReceipt, TurnSubmissionOutcome, UsageKind,
    WorkspaceAgentSnapshot, WorkspaceMessage, build_unified_diff, validate_scoped_rel_path,
};
#[cfg(any(test, feature = "fixture-pilot"))]
pub use fake_worker::{FakeCustodyWorker, WorkerDispatchBehavior, WorkerPrepBehavior};
pub use host_readonly::{
    ActivationSignal, DeepLinkAction, HostReadOnlyError, ModelInventoryEntry, NotificationIntent,
    OAuthCallbackParams, OfflinePackStatus, ProcessMemorySample, ProviderSummary,
    ReadOnlyHostSnapshot, SingleInstanceLock, TrayMenuAction, TrayStatusProjection,
    UpdateChannelProjection, build_redacted_notification, current_process_rss_mib,
    evaluate_update_channel, inspect_readonly_host_dir, parse_deep_link_url,
    parse_deep_link_with_oauth_params, sample_process_memory_mib,
};
pub use ledger::{AttemptRecord, HostLedger, LedgerError, ProposalRecord, ServiceMeta};
pub use offline_docs::{
    GuideHeading, GuideLinkTarget, GuidePageMeta, GuideSearchHit, OfflineGuideCatalog,
    RECOVERY_GUIDE_KEY,
};
pub use preferences::{
    JUNIPER_DEFAULT_CANDIDATE_TEXT, JUNIPER_DEFAULT_REPLY, JUNIPER_PLAIN_LANGUAGE_REPLY,
    JUNIPER_REVOKED_NOTICE, JuniperAgentRun, JuniperProjectFixture,
};
pub use runtime_bridge::{ChannelEventSink, HostEvent, HostEventSink, RuntimeBridge};
pub use service::{
    ChatMessage, ChatReplayState, DesktopService, DispatchFaultInjector, DrainOutcome,
    EventSubscriber, HostInterruptionPoint, LifecycleEvent, PresenceEvidence, ProverLeaseHandle,
    ServiceError, ServiceEvent, ServiceEventKind, ServiceSnapshot, TeardownAck,
};
