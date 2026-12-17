//! Window-scoped Chat & Agent UI entity state (`window.use_keyed_state`),
//! holding GPUI Kit `MessageScrollerState`, `DiffState`, search/rename/steer inputs,
//! per-thread scroll offsets, generation tokens, and dev-only `BreakUiMode`.

use crate::state::AppSession;
use crate::workspace::WorkspaceWindow;
use cloak_desktop_service::domains::voice::VoiceDomainSnapshot;
use cloak_desktop_service::{DesktopService, WorkspaceAgentSnapshot};
use cloak_ui_kit::{
    INPUT_MAX_NAME, INPUT_MAX_PATH, INPUT_MAX_PROMPT, WindowStateStore, WindowStoreGlobal,
    capped_input, ensure_global_window_eviction,
};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    diff::{DiffFile, DiffMode, DiffState},
    input::InputState,
    message_scroller::MessageScrollerState,
};
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet};

/// Per-window persisted Chat UI flags surviving sphere unmount/remount (`Chat -> Work -> Chat`)
/// and evicted automatically when the window closes.
#[derive(Debug, Clone, Copy)]
struct ChatSidebarPref {
    open: bool,
    narrow_preview_320: bool,
    model_importing: bool,
    model_import_gen: u64,
    model_import_svc_gen: u64,
}

impl Default for ChatSidebarPref {
    fn default() -> Self {
        Self {
            open: true,
            narrow_preview_320: false,
            model_importing: false,
            model_import_gen: 0,
            model_import_svc_gen: 0,
        }
    }
}

#[derive(Default)]
struct ChatSidebarPrefGlobal(WindowStateStore<ChatSidebarPref>);

impl Global for ChatSidebarPrefGlobal {}

impl WindowStoreGlobal<ChatSidebarPref> for ChatSidebarPrefGlobal {
    fn store(&self) -> &WindowStateStore<ChatSidebarPref> {
        &self.0
    }

    fn store_mut(&mut self) -> &mut WindowStateStore<ChatSidebarPref> {
        &mut self.0
    }
}

pub(crate) fn load_sidebar_open(window_id: &str, window: &mut Window, cx: &mut App) -> bool {
    ensure_global_window_eviction::<ChatSidebarPref, ChatSidebarPrefGlobal>(window_id, window, cx);
    cx.try_global::<ChatSidebarPrefGlobal>()
        .is_none_or(|g| g.0.read_for(window_id).open)
}

pub(crate) fn set_sidebar_open(window_id: &str, open: bool, window: &mut Window, cx: &mut App) {
    ensure_global_window_eviction::<ChatSidebarPref, ChatSidebarPrefGlobal>(window_id, window, cx);
    cx.default_global::<ChatSidebarPrefGlobal>()
        .0
        .entry_mut(window_id)
        .open = open;
}

pub(crate) fn is_chat_narrow_320(window_id: &str, cx: &App) -> bool {
    cloak_ui_kit::SHOW_BREAK_UI
        && cx
            .try_global::<ChatSidebarPrefGlobal>()
            .is_some_and(|g| g.0.read_for(window_id).narrow_preview_320)
}

pub(crate) fn toggle_chat_narrow_320(window_id: &str, window: &mut Window, cx: &mut App) {
    if !cloak_ui_kit::SHOW_BREAK_UI {
        return;
    }
    ensure_global_window_eviction::<ChatSidebarPref, ChatSidebarPrefGlobal>(window_id, window, cx);
    let entry = cx
        .default_global::<ChatSidebarPrefGlobal>()
        .0
        .entry_mut(window_id);
    entry.narrow_preview_320 = !entry.narrow_preview_320;
}

pub(crate) fn is_chat_model_importing(
    window_id: &str,
    locked: bool,
    svc_gen: u64,
    cx: &App,
) -> bool {
    if locked {
        return false;
    }
    cx.try_global::<ChatSidebarPrefGlobal>().is_some_and(|g| {
        let p = g.0.read_for(window_id);
        p.model_importing && p.model_import_svc_gen == svc_gen
    })
}

pub(crate) fn begin_chat_model_import(
    window_id: &str,
    svc_gen: u64,
    window: &mut Window,
    cx: &mut App,
) -> Option<u64> {
    ensure_global_window_eviction::<ChatSidebarPref, ChatSidebarPrefGlobal>(window_id, window, cx);
    let entry = cx
        .default_global::<ChatSidebarPrefGlobal>()
        .0
        .entry_mut(window_id);
    if entry.model_importing && entry.model_import_svc_gen == svc_gen {
        return None;
    }
    entry.model_import_gen = entry.model_import_gen.saturating_add(1).max(1);
    entry.model_import_svc_gen = svc_gen;
    entry.model_importing = true;
    Some(entry.model_import_gen)
}

