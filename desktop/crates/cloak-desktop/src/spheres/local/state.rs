//! Per-window GPUI state for the 7-Pillar / 17-Page Local Workspace.
//!
//! Stored in a GPUI `Global` keyed by `window_id` so multiple windows never collide and
//! `workspace.rs` stays strictly untouched. Enforces:
//! - Monotonic generation tokens (`download_gen`, `scan_gen`, `import_gen`, `benchmark_gen`, `pqc_audit_gen`)
//! - Unconditional teardown when policy downgrades to `Local only` or `Offline Session`
//! - Read-only snapshot access (zero mutation during listing/rendering)

use crate::spheres::local::break_ui::{LocalInboxEntry, SnapshotRow};
use crate::spheres::local::catalog::{LocalPqcAuditReport, LoopbackServerEntry, ModelCategoryTab};
use crate::spheres::local::model_download::ActiveModelDownload;
use crate::spheres::local::registry::{LocalPage, direct_downloads_allowed};
use crate::state::LocalSubTab;
use cloak_core::models::{CatalogModelSpec, InstalledModelStatus};
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::domains::preferences::OnefoldImportPreviewWithConflicts;
use cloak_ui_kit::BreakUiMode;
use gpui_kit::component::VirtualListScrollHandle;
use gpui_kit::component::diff::{DiffFile, DiffMode, DiffState};
use gpui_kit::component::input::InputState;
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// Sub-workbench tabs inside `Local -> Models`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum StudioToolTab {
    #[default]
    StudioInspector,
    LoraSpeculative,
    KvCache,
    PowerTools,
    StagedDecision,
    LocalServers,
}

impl StudioToolTab {
    pub const ALL: &'static [Self] = &[
        Self::StudioInspector,
        Self::LoraSpeculative,
        Self::KvCache,
        Self::PowerTools,
        Self::StagedDecision,
        Self::LocalServers,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::StudioInspector => "studio-tab-inspector",
            Self::LoraSpeculative => "studio-tab-lora-spec",
            Self::KvCache => "studio-tab-kv-cache",
            Self::PowerTools => "studio-tab-power",
            Self::StagedDecision => "studio-tab-decision",
            Self::LocalServers => "studio-tab-servers",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::StudioInspector => "GGUF & HF Studio",
            Self::LoraSpeculative => "LoRA & Speculative",
            Self::KvCache => "KV Cache",
            Self::PowerTools => "Power Tools",
            Self::StagedDecision => "Staged Decision",
            Self::LocalServers => "Local Servers",
        }
    }
}

/// Transport mode inside `Local -> Swarm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SwarmTransportMode {
    #[default]
    ParallelHttps8x,
    ConfinedP2p,
}

/// Per-window UI state entity for `CloakSphere::Local`.
pub(crate) struct LocalUiState {
    pub bound_window_id: Option<WindowId>,
    pub _window_close_sub: Option<Subscription>,
    pub _session_policy_sub: Option<Subscription>,
    pub active_page: LocalPage,
    pub last_synced_sub_tab: LocalSubTab,
    pub last_synced_deep_link: Option<String>,
    pub last_policy_epoch: u64,
    pub last_online_allowed: bool,

    // Dev-only /break-ui controls
    pub break_ui_mode: BreakUiMode,
    pub narrow_320_preview: bool,
    pub show_agent_details: bool,

    // Monotonic generation tokens (Invariant #2)
    pub download_gen: u64,
    pub model_disk_scan_gen: u64,
    pub scan_gen: u64,
    pub import_gen: u64,
    pub benchmark_gen: u64,
    pub pqc_audit_gen: u64,

    // Transient notices
    pub status_notice: Option<String>,

    // Models & Benchmarks
    pub model_category: ModelCategoryTab,
    pub studio_tab: StudioToolTab,
    pub selected_model_id: Option<String>,
    pub blocked_download_label: Option<String>,
    pub active_download: Option<ActiveModelDownload>,
    pub local_models_dir_scanned: bool,
    pub observed_model_statuses: BTreeMap<String, InstalledModelStatus>,
    pub kv_cache_sealed: bool,
    pub kv_cache_entries: usize,
    pub kv_cache_bytes: u64,
    pub staged_decision_enabled: bool,
    pub thinking_budget_tokens: u32,
    pub repetition_guard_enabled: bool,
    pub speculative_mode: &'static str,
    pub lora_unfiltered_enabled: bool,
    pub scanning_servers: bool,
    pub discovered_servers: Vec<LoopbackServerEntry>,
    pub last_server_scan: Option<String>,
    pub bench_suite: &'static str,
    pub bench_running: bool,
    pub bench_scroll: VirtualListScrollHandle,
    pub models_scroll: VirtualListScrollHandle,

