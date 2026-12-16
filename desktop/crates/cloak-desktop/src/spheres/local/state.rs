//! Per-window GPUI state for the 7-Pillar / 17-Page Local Workspace.
//!
//! Stored in a GPUI `Global` keyed by `window_id` so multiple windows never collide and
//! `workspace.rs` stays strictly untouched. Enforces:
//! - Monotonic generation tokens (`download_gen`, `scan_gen`, `import_gen`, `benchmark_gen`,
//!   `bench_submit_gen`, `legacy_import_gen`, `pqc_audit_gen`)
//! - Unconditional teardown when policy downgrades to `Local only` or `Offline Session`
//! - Read-only snapshot access (zero mutation during listing/rendering)

use crate::spheres::local::break_ui::{LocalInboxEntry, SnapshotRow};
use crate::spheres::local::catalog::{LocalPqcAuditReport, LoopbackServerEntry, ModelCategoryTab};
use crate::spheres::local::model_download::ActiveModelDownload;
use crate::spheres::local::registry::{LocalPage, direct_downloads_allowed};
use crate::state::LocalSubTab;
use cloak_core::models::{CatalogModelSpec, InstalledModelStatus};
use cloak_core::notebooks::{
    NotebookDocument, NotebookLibrarySnapshot, NotebookTemplateKind, ProposedCellEdit,
    build_template_cells, render_marimo_source,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::domains::benchmarks::{
    ActiveBenchmarkHandle, ActiveBenchmarkSubmitHandle, BenchProgress, BenchmarkSubmitPreview,
    StoredBenchReceipt,
};
use cloak_desktop_service::domains::legacy_chat_import::{LegacyChatImportReport, LegacyStoreKind};
use cloak_desktop_service::domains::preferences::OnefoldImportPreviewWithConflicts;
use cloak_ui_kit::BreakUiMode;
use gpui_kit::component::VirtualListScrollHandle;
use gpui_kit::component::diff::{DiffFile, DiffMode, DiffState};
use gpui_kit::component::input::InputState;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

pub(crate) type FileStamp = (SystemTime, u64);
pub(crate) type BenchStoreStamp = (Option<FileStamp>, Option<FileStamp>);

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

/// Scope passed to the `cloak-web` offline website capture helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) enum WebsiteImportScope {
    #[default]
    Page,
    Site,
}

impl WebsiteImportScope {
    pub const fn cli_arg(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Site => "site",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Page => "Single Page",
            Self::Site => "Site Docs",
        }
    }
}

/// One captured page returned by `cloak-web` and stored on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WebsitePage {
    pub url: String,
    pub title: String,
    pub text: String,
}

/// Preview payload returned by `cloak-web` prior to explicit user save.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WebsitePreview {
    pub pages: Vec<WebsitePage>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Persisted metadata for an offline website snapshot stored on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedWebsiteRecord {
    pub id: String,
    pub url: String,
    pub title: String,
    pub page_count: usize,
    pub saved_at: String,
    #[serde(default)]
    pub indexed: bool,
    #[serde(default)]
    pub rag_folder_id: Option<String>,
    #[serde(default)]
    pub index_error: Option<String>,
}

/// Cancellation handle for an active off-UI-thread `cloak-web` capture.
pub(crate) struct ActiveWebsiteImportHandle {
    pub url: String,
    pub scope: WebsiteImportScope,
    pub cancel: Arc<AtomicBool>,
}