pub(crate) fn finish_chat_model_import(window_id: &str, import_gen: u64, cx: &mut App) {
    if !cx.has_global::<ChatSidebarPrefGlobal>() {
        return;
    }
    cx.update_global::<ChatSidebarPrefGlobal, _>(|g, _| {
        if let Some(entry) = g.0.windows.get_mut(window_id)
            && entry.model_import_gen == import_gen
        {
            entry.model_importing = false;
        }
    });
}

/// Reusable small muted helper label across Chat submodules.
pub(crate) fn muted_xs(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// Reusable active/inactive `xsmall` toggle button across Chat submodules.
pub(crate) fn toggle_xsmall_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
) -> Button {
    let btn = Button::new(id).xsmall().label(label);
    if active { btn.primary() } else { btn.ghost() }
}

/// Shared immutable rendering context passed across Chat submodules (avoids long argument lists).
pub(crate) struct ChatViewCtx<'a> {
    pub ws: &'a WorkspaceAgentSnapshot,
    pub voice: &'a VoiceDomainSnapshot,
    pub sess: &'a AppSession,
    pub ui: &'a Entity<ChatUiState>,
    pub chat_input: &'a Entity<InputState>,
    pub service: &'a DesktopService,
    pub parent: &'a Entity<WorkspaceWindow>,
}

/// Active tab inside the collapsible `Chat -> Details` drawer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DetailsTab {
    #[default]
    Summary,
    Preferences,
    ToolsAndCloud,
    StorageAndGuest,
}

impl DetailsTab {
    pub const ALL: &'static [Self] = &[
        Self::Summary,
        Self::Preferences,
        Self::ToolsAndCloud,
        Self::StorageAndGuest,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Summary => "chat-details-tab-summary",
            Self::Preferences => "chat-details-tab-prefs",
            Self::ToolsAndCloud => "chat-details-tab-tools",
            Self::StorageAndGuest => "chat-details-tab-storage",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Summary => "Summary",
            Self::Preferences => "Preferences",
            Self::ToolsAndCloud => "Tools & Cloud",
            Self::StorageAndGuest => "Storage & Guest",
        }
    }
}

/// Window-local interactive state for the unified Chat & Agent sphere.
/// Created via `window.use_keyed_state`, so dropping the window releases 100% of entities.
pub(crate) struct ChatUiState {
    pub scroller: Entity<MessageScrollerState>,
    pub scroller_thread_key: String,
    pub scroller_count: usize,
    pub saved_scroll_tops: BTreeMap<String, ListOffset>,

    pub diff_state: Entity<DiffState>,
    pub diff_cache_key: Option<(String, String)>,
    pub diff_mode: DiffMode,
    pub diff_soft_wrap: bool,
    pub show_exact_diff: bool,
    pub before_after_path: Option<String>,

    pub search_input: Entity<InputState>,
    pub search_cache_query: String,
    pub search_cache_revision: u64,
    pub search_cache_live_draft: String,
    pub search_cache_active_thread_id: String,
    pub search_cache_active_popped_out: bool,
    pub search_cache_matched_ids: Option<BTreeSet<String>>,
    pub rename_input: Entity<InputState>,
    pub renaming_thread_id: Option<String>,
    pub folder_input: Entity<InputState>,
    pub folder_picker_open: bool,
    pub steer_input: Entity<InputState>,
    pub excerpt_input: Entity<InputState>,
    pub model_import_input: Entity<InputState>,

    pub sidebar_open: bool,
    pub details_open: bool,
    pub details_tab: DetailsTab,
    pub picker_open: bool,
    pub picker_group: String,
    pub show_prefs_strip: bool,
    pub show_model_import: bool,
    pub model_import_gen: u64,
    pub model_import_session_sub: Option<Subscription>,

    pub ui_generation: u64,
    pub status_toast: Option<(u64, String)>,
    pub active_draft_thread_id: String,
    pub restored_draft_run_gen: u64,
    pub dictation_generation: Option<u64>,
    pub last_synced_dictated_draft: String,
    pub last_playback_error: Option<String>,
}