    // Swarm
    pub swarm_transport: SwarmTransportMode,
    pub swarm_seeding_enabled: bool,
    pub swarm_upload_kib_s: u32,
    pub swarm_cow_cross_seed: bool,
    pub swarm_pending_p2p_repo: Option<String>,
    pub swarm_scroll: VirtualListScrollHandle,

    // Files / Websites / Notebooks / Recipes
    pub rag_scroll: VirtualListScrollHandle,
    pub rag_renewal_notice: Option<String>,
    pub saved_websites: Vec<(String, String, String)>,
    pub websites_scroll: VirtualListScrollHandle,
    pub notebook_selected_id: String,
    pub notebook_diff_mode: DiffMode,
    pub notebook_diff_state: Option<Entity<DiffState>>,
    pub notebook_launch_notice: Option<String>,
    pub recipe_format: &'static str,

    // Voice & Media
    pub voice_supertonic_ready: bool,
    pub voice_translate_pair: &'static str,
    pub media_scroll: VirtualListScrollHandle,

    // Inbox, AI Profile (Onefold v0.2.3), Memory & Projects
    pub inbox_items: Vec<LocalInboxEntry>,
    pub inbox_refused_notice: Option<String>,
    pub inbox_scroll: VirtualListScrollHandle,
    pub snapshots: Vec<SnapshotRow>,
    pub snapshots_scroll: VirtualListScrollHandle,
    pub prefs_scroll: VirtualListScrollHandle,
    pub active_pending_guide_id: Option<String>,
    pub onefold_preview: Option<OnefoldImportPreviewWithConflicts>,
    pub onefold_selected_core: BTreeSet<usize>,
    pub onefold_selected_guides: BTreeSet<String>,
    pub onefold_import_error: Option<String>,
    pub deliberate_capture_warning: Option<String>,
    pub deliberate_capture_tier: Option<String>,

    // Lazy GPUI InputState entities initialized via `ensure_local_inputs(window, cx)`
    pub capture_input: Option<Entity<InputState>>,
    pub pending_guide_edit_input: Option<Entity<InputState>>,
    pub onefold_path_input: Option<Entity<InputState>>,
    pub swarm_filter_input: Option<Entity<InputState>>,
    pub rag_filter_input: Option<Entity<InputState>>,
    pub website_url_input: Option<Entity<InputState>>,

    // Secrets & SSH + nested Local PQC Audit (always run off UI thread)
    pub secrets_broker_running: bool,
    pub git_signing_only: bool,
    pub pqc_audit_running: bool,
    pub pqc_audit_report: Option<LocalPqcAuditReport>,
    pub pqc_scroll: VirtualListScrollHandle,

    // Offline Packs, Archive v2, Local Access
    pub offline_pack_levels: BTreeMap<String, u8>,
    pub packs_scroll: VirtualListScrollHandle,
}

