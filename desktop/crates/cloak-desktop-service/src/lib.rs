//! UI-agnostic Rust application service for the Cloak GPUI desktop pilot.
//!
//! Boundary rules:
//! - Owns principal/policy checks, `ApprovalBindingV3` execution-time revalidation, durable SQLite
//!   WAL host commits, single-winner CAS decisions, worker fencing, `MemoryGovernor` prover
//!   coordination, redacted snapshots/projections, lifecycle teardown, and crash reconciliation.
//! - Zero dependency on GPUI or any GUI widget type.
//! - Never holds a database write lock while waiting for an OS prompt or worker call.

#[cfg(any(test, feature = "fixture-pilot"))]
pub mod fake_worker;
pub mod host_readonly;
pub mod ledger;
pub mod preferences;
pub mod service;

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
pub use preferences::{
    JUNIPER_DEFAULT_CANDIDATE_TEXT, JUNIPER_DEFAULT_REPLY, JUNIPER_PLAIN_LANGUAGE_REPLY,
    JUNIPER_REVOKED_NOTICE, JuniperAgentRun, JuniperProjectFixture,
};
pub use service::{
    ChatMessage, ChatReplayState, DesktopService, DispatchFaultInjector, EventSubscriber,
    HostInterruptionPoint, LifecycleEvent, PresenceEvidence, ProverLeaseHandle, ServiceError,
    ServiceEvent, ServiceEventKind, ServiceSnapshot, TeardownAck,
};