impl Drop for ActiveWebsiteImportHandle {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

/// Explicit state machine for `Local -> Websites` capture, preview, and retry.
#[derive(Default)]
pub(crate) enum WebsiteImportPhase {
    #[default]
    Idle,
    InProgress {
        handle: ActiveWebsiteImportHandle,
    },
    Preview {
        url: String,
        scope: WebsiteImportScope,
        preview: WebsitePreview,
        saving: bool,
    },
    Failed {
        url: String,
        scope: WebsiteImportScope,
        message: String,
    },
}

/// Reopened persisted website snapshot displayed in the offline reader.
#[derive(Debug, Clone)]
pub(crate) struct OpenedWebsiteView {
    pub record: SavedWebsiteRecord,
    pub pages: Vec<WebsitePage>,
    pub selected_page_ix: usize,
}

/// Offline search hit returned from `websites/index.sqlite3`.
#[derive(Debug, Clone)]
pub(crate) struct WebsiteSearchHit {
    pub record_id: String,
    pub site_title: String,
    pub site_url: String,
    pub page_ix: usize,
    pub citation: String,
    pub snippet: String,
}

/// Real Privacy-Shield-scrubbed recipe preview over actual local workspace turns.
#[derive(Debug, Clone)]
pub(crate) struct RecipePreviewResult {
    pub format: &'static str,
    pub thread_count: usize,
    pub raw_turn_count: usize,
    pub included_record_count: usize,
    pub deduped_count: usize,
    pub secrets_redacted: usize,
    pub output_bytes: usize,
    pub approx_tokens: usize,
    pub full_jsonl: String,
    pub preview_excerpt: String,
    pub truncated_preview: bool,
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
    pub bench_submit_gen: u64,
    pub legacy_import_gen: u64,
    pub pqc_audit_gen: u64,
    pub notebook_load_gen: u64,
    pub notebook_mutate_gen: u64,
    pub notebook_launch_gen: u64,
    pub website_load_gen: u64,
    pub website_import_gen: u64,
    pub website_save_gen: u64,
    pub website_open_gen: u64,
    pub website_delete_gen: u64,
    pub website_search_gen: u64,
    pub recipe_gen: u64,

    // Transient notices & cross-sphere return link
    pub status_notice: Option<String>,
    pub return_deep_link: Option<(&'static str, &'static str)>,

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
    pub bench_receipts_loaded: bool,
    pub bench_store_stamp: Option<BenchStoreStamp>,
    pub bench_receipts: Vec<StoredBenchReceipt>,
    pub active_benchmark: Option<ActiveBenchmarkHandle>,
    pub bench_progress: Option<BenchProgress>,
    pub active_bench_submit: Option<ActiveBenchmarkSubmitHandle>,
    pub bench_pending_submit_preview: Option<BenchmarkSubmitPreview>,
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
    pub website_library_loading: bool,
    pub website_library_loaded: bool,
    pub website_scope: WebsiteImportScope,
    pub website_records: Vec<SavedWebsiteRecord>,
    pub website_import_phase: WebsiteImportPhase,
    pub website_opened: Option<OpenedWebsiteView>,
    pub website_store_notice: Option<String>,
    pub website_search_query: String,
    pub website_searching: bool,
    pub website_search_hits: Vec<WebsiteSearchHit>,
    pub websites_scroll: VirtualListScrollHandle,
    pub notebook_selected_id: String,
    pub notebook_selected_doc_id: Option<String>,
    pub notebook_selected_revision: u64,
    pub notebook_library_loading: bool,
    pub notebook_library_loaded: bool,
    pub notebook_library_snapshot: Option<NotebookLibrarySnapshot>,
    pub notebook_diff_mode: DiffMode,
    pub notebook_diff_label: String,
    pub notebook_diff_state: Option<Entity<DiffState>>,
    pub notebook_launch_notice: Option<String>,
    pub notebook_error_notice: Option<String>,
    pub recipe_format: &'static str,
    pub recipe_running: bool,
    pub recipe_preview: Option<RecipePreviewResult>,

    // Voice & Media
    pub voice_translate_pair: &'static str,
    pub media_scroll: VirtualListScrollHandle,

    // Inbox, AI Profile (Onefold v0.2.3), Memory & Projects
    pub inbox_items: Vec<LocalInboxEntry>,
    pub inbox_disk_loaded: bool,
    pub inbox_file_stamp: Option<(SystemTime, u64)>,
    pub inbox_corrupt_notice: Option<String>,
    pub inbox_selected_id: Option<String>,
    pub inbox_refused_notice: Option<String>,
    pub inbox_scroll: VirtualListScrollHandle,
    pub snapshots: Vec<SnapshotRow>,
    pub snapshots_disk_loaded: bool,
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
    pub website_search_input: Option<Entity<InputState>>,
    pub website_question_input: Option<Entity<InputState>>,
    pub bench_endpoint_input: Option<Entity<InputState>>,
    pub bench_model_input: Option<Entity<InputState>>,
    pub inbox_note_input: Option<Entity<InputState>>,
    pub legacy_import_path_input: Option<Entity<InputState>>,
    pub notebook_import_path_input: Option<Entity<InputState>>,