impl Default for LocalUiState {
    fn default() -> Self {
        let mut offline_pack_levels = BTreeMap::new();
        offline_pack_levels.insert("devdocs".into(), 1);
        offline_pack_levels.insert("kiwix".into(), 1);
        Self {
            bound_window_id: None,
            _window_close_sub: None,
            _session_policy_sub: None,
            active_page: LocalPage::AiProfile,
            last_synced_sub_tab: LocalSubTab::AiProfile,
            last_synced_deep_link: None,
            last_policy_epoch: 0,
            last_online_allowed: false,
            break_ui_mode: BreakUiMode::Normal,
            narrow_320_preview: false,
            show_agent_details: false,
            download_gen: 1,
            model_disk_scan_gen: 1,
            scan_gen: 1,
            import_gen: 1,
            benchmark_gen: 1,
            pqc_audit_gen: 1,
            status_notice: None,
            model_category: ModelCategoryTab::EverydayAgentic,
            studio_tab: StudioToolTab::StudioInspector,
            selected_model_id: None,
            blocked_download_label: None,
            active_download: None,
            local_models_dir_scanned: false,
            observed_model_statuses: BTreeMap::new(),
            kv_cache_sealed: false,
            kv_cache_entries: 0,
            kv_cache_bytes: 0,
            staged_decision_enabled: true,
            thinking_budget_tokens: 2048,
            repetition_guard_enabled: true,
            speculative_mode: "DFlash 2 / MTP",
            lora_unfiltered_enabled: false,
            scanning_servers: false,
            discovered_servers: Vec::new(),
            last_server_scan: None,
            bench_suite: "speed-mem-v1",
            bench_running: false,
            bench_scroll: VirtualListScrollHandle::new(),
            models_scroll: VirtualListScrollHandle::new(),
            swarm_transport: SwarmTransportMode::ParallelHttps8x,
            swarm_seeding_enabled: false,
            swarm_upload_kib_s: 512,
            swarm_cow_cross_seed: true,
            swarm_pending_p2p_repo: None,
            swarm_scroll: VirtualListScrollHandle::new(),
            rag_scroll: VirtualListScrollHandle::new(),
            rag_renewal_notice: None,
            saved_websites: vec![
                (
                    "https://docs.python.org/3.12/".into(),
                    "Python 3.12 Library Reference".into(),
                    "Saved offline · 142 pages · searchable".into(),
                ),
                (
                    "https://docs.marimo.io/".into(),
                    "marimo Reactive Notebooks Guide".into(),
                    "Saved offline · 38 pages · searchable".into(),
                ),
            ],
            websites_scroll: VirtualListScrollHandle::new(),
            notebook_selected_id: "bioemu2-mlx".into(),
            notebook_diff_mode: DiffMode::Unified,
            notebook_diff_state: None,
            notebook_launch_notice: None,
            recipe_format: "ChatML JSONL",
            voice_supertonic_ready: false,
            voice_translate_pair: "English -> Spanish (offline)",
            media_scroll: VirtualListScrollHandle::new(),
            inbox_items: vec![
                LocalInboxEntry {
                    id: "inb-seed-1".into(),
                    title: "Juniper Pottery weekend workshop update".into(),
                    preview: "Saturday wheel-throwing workshop moved from 10 am to 2 pm.".into(),
                    source_label: "note".into(),
                    status: "Inbox",
                    promoted: false,
                },
                LocalInboxEntry {
                    id: "inb-seed-2".into(),
                    title: "Local model benchmarks checklist".into(),
                    preview: "Run speed-mem-v1 and tool-call-v1 against Nemotron-3.5-Decision-8B."
                        .into(),
                    source_label: "voice_transcript".into(),
                    status: "Inbox",
                    promoted: false,
                },
            ],
            inbox_refused_notice: None,
            inbox_scroll: VirtualListScrollHandle::new(),
            snapshots: vec![
                SnapshotRow {
                    id: "snap-init-1".into(),
                    kind: "Combined",
                    label: "Initial local workspace checkpoint".into(),
                    sha256_short: "a1b2c3d4e5f60718".into(),
                    created_at: "Today".into(),
                    bytes: 12_480,
                },
                SnapshotRow {
                    id: "snap-init-2".into(),
                    kind: "Profile",
                    label: "Before Onefold preference review".into(),
                    sha256_short: "7e6f5d4c3b2a1908".into(),
                    created_at: "Today".into(),
                    bytes: 4_210,
                },
            ],
            snapshots_scroll: VirtualListScrollHandle::new(),
            prefs_scroll: VirtualListScrollHandle::new(),
            active_pending_guide_id: None,
            onefold_preview: None,
            onefold_selected_core: BTreeSet::new(),
            onefold_selected_guides: BTreeSet::new(),
            onefold_import_error: None,
            deliberate_capture_warning: None,
            deliberate_capture_tier: None,
            capture_input: None,
            pending_guide_edit_input: None,
            onefold_path_input: None,
            swarm_filter_input: None,
            rag_filter_input: None,
            website_url_input: None,
            secrets_broker_running: false,
            git_signing_only: true,
            pqc_audit_running: false,
            pqc_audit_report: None,
            pqc_scroll: VirtualListScrollHandle::new(),
            offline_pack_levels,
            packs_scroll: VirtualListScrollHandle::new(),
        }
    }
}