impl ChatUiState {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let scroller =
            cx.new(|cx| MessageScrollerState::new(0, cx).with_uniform_item_height(px(84.)));
        let diff_state = cx.new(|cx| DiffState::new(Vec::new(), cx));
        let search_input =
            cx.new(|cx| capped_input(window, cx, "Search conversations...", INPUT_MAX_NAME));
        let rename_input =
            cx.new(|cx| capped_input(window, cx, "Rename conversation...", INPUT_MAX_NAME));
        let folder_input =
            cx.new(|cx| capped_input(window, cx, "Choose a project folder…", INPUT_MAX_PATH));
        let steer_input = cx.new(|cx| {
            capped_input(
                window,
                cx,
                "Steer or queue a follow-up...",
                INPUT_MAX_PROMPT,
            )
        });
        let excerpt_input = cx.new(|cx| {
            capped_input(
                window,
                cx,
                "Optional reviewed excerpt for the new chat...",
                8_192,
            )
        });
        let model_import_input = cx.new(|cx| {
            capped_input(
                window,
                cx,
                "Choose a .gguf model file or MLX folder…",
                INPUT_MAX_PATH,
            )
        });
        Self {
            scroller,
            scroller_thread_key: String::new(),
            scroller_count: 0,
            saved_scroll_tops: BTreeMap::new(),
            diff_state,
            diff_cache_key: None,
            diff_mode: DiffMode::Unified,
            diff_soft_wrap: true,
            show_exact_diff: false,
            before_after_path: None,
            search_input,
            search_cache_query: String::new(),
            search_cache_revision: 0,
            search_cache_live_draft: String::new(),
            search_cache_active_thread_id: String::new(),
            search_cache_active_popped_out: false,
            search_cache_matched_ids: None,
            rename_input,
            renaming_thread_id: None,
            folder_input,
            folder_picker_open: false,
            steer_input,
            excerpt_input,
            model_import_input,
            sidebar_open: true,
            details_open: false,
            details_tab: DetailsTab::Summary,
            picker_open: false,
            picker_group: "Local".into(),
            show_prefs_strip: true,
            show_model_import: false,
            model_import_gen: 0,
            model_import_session_sub: None,
            ui_generation: 1,
            status_toast: None,
            active_draft_thread_id: String::new(),
            restored_draft_run_gen: 0,
            dictation_generation: None,
            last_synced_dictated_draft: String::new(),
            last_playback_error: None,
        }
    }

    pub fn bump_gen_and_toast(&mut self, msg: impl Into<String>) -> u64 {
        self.ui_generation = self.ui_generation.saturating_add(1);
        let next_gen = self.ui_generation;
        self.status_toast = Some((next_gen, msg.into()));
        next_gen
    }

    /// Synchronizes the virtualized `MessageScrollerState` across thread switches,
    /// pop-out dock returns, and `/break-ui` modes while saving & restoring per-thread scroll offsets.
    pub fn sync_scroller(
        &mut self,
        thread_key: &str,
        item_count: usize,
        returned_scroll: Option<ListOffset>,
        cx: &mut Context<Self>,
    ) {
        if let Some(off) = returned_scroll {
            self.saved_scroll_tops.insert(thread_key.to_owned(), off);
        }
        if self.scroller_thread_key != thread_key {
            if !self.scroller_thread_key.is_empty() {
                let prev_top = self.scroller.read(cx).logical_scroll_top();
                self.saved_scroll_tops
                    .insert(self.scroller_thread_key.clone(), prev_top);
            }
            self.scroller_thread_key = thread_key.to_owned();
            self.scroller_count = item_count;
            let saved = self.saved_scroll_tops.get(thread_key).copied();
            self.scroller.update(cx, |sc, cx| {
                sc.reset(item_count, cx);
                if let Some(off) = saved
                    && off.item_ix < item_count
                {
                    sc.scroll_to_offset(off, cx);
                } else if item_count > 0 {
                    sc.scroll_to_end(cx);
                }
            });
        } else {
            if self.scroller_count != item_count {
                let prev = self.scroller_count;
                self.scroller_count = item_count;
                self.scroller.update(cx, |sc, cx| {
                    if item_count > prev && item_count - prev <= 16 {
                        sc.append(item_count - prev, cx);
                    } else {
                        sc.reset(item_count, cx);
                    }
                });
            }
            if let Some(off) = returned_scroll
                && off.item_ix < item_count
            {
                self.scroller.update(cx, |sc, cx| {
                    sc.scroll_to_offset(off, cx);
                });
            }
        }
    }

    /// Returns true only when `(patch_id, candidate_digest)` differs from the cached `DiffState`.
    pub fn needs_diff_sync(&self, patch_id: &str, digest: &str) -> bool {
        self.diff_cache_key
            .as_ref()
            .is_none_or(|(pid, dig)| pid != patch_id || dig != digest)
    }

    /// Synchronizes `DiffState` ONLY when `(patch_id, candidate_digest)` changes.
    pub fn sync_diff(
        &mut self,
        patch_id: &str,
        digest: &str,
        unified_diff: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.needs_diff_sync(patch_id, digest) {
            return;
        }
        self.diff_cache_key = Some((patch_id.to_owned(), digest.to_owned()));
        let parsed = DiffFile::parse(unified_diff).unwrap_or_default();
        self.diff_state.update(cx, |ds, cx| {
            ds.set_files(parsed, cx);
        });
    }
}