    // Secrets & SSH + nested Local PQC Audit (always run off UI thread)
    pub secrets_broker_running: bool,
    pub git_signing_only: bool,
    pub pqc_audit_running: bool,
    pub pqc_audit_report: Option<LocalPqcAuditReport>,
    pub pqc_scroll: VirtualListScrollHandle,

    // Offline Packs, Archive v2, Legacy Chat Continuity, Local Access
    pub offline_pack_levels: BTreeMap<String, u8>,
    pub packs_scroll: VirtualListScrollHandle,
    pub legacy_import_running: bool,
    pub legacy_import_kind: Option<LegacyStoreKind>,
    pub legacy_import_report: Option<LegacyChatImportReport>,
    pub legacy_import_error: Option<String>,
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
            bench_submit_gen: 1,
            legacy_import_gen: 1,
            pqc_audit_gen: 1,
            notebook_load_gen: 1,
            notebook_mutate_gen: 1,
            notebook_launch_gen: 1,
            website_load_gen: 1,
            website_import_gen: 1,
            website_save_gen: 1,
            website_open_gen: 1,
            website_delete_gen: 1,
            website_search_gen: 1,
            recipe_gen: 1,
            status_notice: None,
            return_deep_link: None,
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
            bench_receipts_loaded: false,
            bench_store_stamp: None,
            bench_receipts: Vec::new(),
            active_benchmark: None,
            bench_progress: None,
            active_bench_submit: None,
            bench_pending_submit_preview: None,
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
            website_library_loading: false,
            website_library_loaded: false,
            website_scope: WebsiteImportScope::Page,
            website_records: Vec::new(),
            website_import_phase: WebsiteImportPhase::Idle,
            website_opened: None,
            website_store_notice: None,
            website_search_query: String::new(),
            website_searching: false,
            website_search_hits: Vec::new(),
            websites_scroll: VirtualListScrollHandle::new(),
            notebook_selected_id: "bioemu2-mlx".into(),
            notebook_selected_doc_id: None,
            notebook_selected_revision: 0,
            notebook_library_loading: false,
            notebook_library_loaded: false,
            notebook_library_snapshot: None,
            notebook_diff_mode: DiffMode::Unified,
            notebook_diff_label: String::new(),
            notebook_diff_state: None,
            notebook_launch_notice: None,
            notebook_error_notice: None,
            recipe_format: "ChatML JSONL",
            recipe_running: false,
            recipe_preview: None,
            voice_translate_pair: "English -> Spanish (offline)",
            media_scroll: VirtualListScrollHandle::new(),
            inbox_items: Vec::new(),
            inbox_disk_loaded: false,
            inbox_file_stamp: None,
            inbox_corrupt_notice: None,
            inbox_selected_id: None,
            inbox_refused_notice: None,
            inbox_scroll: VirtualListScrollHandle::new(),
            snapshots: Vec::new(),
            snapshots_disk_loaded: false,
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
            website_search_input: None,
            website_question_input: None,
            bench_endpoint_input: None,
            bench_model_input: None,
            inbox_note_input: None,
            legacy_import_path_input: None,
            notebook_import_path_input: None,
            secrets_broker_running: false,
            git_signing_only: true,
            pqc_audit_running: false,
            pqc_audit_report: None,
            pqc_scroll: VirtualListScrollHandle::new(),
            offline_pack_levels,
            packs_scroll: VirtualListScrollHandle::new(),
            legacy_import_running: false,
            legacy_import_kind: None,
            legacy_import_report: None,
            legacy_import_error: None,
        }
    }
}

impl LocalUiState {
    fn cancel_online_jobs(&mut self) {
        if let Some(mut dl) = self.active_download.take() {
            dl.cancel_and_abort();
        }
        self.download_gen = self.download_gen.saturating_add(1);
        if let Some(mut sub) = self.active_bench_submit.take() {
            sub.cancel_and_abort();
        }
        self.bench_submit_gen = self.bench_submit_gen.saturating_add(1);
        self.bench_pending_submit_preview = None;
        self.swarm_seeding_enabled = false;
        self.swarm_pending_p2p_repo = None;
        if matches!(
            self.website_import_phase,
            WebsiteImportPhase::InProgress { .. }
        ) {
            self.website_import_phase = WebsiteImportPhase::Idle;
        }
        self.website_import_gen = self.website_import_gen.saturating_add(1);
    }