impl LocalUiState {
    /// Unconditional teardown whenever policy downgrades to `Local only` or `Offline Session`
    /// (State-Machine Invariant #5). Cancels active online downloads, remote lookups, and P2P seeding.
    /// Returns `(spec, models_dir)` of any aborted model download so the caller can refresh real
    /// partial-download disk state asynchronously without mutating files.
    pub fn enforce_policy_teardown(
        &mut self,
        policy_epoch: u64,
        profile: SecurityProfile,
        offline_enforced: bool,
    ) -> Option<(CatalogModelSpec, PathBuf)> {
        let online_allowed = direct_downloads_allowed(profile, offline_enforced);
        let has_online_activity = self.active_download.is_some()
            || self.swarm_seeding_enabled
            || self.swarm_pending_p2p_repo.is_some();
        let downgraded = (self.last_online_allowed && !online_allowed)
            || (self.last_policy_epoch != policy_epoch && !online_allowed)
            || (!online_allowed && has_online_activity);
        if online_allowed {
            self.blocked_download_label = None;
        }
        let mut aborted_model = None;
        if downgraded {
            let mut active_dl = self.active_download.take();
            let had_active_download = active_dl.is_some();
            if let Some(dl) = active_dl.as_mut() {
                // Immediately cancel & abort in-flight Tokio HTTP tasks (Invariant #5).
                dl.cancel_and_abort();
                aborted_model = Some((dl.spec.clone(), dl.models_dir.clone()));
            }
            let had_swarm_activity =
                self.swarm_seeding_enabled || self.swarm_pending_p2p_repo.is_some();
            self.download_gen = self.download_gen.saturating_add(1);
            self.swarm_seeding_enabled = false;
            self.swarm_pending_p2p_repo = None;
            if had_active_download && had_swarm_activity {
                self.status_notice = Some(
                    "Privacy mode tightened: cancelled active model download and stopped P2P seeding."
                        .into(),
                );
            } else if had_active_download {
                self.status_notice =
                    Some("Privacy mode tightened: cancelled active model download.".into());
            } else if had_swarm_activity {
                self.status_notice = Some(
                    "Privacy mode tightened: stopped P2P seeding and cleared pending P2P request."
                        .into(),
                );
            }
        }
        self.last_policy_epoch = policy_epoch;
        self.last_online_allowed = online_allowed;
        aborted_model
    }

    pub fn ensure_notebook_diff(&mut self, cx: &mut App) -> Entity<DiffState> {
        if let Some(existing) = &self.notebook_diff_state {
            return existing.clone();
        }
        let patch = sample_marimo_patch(&self.notebook_selected_id);
        let files = DiffFile::parse(&patch).unwrap_or_default();
        let mode = self.notebook_diff_mode;
        let state = cx.new(|cx| DiffState::new(files, cx).with_mode(mode));
        self.notebook_diff_state = Some(state.clone());
        state
    }

    pub fn rebuild_notebook_diff(&mut self, cx: &mut App) {
        let patch = sample_marimo_patch(&self.notebook_selected_id);
        let files = DiffFile::parse(&patch).unwrap_or_default();
        let mode = self.notebook_diff_mode;
        self.notebook_diff_state = Some(cx.new(|cx| DiffState::new(files, cx).with_mode(mode)));
    }
}

pub(crate) fn sample_marimo_patch(notebook_id: &str) -> String {
    format!(
        "diff --git a/notebooks/{notebook_id}.py b/notebooks/{notebook_id}.py\n\
         --- a/notebooks/{notebook_id}.py\n\
         +++ b/notebooks/{notebook_id}.py\n\
         @@ -1,9 +1,11 @@\n\
          import marimo as mo\n\
         +# Cloak local notebook (marimo 0.26.1 · Python 3.12 · zero cloud egress)\n\
          app = mo.App(width=\"medium\")\n\
          \n\
          @app.cell\n\
          def load_local_inputs():\n\
         -    source = \"https://remote.example/dataset.csv\"\n\
         +    source = \"./approved-library/local-sample.parquet\"\n\
         +    verify_offline_sha256(source)\n\
              return (source,)\n"
    )
}

/// GPUI Global storing isolated `Entity<LocalUiState>` instances keyed by `window_id`.
#[derive(Default)]
pub(crate) struct LocalWorkspaceGlobal {
    pub windows: BTreeMap<String, Entity<LocalUiState>>,
}

