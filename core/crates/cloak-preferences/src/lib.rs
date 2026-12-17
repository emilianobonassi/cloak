//! Host-owned portable preferences and optional guides powered by Onefold v0.2.1.
//!
//! Architectural boundaries:
//! - Cloak's structured AI Profile records remain authoritative for Cloak-created preferences.
//! - Optional guides stay separate from short profile items so imports never silently truncate them.
//! - Uses Onefold's in-memory frontmatter parser for Cloak-only guides (no external app required).
//! - Connects to existing Onefold folders strictly read-only with explicit environment roots.
//! - External app sharing builds a fresh filtered bundle containing only material approved for
//!   every selected destination, binds exact-effect JCS plan digests, and never executes from workers.

pub mod model;
pub mod onefold_adapter;
pub mod resolver;

pub use model::{
    AgentSessionPreferencesPayload, GuideSource, OmitReason, OmittedPreference, PreferenceGuide,
    PreferenceItem, PreferenceScope, PreferenceSource, PreferenceStatus, PreferencesDocument,
    PreferencesError, ResolutionDestination, ShareTargetApp,
};
pub use onefold_adapter::{
    ImportedGuideCandidate, OnefoldImportPreview, PendingSharePlan, RemovePlanPreview,
    RemoveResult, ShareApplyResult, ShareCheckReport, SharePlanPreview, ShareTargetDiffView,
    accept_onefold_import, apply_remove_plan, apply_share_plan, check_shared_targets,
    inspect_onefold_folder_readonly, parse_cloak_guide_markdown, plan_remove_targets,
    plan_share_to_apps,
};
pub use resolver::{
    PreferencesPreview, ResolveRequest, ResolvedPreferenceEntry, ResolvedPreferences,
    compose_agent_instructions_once, preview_preferences, resolve_preferences,
    verify_agent_revision_active,
};