    pub fn on_session_locked(&mut self) {
        self.cancel_online_jobs();
        self.website_open_gen = self.website_open_gen.saturating_add(1);
        self.website_search_gen = self.website_search_gen.saturating_add(1);
        self.notebook_launch_gen = self.notebook_launch_gen.saturating_add(1);
        self.recipe_gen = self.recipe_gen.saturating_add(1);
        self.recipe_running = false;
        self.recipe_preview = None;
        self.website_opened = None;
        self.website_searching = false;
        self.website_search_hits.clear();
        self.notebook_launch_notice = None;
    }

    fn cancel_all_jobs(&mut self) {
        self.cancel_online_jobs();
        if let Some(mut bench) = self.active_benchmark.take() {
            bench.request_cancel();
        }
        self.benchmark_gen = self.benchmark_gen.saturating_add(1);
        self.bench_running = false;
        self.bench_progress = None;
        self.legacy_import_gen = self.legacy_import_gen.saturating_add(1);
        self.legacy_import_running = false;
        self.notebook_load_gen = self.notebook_load_gen.saturating_add(1);
        self.notebook_mutate_gen = self.notebook_mutate_gen.saturating_add(1);
        self.notebook_launch_gen = self.notebook_launch_gen.saturating_add(1);
        self.notebook_library_loading = false;
        self.notebook_library_loaded = false;
        self.website_load_gen = self.website_load_gen.saturating_add(1);
        self.website_save_gen = self.website_save_gen.saturating_add(1);
        self.website_open_gen = self.website_open_gen.saturating_add(1);
        self.website_delete_gen = self.website_delete_gen.saturating_add(1);
        self.website_search_gen = self.website_search_gen.saturating_add(1);
        self.website_library_loading = false;
        self.website_library_loaded = false;
        self.website_import_phase = WebsiteImportPhase::Idle;
        self.website_opened = None;
        self.website_searching = false;
        self.website_search_hits.clear();
        self.recipe_gen = self.recipe_gen.saturating_add(1);
        self.recipe_running = false;
        self.recipe_preview = None;
    }

    pub fn enforce_policy_teardown(
        &mut self,
        policy_epoch: u64,
        profile: SecurityProfile,
        offline_enforced: bool,
    ) -> Option<(CatalogModelSpec, PathBuf)> {
        let online_allowed = direct_downloads_allowed(profile, offline_enforced);
        let has_bench_submit =
            self.active_bench_submit.is_some() || self.bench_pending_submit_preview.is_some();
        let has_website = matches!(
            self.website_import_phase,
            WebsiteImportPhase::InProgress { .. }
        );
        let has_online = self.active_download.is_some()
            || has_bench_submit
            || has_website
            || self.swarm_seeding_enabled
            || self.swarm_pending_p2p_repo.is_some();
        let downgraded = (self.last_online_allowed && !online_allowed)
            || (self.last_policy_epoch != policy_epoch && !online_allowed)
            || (!online_allowed && has_online);
        if online_allowed {
            self.blocked_download_label = None;
        }
        let mut aborted_model = None;
        if downgraded {
            let had_dl = self.active_download.is_some();
            let had_swarm = self.swarm_seeding_enabled || self.swarm_pending_p2p_repo.is_some();
            let had_submit = has_bench_submit;
            if let Some(mut dl) = self.active_download.take() {
                dl.cancel_and_abort();
                aborted_model = Some((dl.spec.clone(), dl.models_dir.clone()));
            }
            self.download_gen = self.download_gen.saturating_add(1);
            if let Some(mut sub) = self.active_bench_submit.take() {
                sub.cancel_and_abort();
            }
            self.bench_submit_gen = self.bench_submit_gen.saturating_add(1);
            self.bench_pending_submit_preview = None;
            self.swarm_seeding_enabled = false;
            self.swarm_pending_p2p_repo = None;
            if has_website {
                self.website_import_phase = WebsiteImportPhase::Idle;
            }
            self.website_import_gen = self.website_import_gen.saturating_add(1);
            self.status_notice = match (had_dl, had_swarm, had_submit, has_website) {
                (true, true, _, _) => Some(
                    "Privacy mode tightened: cancelled model download and stopped P2P seeding."
                        .into(),
                ),
                (true, false, _, _) => {
                    Some("Privacy mode tightened: cancelled active model download.".into())
                }
                (false, true, _, _) => Some(
                    "Privacy mode tightened: stopped P2P seeding and cleared pending P2P request."
                        .into(),
                ),
                (false, false, true, _) => Some(
                    "Privacy mode tightened: cancelled opt-in benchmark submission immediately."
                        .into(),
                ),
                (false, false, false, true) => {
                    Some("Privacy mode tightened: cancelled active website capture.".into())
                }
                (false, false, false, false) => self.status_notice.take(),
            };
        }
        self.last_policy_epoch = policy_epoch;
        self.last_online_allowed = online_allowed;
        aborted_model
    }