impl Global for LocalWorkspaceGlobal {}

/// Fetches or creates the isolated `Entity<LocalUiState>` for `window_id`.
pub(crate) fn local_ui_entity(window_id: &str, cx: &mut App) -> Entity<LocalUiState> {
    if !cx.has_global::<LocalWorkspaceGlobal>() {
        cx.set_global(LocalWorkspaceGlobal::default());
    }
    if let Some(existing) = cx
        .global::<LocalWorkspaceGlobal>()
        .windows
        .get(window_id)
        .cloned()
    {
        return existing;
    }
    let created = cx.new(|_| LocalUiState::default());
    cx.global_mut::<LocalWorkspaceGlobal>()
        .windows
        .insert(window_id.to_owned(), created.clone());
    created
}

/// Lazily initializes GPUI `InputState` entities for Local Workspace once a `Window` is available,
/// replaces stale state if a window ID was reused across recreate, and prunes state on window close.
pub(crate) fn ensure_local_inputs(window_id: &str, window: &mut Window, cx: &mut App) {
    let live_win_id = window.window_handle().window_id();
    let mut entity = local_ui_entity(window_id, cx);
    let (needs_rebind, needs_init) = {
        let st = entity.read(cx);
        let rebound = st.bound_window_id.is_some_and(|prev| prev != live_win_id);
        let uninit = st.capture_input.is_none();
        (rebound, uninit)
    };
    if needs_rebind {
        entity.update(cx, |st, _| {
            if let Some(mut dl) = st.active_download.take() {
                dl.cancel_and_abort();
            }
            st.download_gen = st.download_gen.saturating_add(1);
            st.swarm_seeding_enabled = false;
            st.swarm_pending_p2p_repo = None;
        });
        let fresh = cx.new(|_| LocalUiState::default());
        cx.global_mut::<LocalWorkspaceGlobal>()
            .windows
            .insert(window_id.to_owned(), fresh.clone());
        entity = fresh;
    } else if !needs_init {
        return;
    }

    let capture_input = cx.new(|cx| {
        InputState::new(window, cx).placeholder("Remember that I want the change first...")
    });
    let pending_guide_edit_input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("Review or edit full-length proposal before saving...")
    });
    let onefold_path_input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("Explicit Onefold folder path (read-only, e.g. /path/to/onefold)")
    });
    let swarm_filter_input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("Search OpenFace offline witness catalog (Nemotron, Qwen, DeepSeek)...")
    });
    let rag_filter_input = cx.new(|cx| {
        InputState::new(window, cx).placeholder("Search approved local folders & citations...")
    });
    let website_url_input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("https://docs.example.org/guide (saves offline Markdown snapshot)")
    });

    let win_key = window_id.to_owned();
    let close_sub = cx.on_window_closed(move |cx, closed_id| {
        if closed_id == live_win_id && cx.has_global::<LocalWorkspaceGlobal>() {
            let should_remove = cx
                .global::<LocalWorkspaceGlobal>()
                .windows
                .get(&win_key)
                .is_some_and(|e| e.read(cx).bound_window_id == Some(closed_id));
            if should_remove
                && let Some(ent) = cx
                    .global_mut::<LocalWorkspaceGlobal>()
                    .windows
                    .remove(&win_key)
            {
                // Synchronously cancel & abort any in-flight model download without waiting for
                // deferred GPUI entity drop scheduling.
                ent.update(cx, |st, _| {
                    if let Some(mut dl) = st.active_download.take() {
                        dl.cancel_and_abort();
                    }
                    st.download_gen = st.download_gen.saturating_add(1);
                    st.swarm_seeding_enabled = false;
                    st.swarm_pending_p2p_repo = None;
                });
            }
        }
    });

    entity.update(cx, |st, cx| {
        if st.capture_input.is_none() {
            st.bound_window_id = Some(live_win_id);
            st._window_close_sub = Some(close_sub);
            st.capture_input = Some(capture_input);
            st.pending_guide_edit_input = Some(pending_guide_edit_input);
            st.onefold_path_input = Some(onefold_path_input);
            st.swarm_filter_input = Some(swarm_filter_input);
            st.rag_filter_input = Some(rag_filter_input);
            st.website_url_input = Some(website_url_input);
            cx.notify();
        }
    });
}