    pub fn selected_notebook_doc(&self) -> Option<&NotebookDocument> {
        let doc_id = self.notebook_selected_doc_id.as_deref()?;
        self.notebook_library_snapshot
            .as_ref()?
            .notebooks
            .iter()
            .find(|d| d.document_id == doc_id)
    }

    pub fn ensure_notebook_diff(&mut self, cx: &mut App) -> Entity<DiffState> {
        if self.notebook_diff_state.is_none() {
            self.rebuild_notebook_diff(cx);
        }
        self.notebook_diff_state.clone().expect("diff initialized")
    }

    pub fn rebuild_notebook_diff(&mut self, cx: &mut App) {
        let (rev, label, patch) = if let Some(doc) = self.selected_notebook_doc() {
            let (l, p) = build_document_diff(doc);
            (doc.local_document_revision, l, p)
        } else {
            let (l, p) = build_template_preview_diff(&self.notebook_selected_id);
            (0, l, p)
        };
        self.notebook_selected_revision = rev;
        let files = DiffFile::parse(&patch).unwrap_or_default();
        let mode = self.notebook_diff_mode;
        self.notebook_diff_label = label;
        self.notebook_diff_state = Some(cx.new(|cx| DiffState::new(files, cx).with_mode(mode)));
    }
}

fn format_source_as_unified_diff(rel_path: &str, source: &str) -> String {
    let lines: Vec<&str> = source.lines().take(240).collect();
    let line_count = lines.len().max(1);
    let mut out = format!(
        "diff --git a/{rel_path} b/{rel_path}\n--- /dev/null\n+++ b/{rel_path}\n@@ -0,0 +1,{line_count} @@\n"
    );
    if lines.is_empty() {
        out.push_str("+# (empty notebook)\n");
    } else {
        for line in lines {
            out.push('+');
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn format_cell_edit_unified_diff(doc: &NotebookDocument, prop: &ProposedCellEdit) -> String {
    let rel_path = format!("notebooks/{}/{}.py", doc.document_id, prop.cell_id);
    let old_code = doc
        .cells
        .iter()
        .find(|c| c.cell_id == prop.cell_id)
        .map(|c| c.code.as_str())
        .unwrap_or("");
    let old_lines: Vec<&str> = old_code.lines().collect();
    let new_lines: Vec<&str> = prop.proposed_code.lines().collect();
    let prefix = old_lines
        .iter()
        .zip(&new_lines)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = old_lines[prefix..]
        .iter()
        .rev()
        .zip(new_lines[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let old_mid_end = old_lines.len() - suffix;
    let new_mid_end = new_lines.len() - suffix;
    let mut out = format!(
        "diff --git a/{rel_path} b/{rel_path}\n--- a/{rel_path}\n+++ b/{rel_path}\n\
         @@ -{},{} +{},{} @@\n",
        usize::from(!old_lines.is_empty()),
        old_lines.len(),
        usize::from(!new_lines.is_empty()),
        new_lines.len(),
    );
    for line in &old_lines[..prefix] {
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    for line in &old_lines[prefix..old_mid_end] {
        out.push('-');
        out.push_str(line);
        out.push('\n');
    }
    for line in &new_lines[prefix..new_mid_end] {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    for line in &old_lines[old_mid_end..] {
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    out
}

pub(crate) fn build_document_diff(doc: &NotebookDocument) -> (String, String) {
    if let Some(prop) = doc.proposed_edits.iter().find(|p| !p.committed) {
        let label = format!(
            "Proposed Cell Edit · {} · {} (rev {})",
            doc.title, prop.cell_id, doc.local_document_revision
        );
        return (label, format_cell_edit_unified_diff(doc, prop));
    }
    let source = render_marimo_source(&doc.title, &doc.dependencies, &doc.cells);
    let rel_path = format!("notebooks/{}/notebook.py", doc.document_id);
    let label = format!(
        "Saved Notebook · {} (rev {} · {} cells)",
        doc.title,
        doc.local_document_revision,
        doc.cells.len()
    );
    (label, format_source_as_unified_diff(&rel_path, &source))
}

pub(crate) fn build_template_preview_diff(template_slug: &str) -> (String, String) {
    let kind =
        NotebookTemplateKind::parse(template_slug).unwrap_or(NotebookTemplateKind::BioEmu2Mlx);
    let deps = kind.dependencies();
    let cells = build_template_cells(kind);
    let source = render_marimo_source(kind.default_title(), &deps, &cells);
    let rel_path = format!("template-preview/{}.py", kind.id());
    let label = format!(
        "Template Preview (unsaved) · {} ({} cells)",
        kind.default_title(),
        cells.len()
    );
    (label, format_source_as_unified_diff(&rel_path, &source))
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

pub(crate) fn ensure_local_inputs(window_id: &str, window: &mut Window, cx: &mut App) {
    let live_win_id = window.window_handle().window_id();
    let mut entity = local_ui_entity(window_id, cx);
    let (rebound, uninit) = {
        let st = entity.read(cx);
        (
            st.bound_window_id.is_some_and(|prev| prev != live_win_id),
            st.capture_input.is_none(),
        )
    };
    if rebound {
        entity.update(cx, |st, _| st.cancel_all_jobs());
        entity = cx.new(|_| LocalUiState::default());
        cx.global_mut::<LocalWorkspaceGlobal>()
            .windows
            .insert(window_id.to_owned(), entity.clone());
    } else if !uninit {
        return;
    }

    let mk = |ph: &'static str, w: &mut Window, cx: &mut App| {
        cx.new(|cx| InputState::new(w, cx).placeholder(ph))
    };
    let capture_input = mk("Remember that I want the change first...", window, cx);
    let pending_guide_edit_input = mk(
        "Review or edit full-length proposal before saving...",
        window,
        cx,
    );
    let onefold_path_input = mk(
        "Explicit Onefold folder path (read-only, e.g. /path/to/onefold)",
        window,
        cx,
    );
    let swarm_filter_input = mk(
        "Search OpenFace offline witness catalog (Nemotron, Qwen, DeepSeek)...",
        window,
        cx,
    );
    let rag_filter_input = mk("Search approved local folders & citations...", window, cx);
    let website_url_input = mk(
        "https://docs.example.org/guide (import & preview offline Markdown)",
        window,
        cx,
    );
    let website_search_input = mk("Search saved offline website snapshots...", window, cx);
    let website_question_input = mk(
        "Ask Local AI about this saved page (e.g. What are the main points?)...",
        window,
        cx,
    );
    let bench_endpoint_input = mk(
        "Loopback endpoint (default http://127.0.0.1:8742, localhost, or [::1])",
        window,
        cx,
    );
    let bench_model_input = mk(
        "Optional model ID (leave blank to auto-discover via /v1/models)",
        window,
        cx,
    );
    let inbox_note_input = mk(
        "Capture a local note into Private Inbox (saved to private-inbox/items.json)...",
        window,
        cx,
    );
    let legacy_import_path_input = mk(
        "Optional legacy 0.11.5 data folder (blank uses default OS Cloak path)",
        window,
        cx,
    );
    let notebook_import_path_input = mk(
        "Local .ipynb or .py file path to import as a read-only marimo notebook...",
        window,
        cx,
    );

    let win_key = window_id.to_owned();
    let close_sub = cx.on_window_closed(move |cx, closed_id| {
        if closed_id == live_win_id
            && cx.has_global::<LocalWorkspaceGlobal>()
            && cx
                .global::<LocalWorkspaceGlobal>()
                .windows
                .get(&win_key)
                .is_some_and(|e| e.read(cx).bound_window_id == Some(closed_id))
            && let Some(ent) = cx
                .global_mut::<LocalWorkspaceGlobal>()
                .windows
                .remove(&win_key)
        {
            ent.update(cx, |st, _| st.cancel_all_jobs());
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
            st.website_search_input = Some(website_search_input);
            st.website_question_input = Some(website_question_input);
            st.bench_endpoint_input = Some(bench_endpoint_input);
            st.bench_model_input = Some(bench_model_input);
            st.inbox_note_input = Some(inbox_note_input);
            st.legacy_import_path_input = Some(legacy_import_path_input);
            st.notebook_import_path_input = Some(notebook_import_path_input);
            cx.notify();
        }
    });
}
