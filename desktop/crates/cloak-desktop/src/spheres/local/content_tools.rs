//! Pillar 3 (`Files`: `library`, `websites`, `notebooks`, `recipes`) and
//! Pillar 4 (`Voice & Media`: `voice`, `media`) renderers powered by `cloak-ui-kit`.

use crate::spheres::local::break_ui::{media_items_for_mode, rag_hits_for_mode, websites_for_mode};
use crate::spheres::local::registry::{
    LocalPage, direct_downloads_allowed, local_boundary_pill, local_page_shell, render_empty_state,
    render_inline_mode_switch_bar, render_virtual_or_empty, render_virtual_rows, vrow_line,
};
use crate::spheres::local::state::{
    ActiveWebsiteImportHandle, OpenedWebsiteView, RecipePreviewResult, SavedWebsiteRecord,
    WebsiteImportPhase, WebsiteImportScope, WebsitePage, WebsitePreview, WebsiteSearchHit,
    local_ui_entity,
};
use crate::state::CloakSphere;
use crate::workspace::WorkspaceWindow;
use chrono::{SecondsFormat, Utc};
use cloak_core::notebooks::{
    MARIMO_SANDBOX_HONESTY_NOTICE, NotebookDocument, NotebookLibrarySnapshot,
    NotebookNetworkPolicy, NotebookRuntimeKind, NotebookService, NotebookTemplateKind,
    NotebookTrustLevel, PINNED_MARIMO_VERSION, PINNED_PYTHON_VERSION, notebook_template_catalog,
    trust_allows_runtime,
};
use cloak_core::privacy_shield::PrivacyShield;
use cloak_core::rag::media::{MediaCollection, digest as media_sha256_digest};
use cloak_core::rag::{LocalFolderRagIndex, RagError, RagFolderSummary, verify_passage};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::storage::{
    make_owner_only_dir, read_bounded_regular_file_if_present, reject_symlink_path, with_file_lock,
    write_owner_only_atomically,
};
use cloak_desktop_service::{ConversationThread, ProjectGrant};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, PrivacyBadgeTone, act_btn, action_row, banner, btn, btn_pair,
    card_box, choice_btn, clamped_sheet, compact_label, end_truncate, format_bytes, grouped_rows,
    header_bar, human_plural, input_bar, kv_sub, metrics_rows, middle_truncate, page_header, pick,
    quiet_value, row_sub, row_wrap, section_heading_xs, section_sub, selectable_mono,
    selectable_row, selectable_text, window_mount_hook, wrap_bar,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _,
    diff::{Diff, DiffChangeIndicator, DiffMode},
    h_flex,
    input::{Input, InputEvent},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use uuid::Uuid;

const MAX_BROWSE_PASSAGES: usize = 200;
const MAX_SEARCH_HITS: usize = 80;
const MAX_MEDIA_DIGEST_FILES: usize = 256;
const MAX_NOTEBOOK_IMPORT_BYTES: u64 = 4 * 1024 * 1024;
const DEFAULT_MARIMO_LOOPBACK_PORT: u16 = 2718;
const MAX_WEBSITE_LIBRARY_BYTES: u64 = 8 * 1024 * 1024;
const MAX_WEBSITE_PAGES_BYTES: u64 = 16 * 1024 * 1024;
const MAX_WEBSITE_STDOUT_BYTES: usize = 16 * 1024 * 1024;
const MAX_WEBSITE_STDERR_BYTES: usize = 256 * 1024;
const WEBSITE_IMPORT_TIMEOUT: Duration = Duration::from_secs(60);
const WEBSITE_HELPER_MISSING_MSG: &str =
    "Offline website capture helper (cloak-web) is not installed in this build.";
const WEBSITE_SSRF_BLOCKED_MSG: &str = "Local and private network addresses cannot be imported.";

type ClickCallback = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

struct ReadyQueryHandle {
    grant_id: String,
    grant_name: String,
    folder_root: PathBuf,
    rag_folder_id: String,
    index: Arc<Mutex<LocalFolderRagIndex>>,
}

/// Target verified against live disk state before opening, copying, or attaching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CitationTarget {
    Passage {
        folder_root: PathBuf,
        relative_path: String,
        citation: String,
        indexed_text: String,
    },
    Media {
        folder_root: PathBuf,
        relative_path: String,
        expected_sha256: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CitationAction {
    Inspect,
    Copy,
    Attach,
}

#[derive(Debug, Clone)]
struct IndexedMediaEntry {
    id: String,
    grant_name: String,
    folder_root: PathBuf,
    relative_path: String,
    kind: &'static str,
    size_bytes: u64,
    sha256: String,
}

#[derive(Debug, Clone)]
struct LiveRagHit {
    id: String,
    grant_name: String,
    folder_root: Option<PathBuf>,
    rel_path: String,
    citation: String,
    snippet: String,
    tags: String,
    is_live: bool,
}

#[derive(Debug, Clone)]
struct VerifiedExcerpt {
    title: String,
    citation_or_digest: String,
    body: String,
    folder_label: String,
    is_media: bool,
}

enum FolderIndexHandle {
    Scanning {
        active: Arc<AtomicBool>,
    },
    Ready {
        grant_name: String,
        folder_root: PathBuf,
        summary: RagFolderSummary,
        index: Arc<Mutex<LocalFolderRagIndex>>,
        media: Vec<IndexedMediaEntry>,
    },
    Failed {
        grant_name: String,
        reason: String,
    },
}

impl Drop for FolderIndexHandle {
    fn drop(&mut self) {
        if let Self::Scanning { active } = self {
            active.store(false, Ordering::Release);
        }
    }
}

struct ScannedFolderResult {
    grant_name: String,
    folder_root: PathBuf,
    summary: RagFolderSummary,
    index: Arc<Mutex<LocalFolderRagIndex>>,
    media: Vec<IndexedMediaEntry>,
}

/// Per-window live local RAG & media index state stored cleanly outside `local/state.rs`.
struct LibraryRagState {
    bound_window_id: Option<WindowId>,
    _window_close_sub: Option<Subscription>,
    _session_sub: Option<Subscription>,
    _rag_input_sub: Option<Subscription>,
    _website_search_input_sub: Option<Subscription>,
    scan_gen: u64,
    search_gen: u64,
    verify_gen: u64,
    renewal_gen: u64,
    search_cancel: Option<Arc<AtomicBool>>,
    verify_cancel: Option<Arc<AtomicBool>>,
    renewal_cancel: Option<Arc<AtomicBool>>,
    last_grants_sig: Vec<(String, PathBuf, u64)>,
    last_query: Option<String>,
    last_locked: bool,
    last_service_gen: u64,
    folders: BTreeMap<String, FolderIndexHandle>,
    live_hits: Vec<LiveRagHit>,
    searching: bool,
    renewal_running: bool,
    freshness_error: Option<String>,
    verified_excerpt: Option<VerifiedExcerpt>,
}

impl Default for LibraryRagState {
    fn default() -> Self {
        Self {
            bound_window_id: None,
            _window_close_sub: None,
            _session_sub: None,
            _rag_input_sub: None,
            _website_search_input_sub: None,
            scan_gen: 1,
            search_gen: 1,
            verify_gen: 1,
            renewal_gen: 1,
            search_cancel: None,
            verify_cancel: None,
            renewal_cancel: None,
            last_grants_sig: Vec::new(),
            last_query: None,
            last_locked: false,
            last_service_gen: 0,
            folders: BTreeMap::new(),
            live_hits: Vec::new(),
            searching: false,
            renewal_running: false,
            freshness_error: None,
            verified_excerpt: None,
        }
    }
}

impl Drop for LibraryRagState {
    fn drop(&mut self) {
        cancel_flag(&mut self.search_cancel);
        cancel_flag(&mut self.verify_cancel);
        cancel_flag(&mut self.renewal_cancel);
    }
}

fn cancel_flag(slot: &mut Option<Arc<AtomicBool>>) {
    if let Some(flag) = slot.take() {
        flag.store(false, Ordering::Release);
    }
}

impl LibraryRagState {
    fn cancel_all(&mut self, clear_cached: bool) {
        cancel_flag(&mut self.search_cancel);
        cancel_flag(&mut self.verify_cancel);
        cancel_flag(&mut self.renewal_cancel);
        self.scan_gen = self.scan_gen.saturating_add(1);
        self.search_gen = self.search_gen.saturating_add(1);
        self.verify_gen = self.verify_gen.saturating_add(1);
        self.renewal_gen = self.renewal_gen.saturating_add(1);
        self.folders.clear();
        self.searching = false;
        self.renewal_running = false;
        if clear_cached {
            self.last_grants_sig.clear();
            self.last_query = None;
            self.live_hits.clear();
            self.freshness_error = None;
            self.verified_excerpt = None;
        }
    }

    fn scanning_count(&self) -> usize {
        self.folders
            .values()
            .filter(|h| matches!(h, FolderIndexHandle::Scanning { .. }))
            .count()
    }

    fn failed_summaries(&self) -> Vec<(String, String)> {
        self.folders
            .values()
            .filter_map(|h| match h {
                FolderIndexHandle::Failed { grant_name, reason } => {
                    Some((grant_name.clone(), reason.clone()))
                }
                _ => None,
            })
            .collect()
    }

    fn ready_totals(&self) -> (usize, usize, usize) {
        let mut folders = 0usize;
        let mut files = 0usize;
        let mut chunks = 0usize;
        for h in self.folders.values() {
            if let FolderIndexHandle::Ready { summary, .. } = h {
                folders += 1;
                files += summary.file_count;
                chunks += summary.chunk_count;
            }
        }
        (folders, files, chunks)
    }

    fn ready_query_handles(&self) -> Vec<ReadyQueryHandle> {
        self.folders
            .iter()
            .filter_map(|(gid, handle)| match handle {
                FolderIndexHandle::Ready {
                    grant_name,
                    folder_root,
                    summary,
                    index,
                    ..
                } => Some(ReadyQueryHandle {
                    grant_id: gid.clone(),
                    grant_name: grant_name.clone(),
                    folder_root: folder_root.clone(),
                    rag_folder_id: summary.id.clone(),
                    index: Arc::clone(index),
                }),
                _ => None,
            })
            .collect()
    }

    fn all_media_entries(&self) -> Vec<IndexedMediaEntry> {
        let mut out = Vec::new();
        for handle in self.folders.values() {
            if let FolderIndexHandle::Ready { media, .. } = handle {
                out.extend(media.iter().cloned());
            }
        }
        out
    }
}

#[derive(Default)]
struct LibraryRagGlobal {
    windows: BTreeMap<String, Entity<LibraryRagState>>,
}

impl Global for LibraryRagGlobal {}

fn library_rag_entity(window_id: &str, cx: &mut App) -> Entity<LibraryRagState> {
    if !cx.has_global::<LibraryRagGlobal>() {
        cx.set_global(LibraryRagGlobal::default());
    }
    if let Some(existing) = cx
        .global::<LibraryRagGlobal>()
        .windows
        .get(window_id)
        .cloned()
    {
        return existing;
    }
    let created = cx.new(|_| LibraryRagState::default());
    cx.global_mut::<LibraryRagGlobal>()
        .windows
        .insert(window_id.to_owned(), created.clone());
    created
}

fn bind_library_rag_window_close(window_id: &str, window: &mut Window, cx: &mut App) {
    let live_win_id = window.window_handle().window_id();
    let ent = library_rag_entity(window_id, cx);
    let rebound = ent
        .read(cx)
        .bound_window_id
        .is_some_and(|prev| prev != live_win_id);
    if rebound {
        ent.update(cx, |st, _| st.cancel_all(true));
    }
    let needs_bind = {
        let st = ent.read(cx);
        st.bound_window_id != Some(live_win_id) || st._window_close_sub.is_none()
    };
    if !needs_bind {
        return;
    }
    let win_key = window_id.to_owned();
    let close_sub = cx.on_window_closed(move |cx, closed_id| {
        if closed_id == live_win_id
            && cx.has_global::<LibraryRagGlobal>()
            && cx
                .global::<LibraryRagGlobal>()
                .windows
                .get(&win_key)
                .is_some_and(|e| e.read(cx).bound_window_id == Some(closed_id))
            && let Some(removed) = cx.global_mut::<LibraryRagGlobal>().windows.remove(&win_key)
        {
            removed.update(cx, |st, _| st.cancel_all(true));
        }
    });
    ent.update(cx, |st, _| {
        st.bound_window_id = Some(live_win_id);
        st._window_close_sub = Some(close_sub);
    });
}

/// Validates that an approved folder exists, is a regular directory, and has no symlink/reparse components.
pub(crate) fn inspect_approved_folder_safe(root: &Path) -> Result<PathBuf, String> {
    if !root.is_absolute() {
        return Err("Approved folder path must be an absolute directory path.".into());
    }
    reject_symlink_path(root).map_err(|_| {
        "Approved folder contains a symbolic link or parent traversal and was skipped.".to_owned()
    })?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        let mut acc = PathBuf::new();
        for comp in root.components() {
            acc.push(comp.as_os_str());
            if matches!(comp, std::path::Component::Normal(_))
                && fs::symlink_metadata(&acc).is_ok_and(|m| m.file_attributes() & 0x400 != 0)
            {
                return Err(
                    "Approved folder contains a reparse point and was skipped for safety.".into(),
                );
            }
        }
    }
    let meta = fs::symlink_metadata(root)
        .map_err(|_| format!("Approved folder is unavailable ({}).", root.display()))?;
    if meta.file_type().is_symlink() {
        return Err("Approved folder is a symbolic link and was skipped for safety.".into());
    }
    if !meta.is_dir() {
        return Err("Approved path is not a regular directory.".into());
    }
    let canonical = fs::canonicalize(root)
        .map_err(|_| format!("Could not resolve approved folder ({}).", root.display()))?;
    let canon_meta = fs::symlink_metadata(&canonical)
        .map_err(|_| format!("Resolved folder is unavailable ({}).", canonical.display()))?;
    if canon_meta.file_type().is_symlink() || !canon_meta.is_dir() {
        return Err("Resolved approved folder is not a regular directory.".into());
    }
    Ok(canonical)
}

/// Verifies against live disk bytes that an indexed passage or media file has not changed or moved.
pub(crate) fn verify_citation_freshness(target: &CitationTarget) -> Result<(), String> {
    match target {
        CitationTarget::Passage {
            folder_root,
            relative_path,
            citation,
            indexed_text,
        } => {
            let canonical = inspect_approved_folder_safe(folder_root)?;
            match verify_passage(&canonical, relative_path, citation, indexed_text) {
                Ok(true) => Ok(()),
                Ok(false) => Err(format!(
                    "Source changed or moved since indexing ({relative_path} [{citation}]). \
                     Rescan approved folders and choose the passage again."
                )),
                Err(RagError::FolderChanged | RagError::InvalidFolder(_)) => Err(format!(
                    "Approved folder changed or is unavailable ({}). Reopen or rescan the folder.",
                    canonical.display()
                )),
                Err(_) => Err(format!(
                    "Source changed, moved, or became unreadable ({relative_path} [{citation}]). \
                     Rescan approved folders before using this citation."
                )),
            }
        }
        CitationTarget::Media {
            folder_root,
            relative_path,
            expected_sha256,
        } => {
            let canonical = inspect_approved_folder_safe(folder_root)?;
            let collection = MediaCollection::open(&canonical).map_err(|_| {
                format!(
                    "Approved folder changed or is unavailable ({}). Rescan folders first.",
                    canonical.display()
                )
            })?;
            let bytes = collection.source(relative_path).map_err(|_| {
                format!(
                    "Media file changed, moved, or became unreadable ({relative_path}). \
                     Rescan approved folders and select it again."
                )
            })?;
            let actual = media_sha256_digest(&bytes);
            if actual != *expected_sha256 {
                return Err(format!(
                    "Media file changed since indexing ({relative_path}). \
                     Rescan approved folders and select it again."
                ));
            }
            Ok(())
        }
    }
}

fn scan_approved_folder_off_thread(
    grant_id: String,
    grant_name: String,
    root: PathBuf,
    active: Arc<AtomicBool>,
) -> Result<Option<ScannedFolderResult>, String> {
    if !active.load(Ordering::Acquire) {
        return Ok(None);
    }
    let canonical = inspect_approved_folder_safe(&root)?;
    if !active.load(Ordering::Acquire) {
        return Ok(None);
    }
    let mut db = LocalFolderRagIndex::in_memory()
        .map_err(|e| format!("Could not initialize local index: {e}"))?;
    let summary = db
        .add_and_index_folder(&canonical)
        .map_err(|e| format!("Could not index folder '{grant_name}': {e}"))?;
    if !active.load(Ordering::Acquire) {
        return Ok(None);
    }
    let mut media = Vec::new();
    if let Ok(collection) = MediaCollection::open(&canonical)
        && let Ok((paths, _skipped)) = collection.paths()
    {
        for (ix, rel) in paths.into_iter().take(MAX_MEDIA_DIGEST_FILES).enumerate() {
            if !active.load(Ordering::Acquire) {
                return Ok(None);
            }
            let Ok(bytes) = collection.source(&rel) else {
                continue;
            };
            let kind = if rel.to_ascii_lowercase().ends_with(".wav") {
                "WAV · Audio"
            } else {
                "PNG · Image"
            };
            media.push(IndexedMediaEntry {
                id: format!("live-med-{grant_id}-{ix}"),
                grant_name: grant_name.clone(),
                folder_root: canonical.clone(),
                relative_path: rel,
                kind,
                size_bytes: bytes.len() as u64,
                sha256: media_sha256_digest(&bytes),
            });
        }
    }
    if !active.load(Ordering::Acquire) {
        return Ok(None);
    }
    Ok(Some(ScannedFolderResult {
        grant_name,
        folder_root: canonical,
        summary,
        index: Arc::new(Mutex::new(db)),
        media,
    }))
}

fn run_live_rag_query(
    handles: Vec<ReadyQueryHandle>,
    query: String,
    active: Arc<AtomicBool>,
) -> Vec<LiveRagHit> {
    let trimmed = query.trim();
    let mut scored: Vec<(f64, LiveRagHit)> = Vec::new();
    for handle in handles {
        let ReadyQueryHandle {
            grant_id,
            grant_name,
            folder_root,
            rag_folder_id,
            index,
        } = handle;
        if !active.load(Ordering::Acquire) {
            return Vec::new();
        }
        let Ok(db) = index.lock() else {
            continue;
        };
        if trimmed.is_empty() {
            let Ok(docs) = db.library_documents(&rag_folder_id) else {
                continue;
            };
            for doc in docs {
                for (p_ix, passage) in doc.passages.into_iter().enumerate() {
                    if !active.load(Ordering::Acquire) {
                        return Vec::new();
                    }
                    let id = format!(
                        "live-rag-{grant_id}-{}-{p_ix}",
                        doc.relative_path.replace('/', "-")
                    );
                    scored.push((
                        0.0,
                        LiveRagHit {
                            id,
                            grant_name: grant_name.clone(),
                            folder_root: Some(folder_root.clone()),
                            rel_path: doc.relative_path.clone(),
                            citation: passage.citation,
                            snippet: passage.text,
                            tags: String::new(),
                            is_live: true,
                        },
                    ));
                    if scored.len() >= MAX_BROWSE_PASSAGES {
                        break;
                    }
                }
                if scored.len() >= MAX_BROWSE_PASSAGES {
                    break;
                }
            }
        } else {
            let Ok(hits) = db.scoped_search(Some(&rag_folder_id), trimmed, MAX_SEARCH_HITS) else {
                continue;
            };
            for (h_ix, hit) in hits.into_iter().enumerate() {
                if !active.load(Ordering::Acquire) {
                    return Vec::new();
                }
                let tags = hit
                    .tags
                    .iter()
                    .map(|t| format!("#{t}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                scored.push((
                    hit.score,
                    LiveRagHit {
                        id: format!("live-hit-{grant_id}-{h_ix}"),
                        grant_name: grant_name.clone(),
                        folder_root: Some(folder_root.clone()),
                        rel_path: hit.relative_path,
                        citation: hit.citation,
                        snippet: hit.snippet,
                        tags,
                        is_live: true,
                    },
                ));
            }
        }
    }
    if !trimmed.is_empty() {
        scored.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| a.1.rel_path.cmp(&b.1.rel_path))
                .then_with(|| a.1.citation.cmp(&b.1.citation))
        });
        scored.truncate(MAX_SEARCH_HITS);
    }
    scored.into_iter().map(|(_, hit)| hit).collect()
}

fn run_renewal_audit_off_thread(
    grants: Vec<(String, PathBuf)>,
    active: Arc<AtomicBool>,
) -> Option<String> {
    if !active.load(Ordering::Acquire) {
        return None;
    }
    if grants.is_empty() {
        return Some(
            "Renewal report: 0 approved folders granted. Grant a folder in Memory & Projects to index locally."
                .into(),
        );
    }
    let mut readable = 0usize;
    let mut flagged = 0usize;
    let mut total_files = 0usize;
    let mut total_chunks = 0usize;
    for (name, path) in grants {
        if !active.load(Ordering::Acquire) {
            return None;
        }
        let Ok(canonical) = inspect_approved_folder_safe(&path) else {
            flagged += 1;
            continue;
        };
        let Ok(mut idx) = LocalFolderRagIndex::in_memory() else {
            flagged += 1;
            continue;
        };
        match idx.add_and_index_folder(&canonical) {
            Ok(summary) => {
                readable += 1;
                total_files += summary.file_count;
                total_chunks += summary.chunk_count;
            }
            Err(_) => {
                let _ = name;
                flagged += 1;
            }
        }
    }
    if !active.load(Ordering::Acquire) {
        return None;
    }
    Some(format!(
        "Renewal audit complete: {} readable, {} flagged/symlinked, {} indexed ({}), \
         .env & key files excluded.",
        human_plural(readable, "folder", "folders"),
        flagged,
        human_plural(total_files, "file", "files"),
        human_plural(total_chunks, "passage", "passages"),
    ))
}

fn render_verified_excerpt_card(
    excerpt: VerifiedExcerpt,
    on_dismiss: ClickCallback,
) -> ClampedPreviewCard {
    let heading = if excerpt.is_media {
        format!("Verified Media Digest · {}", excerpt.title)
    } else {
        format!("Verified Passage · {}", excerpt.title)
    };
    ClampedPreviewCard {
        card_id: "rag-verified-excerpt-card",
        sheet_id: "rag-verified-excerpt-sheet",
        mono_id: "rag-verified-citation-mono",
        body_id: "rag-verified-excerpt-body",
        heading,
        subtitle: format!("Verified fresh on disk · Folder: {}", excerpt.folder_label),
        mono_line: excerpt.citation_or_digest,
        body: excerpt.body,
        mono_body: false,
        primary_btn: None,
        secondary_btn: None,
        dismiss_btn: (
            "rag-excerpt-dismiss-btn",
            "Close Preview",
            "Close",
            on_dismiss,
        ),
    }
}

#[derive(IntoElement)]
struct ResponsiveRescanButton {
    id: &'static str,
    disabled: bool,
    on_click: ClickCallback,
}

impl RenderOnce for ResponsiveRescanButton {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        btn(
            self.id,
            compact_label(window, "Rescan Folders", "Rescan"),
            Btn::Ghost,
            self.disabled,
            self.on_click,
        )
    }
}

impl WorkspaceWindow {
    fn ensure_content_tools_observers(&self, cx: &mut Context<Self>) {
        self.ensure_local_session_policy_observer(cx);
        let rag_ent = library_rag_entity(&self.window_id, cx);
        let need_session_sub = rag_ent.read(cx)._session_sub.is_none();
        if need_session_sub {
            let sub = cx.observe(&self.session, |this, session, cx| {
                let live = session.read(cx).clone();
                let rag = library_rag_entity(&this.window_id, cx);
                let svc_changed = rag.read(cx).last_service_gen != 0
                    && rag.read(cx).last_service_gen != live.service_generation;
                if live.locked || svc_changed {
                    rag.update(cx, |st, _| {
                        st.cancel_all(true);
                        st.last_locked = live.locked;
                        st.last_service_gen = live.service_generation;
                    });
                }
                if live.locked {
                    local_ui_entity(&this.window_id, cx).update(cx, |s, cx| {
                        s.on_session_locked();
                        cx.notify();
                    });
                }
                cx.notify();
            });
            rag_ent.update(cx, |st, _| {
                if st._session_sub.is_none() {
                    st._session_sub = Some(sub);
                }
            });
        }
        let (need_rag_inp, need_web_inp) = {
            let st = rag_ent.read(cx);
            (
                st._rag_input_sub.is_none(),
                st._website_search_input_sub.is_none(),
            )
        };
        if need_rag_inp || need_web_inp {
            let ui_ent = local_ui_entity(&self.window_id, cx);
            let (rag_inp, web_inp) = {
                let ui = ui_ent.read(cx);
                (ui.rag_filter_input.clone(), ui.website_search_input.clone())
            };
            if need_rag_inp && let Some(inp) = rag_inp {
                let sub = cx.subscribe(&inp, |_, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        cx.notify();
                    }
                });
                rag_ent.update(cx, |st, _| st._rag_input_sub = Some(sub));
            }
            if need_web_inp && let Some(inp) = web_inp {
                let sub = cx.subscribe(&inp, |_, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        cx.notify();
                    }
                });
                rag_ent.update(cx, |st, _| st._website_search_input_sub = Some(sub));
            }
        }
    }

    fn active_project_grants(&self) -> Vec<ProjectGrant> {
        self.service
            .workspace_agent_snapshot()
            .grants
            .into_iter()
            .filter(|g| !g.revoked)
            .collect()
    }

    fn sync_live_rag_state(
        &self,
        active_grants: &[ProjectGrant],
        query: Option<&str>,
        locked: bool,
        service_gen: u64,
        cx: &mut Context<Self>,
    ) {
        let rag_ent = library_rag_entity(&self.window_id, cx);
        let grants_sig: Vec<(String, PathBuf, u64)> = active_grants
            .iter()
            .map(|g| (g.id.clone(), g.root_path.clone(), g.generation))
            .collect();

        if locked {
            let needs_clear = {
                let st = rag_ent.read(cx);
                !st.last_locked
                    || !st.folders.is_empty()
                    || !st.live_hits.is_empty()
                    || st.verified_excerpt.is_some()
                    || st.searching
            };
            if needs_clear {
                rag_ent.update(cx, |st, _| {
                    st.cancel_all(true);
                    st.last_locked = true;
                    st.last_service_gen = service_gen;
                });
            }
            return;
        }

        let (need_rescan, next_query) = rag_ent.update(cx, |st, _| {
            let svc_reset = st.last_service_gen != service_gen || st.last_locked;
            st.last_locked = false;
            st.last_service_gen = service_gen;
            let grants_changed = svc_reset || st.last_grants_sig != grants_sig;
            if grants_changed {
                st.last_grants_sig = grants_sig.clone();
                if let Some(q) = query {
                    st.last_query = Some(q.to_owned());
                }
                st.freshness_error = None;
                st.verified_excerpt = None;
                cancel_flag(&mut st.search_cancel);
                cancel_flag(&mut st.verify_cancel);
                st.scan_gen = st.scan_gen.saturating_add(1);
                st.search_gen = st.search_gen.saturating_add(1);
                st.verify_gen = st.verify_gen.saturating_add(1);
                st.folders.clear();
                st.live_hits.clear();
                st.searching = false;
                (true, None)
            } else if let Some(q) = query
                && st.last_query.as_deref() != Some(q)
            {
                st.last_query = Some(q.to_owned());
                (false, Some(q.to_owned()))
            } else {
                (false, None)
            }
        });

        if need_rescan {
            self.launch_folder_scans(active_grants.to_vec(), cx);
        } else if let Some(q) = next_query {
            self.launch_rag_query(q, cx);
        }
    }

    fn trigger_manual_rag_rescan(&self, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let active_grants = self.active_project_grants();
        let rag_ent = library_rag_entity(&self.window_id, cx);
        let grants_sig: Vec<(String, PathBuf, u64)> = active_grants
            .iter()
            .map(|g| (g.id.clone(), g.root_path.clone(), g.generation))
            .collect();
        rag_ent.update(cx, |st, _| {
            st.cancel_all(false);
            st.last_grants_sig = grants_sig;
            st.live_hits.clear();
            st.freshness_error = None;
            st.verified_excerpt = None;
        });
        self.launch_folder_scans(active_grants, cx);
        cx.notify();
    }

    fn launch_folder_scans(&self, grants: Vec<ProjectGrant>, cx: &mut Context<Self>) {
        if grants.is_empty() {
            return;
        }
        let rag_ent = library_rag_entity(&self.window_id, cx);
        let expected_gen = rag_ent.read(cx).scan_gen;
        let expected_svc_gen = self.session.read(cx).service_generation;
        for grant in grants {
            let active = Arc::new(AtomicBool::new(true));
            let active_worker = Arc::clone(&active);
            let gid = grant.id.clone();
            let gname = grant.name.clone();
            let groot = grant.root_path.clone();
            rag_ent.update(cx, |st, _| {
                st.folders.insert(
                    gid.clone(),
                    FolderIndexHandle::Scanning {
                        active: Arc::clone(&active),
                    },
                );
            });
            let rag_ent_done = rag_ent.clone();
            let gid_done = gid.clone();
            let gname_done = gname.clone();
            cx.spawn(async move |weak, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        scan_approved_folder_off_thread(gid, gname, groot, active_worker)
                    })
                    .await;
                let _ = weak.update(cx, |this, cx| {
                    let sess = this.session.read(cx);
                    if sess.locked || sess.service_generation != expected_svc_gen {
                        return;
                    }
                    if !active.load(Ordering::Acquire) {
                        return;
                    }
                    let should_requery = rag_ent_done.update(cx, |st, _| {
                        if st.scan_gen != expected_gen {
                            return false;
                        }
                        match res {
                            Ok(Some(scanned)) => {
                                st.folders.insert(
                                    gid_done,
                                    FolderIndexHandle::Ready {
                                        grant_name: scanned.grant_name,
                                        folder_root: scanned.folder_root,
                                        summary: scanned.summary,
                                        index: scanned.index,
                                        media: scanned.media,
                                    },
                                );
                                true
                            }
                            Ok(None) => false,
                            Err(reason) => {
                                st.folders.insert(
                                    gid_done,
                                    FolderIndexHandle::Failed {
                                        grant_name: gname_done,
                                        reason,
                                    },
                                );
                                false
                            }
                        }
                    });
                    if should_requery {
                        let query = rag_ent_done.read(cx).last_query.clone().unwrap_or_default();
                        this.launch_rag_query(query, cx);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn launch_rag_query(&self, query: String, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let rag_ent = library_rag_entity(&self.window_id, cx);
        let expected_svc_gen = self.session.read(cx).service_generation;
        let (expected_gen, active, handles) = rag_ent.update(cx, |st, _| {
            cancel_flag(&mut st.search_cancel);
            st.search_gen = st.search_gen.saturating_add(1);
            let handles = st.ready_query_handles();
            if handles.is_empty() {
                st.live_hits.clear();
                st.searching = false;
                return (st.search_gen, None, Vec::new());
            }
            let flag = Arc::new(AtomicBool::new(true));
            st.search_cancel = Some(Arc::clone(&flag));
            st.searching = true;
            (st.search_gen, Some(flag), handles)
        });
        let Some(active) = active else {
            return;
        };
        let active_worker = Arc::clone(&active);
        let rag_ent_done = rag_ent.clone();
        cx.spawn(async move |weak, cx| {
            let hits = cx
                .background_executor()
                .spawn(async move { run_live_rag_query(handles, query, active_worker) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let sess = this.session.read(cx);
                if sess.locked || sess.service_generation != expected_svc_gen {
                    return;
                }
                if !active.load(Ordering::Acquire) {
                    return;
                }
                rag_ent_done.update(cx, |st, _| {
                    if st.search_gen == expected_gen {
                        st.live_hits = hits;
                        st.searching = false;
                    }
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn trigger_renewal_audit(&self, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let grants: Vec<(String, PathBuf)> = self
            .active_project_grants()
            .into_iter()
            .map(|g| (g.name, g.root_path))
            .collect();
        let rag_ent = library_rag_entity(&self.window_id, cx);
        let expected_svc_gen = self.session.read(cx).service_generation;
        let (expected_gen, active) = rag_ent.update(cx, |st, _| {
            cancel_flag(&mut st.renewal_cancel);
            st.renewal_gen = st.renewal_gen.saturating_add(1);
            let flag = Arc::new(AtomicBool::new(true));
            st.renewal_cancel = Some(Arc::clone(&flag));
            st.renewal_running = true;
            (st.renewal_gen, flag)
        });
        let active_worker = Arc::clone(&active);
        let rag_ent_done = rag_ent.clone();
        cx.spawn(async move |weak, cx| {
            let report = cx
                .background_executor()
                .spawn(async move { run_renewal_audit_off_thread(grants, active_worker) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let sess = this.session.read(cx);
                if sess.locked || sess.service_generation != expected_svc_gen {
                    return;
                }
                if !active.load(Ordering::Acquire) {
                    return;
                }
                let commit = rag_ent_done.update(cx, |st, _| {
                    if st.renewal_gen == expected_gen {
                        st.renewal_running = false;
                        true
                    } else {
                        false
                    }
                });
                if commit && let Some(msg) = report {
                    this.update_local_ui(cx, |s| s.rag_renewal_notice = Some(msg));
                }
            });
        })
        .detach();
    }

    fn grant_still_active_for_root(&self, folder_root: &Path) -> bool {
        let Ok(target_canon) = fs::canonicalize(folder_root) else {
            return false;
        };
        self.active_project_grants().into_iter().any(|g| {
            fs::canonicalize(&g.root_path).is_ok_and(|grant_canon| grant_canon == target_canon)
        })
    }

    fn verify_and_use_citation(
        &self,
        target: CitationTarget,
        excerpt: VerifiedExcerpt,
        action: CitationAction,
        attach_bytes: u64,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked {
            return;
        }
        let target_root = match &target {
            CitationTarget::Passage { folder_root, .. }
            | CitationTarget::Media { folder_root, .. } => folder_root.clone(),
        };
        let rag_ent = library_rag_entity(&self.window_id, cx);
        if !self.grant_still_active_for_root(&target_root) {
            let msg = "Approved folder access was revoked. Re-grant the folder and rescan before using this citation.".to_owned();
            rag_ent.update(cx, |st, _| {
                st.verified_excerpt = None;
                st.freshness_error = Some(msg.clone());
            });
            local_ui_entity(&self.window_id, cx).update(cx, |s, cx| {
                s.status_notice = Some(msg);
                cx.notify();
            });
            cx.notify();
            return;
        }
        let expected_svc_gen = self.session.read(cx).service_generation;
        let (expected_gen, active) = rag_ent.update(cx, |st, _| {
            cancel_flag(&mut st.verify_cancel);
            st.verify_gen = st.verify_gen.saturating_add(1);
            let flag = Arc::new(AtomicBool::new(true));
            st.verify_cancel = Some(Arc::clone(&flag));
            (st.verify_gen, flag)
        });
        let active_worker = Arc::clone(&active);
        let rag_ent_done = rag_ent.clone();
        cx.spawn(async move |weak, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    if !active_worker.load(Ordering::Acquire) {
                        return None;
                    }
                    Some(verify_citation_freshness(&target))
                })
                .await;
            let Some(res) = outcome else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                let sess = this.session.read(cx);
                if sess.locked || sess.service_generation != expected_svc_gen {
                    return;
                }
                if !active.load(Ordering::Acquire) {
                    return;
                }
                let current_gen = rag_ent_done.read(cx).verify_gen == expected_gen;
                if !current_gen {
                    return;
                }
                if !this.grant_still_active_for_root(&target_root) {
                    let msg = "Approved folder access was revoked while verifying. Re-grant and rescan first.".to_owned();
                    rag_ent_done.update(cx, |st, _| {
                        st.verified_excerpt = None;
                        st.freshness_error = Some(msg.clone());
                    });
                    this.set_local_status_notice(msg, cx);
                    cx.notify();
                    return;
                }
                match res {
                    Ok(()) => {
                        rag_ent_done.update(cx, |st, _| {
                            st.freshness_error = None;
                            st.verified_excerpt = Some(excerpt.clone());
                        });
                        match action {
                            CitationAction::Inspect => {
                                this.set_local_status_notice(
                                    format!("Verified fresh on disk: {}.", excerpt.title),
                                    cx,
                                );
                            }
                            CitationAction::Copy => {
                                let clip = if excerpt.body.is_empty() {
                                    format!("{}\n{}", excerpt.title, excerpt.citation_or_digest)
                                } else {
                                    format!(
                                        "{} [{}]\n\n{}",
                                        excerpt.title, excerpt.citation_or_digest, excerpt.body
                                    )
                                };
                                cx.write_to_clipboard(ClipboardItem::new_string(clip));
                                this.set_local_status_notice(
                                    format!(
                                        "Verified fresh and copied {} to clipboard.",
                                        excerpt.citation_or_digest
                                    ),
                                    cx,
                                );
                            }
                            CitationAction::Attach => {
                                let label = if excerpt.is_media {
                                    excerpt.title.clone()
                                } else {
                                    format!("{} ({})", excerpt.title, excerpt.citation_or_digest)
                                };
                                let snap = this.service.workspace_attach_file(&label, attach_bytes);
                                let attached = snap.active_thread.as_deref().is_some_and(|t| {
                                    t.attachments.iter().any(|a| a.filename == label)
                                });
                                let notice = if attached {
                                    format!("Verified fresh and attached {label} to active Chat.")
                                } else {
                                    format!(
                                        "Verified fresh on disk, but could not attach {label} to Chat \
                                         (open or create an active thread first)."
                                    )
                                };
                                this.set_local_status_notice(notice, cx);
                            }
                        }
                    }
                    Err(err_msg) => {
                        rag_ent_done.update(cx, |st, _| {
                            st.verified_excerpt = None;
                            st.freshness_error = Some(err_msg.clone());
                        });
                        this.set_local_status_notice(err_msg, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn render_local_library_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_content_tools_observers(cx);
        let sess = self.session.read(cx).clone();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let (break_mode, narrow_320, rag_scroll, renewal_notice, filter_input) = (
            ui.break_ui_mode,
            ui.narrow_320_preview,
            ui.rag_scroll.clone(),
            ui.rag_renewal_notice.clone(),
            ui.rag_filter_input.clone(),
        );
        let raw_query = filter_input
            .as_ref()
            .map(|inp| inp.read(cx).value().to_string())
            .unwrap_or_default();
        let query_lower = raw_query.to_ascii_lowercase();
        let active_grants = self.active_project_grants();
        let active_grant_count = active_grants.len();

        if break_mode == BreakUiMode::Normal {
            self.sync_live_rag_state(
                &active_grants,
                Some(&raw_query),
                sess.locked,
                sess.service_generation,
                cx,
            );
        }

        let rag_ent = library_rag_entity(&self.window_id, cx);
        let (
            scanning_n,
            searching,
            renewal_running,
            failed_folders,
            (ready_folders, ready_files, ready_chunks),
            freshness_error,
            verified_excerpt,
            live_hits,
        ) = {
            let st = rag_ent.read(cx);
            (
                st.scanning_count(),
                st.searching,
                st.renewal_running,
                st.failed_summaries(),
                st.ready_totals(),
                st.freshness_error.clone(),
                st.verified_excerpt.clone(),
                st.live_hits.clone(),
            )
        };

        let hits: Vec<LiveRagHit> = if break_mode == BreakUiMode::Normal {
            live_hits
        } else {
            rag_hits_for_mode(break_mode)
                .into_iter()
                .filter(|h| {
                    query_lower.is_empty()
                        || h.rel_path.to_ascii_lowercase().contains(&query_lower)
                        || h.snippet.to_ascii_lowercase().contains(&query_lower)
                        || h.tags.to_ascii_lowercase().contains(&query_lower)
                })
                .map(|h| LiveRagHit {
                    id: h.id,
                    grant_name: "BreakUI Preview".into(),
                    folder_root: None,
                    rel_path: h.rel_path,
                    citation: h.citation,
                    snippet: h.snippet,
                    tags: h.tags,
                    is_live: false,
                })
                .collect()
        };

        let index_metric_val = if break_mode == BreakUiMode::Normal {
            if scanning_n > 0 {
                format!("Scanning ({scanning_n})…")
            } else {
                ready_chunks.to_string()
            }
        } else {
            hits.len().to_string()
        };
        let index_metric_sub = if break_mode == BreakUiMode::Normal {
            if ready_folders > 0 {
                format!(
                    "{} across {} · FTS5 verified",
                    human_plural(ready_files, "file", "files"),
                    human_plural(ready_folders, "folder", "folders")
                )
            } else {
                "SQLite FTS5 · zero fake entries".into()
            }
        } else {
            "BreakUI preview dataset".into()
        };

        let win_id_mount = self.window_id.clone();
        let actions = row_wrap()
            .child(ResponsiveRescanButton {
                id: "library-rescan-folders-btn",
                disabled: sess.locked || active_grant_count == 0,
                on_click: Box::new(cx.listener(|this, _, _, cx| {
                    this.trigger_manual_rag_rescan(cx);
                })),
            })
            .child(btn(
                "library-renewal-report-btn",
                pick(renewal_running, "Auditing…", "Renewal Report"),
                Btn::Ghost,
                sess.locked || renewal_running,
                cx.listener(|this, _, _, cx| this.trigger_renewal_audit(cx)),
            ))
            .child(act_btn(
                "library-open-archive-btn",
                "Export .cloaklibrary",
                Btn::Primary,
                cx.listener(|this, _, _, cx| this.navigate_local_page(LocalPage::Archive, cx)),
            ))
            .into_any_element();

        local_page_shell("local-library-page")
            .child(window_mount_hook(move |window, cx| {
                bind_library_rag_window_close(&win_id_mount, window, cx);
            }))
            .child(page_header(
                "Files & Search",
                Some(
                    "Local SQLite FTS5 RAG across approved folders with exact line citations, \
                     pre-send freshness verification, and automatic secret-file exclusion."
                        .into(),
                ),
                Some(actions),
                cx,
            ))
            .child(metrics_rows(
                [
                    (
                        "Approved Folders".to_owned(),
                        active_grant_count.to_string(),
                        "Symlink-safe owner-scoped read".to_owned(),
                    ),
                    (
                        "Indexed Passages".to_owned(),
                        index_metric_val,
                        index_metric_sub,
                    ),
                    (
                        "Secret Guard".to_owned(),
                        "Active".to_owned(),
                        ".env, .pem, .key excluded".to_owned(),
                    ),
                ],
                cx,
            ))
            .when_some(freshness_error, |el, err_msg| {
                el.child(self.render_freshness_error_card(
                    "library-freshness-rescan-btn",
                    "library-freshness-error-text",
                    "Citation Out of Date — Rescan Required",
                    err_msg,
                    cx,
                ))
            })
            .when(
                !failed_folders.is_empty() && break_mode == BreakUiMode::Normal,
                |el| {
                    let summary = failed_folders
                        .iter()
                        .map(|(n, r)| format!("{n}: {r}"))
                        .collect::<Vec<_>>()
                        .join(" · ");
                    el.child(banner(
                        NoticeTone::SecurityOrange,
                        "Some Approved Folders Could Not Be Indexed",
                        summary,
                        cx,
                    ))
                },
            )
            .when_some(renewal_notice, |el, msg| {
                el.child(banner(
                    NoticeTone::LiveGreen,
                    "Library Renewal Report",
                    msg,
                    cx,
                ))
            })
            .when_some(verified_excerpt, |el, excerpt| {
                let rag_dismiss = rag_ent.clone();
                el.child(render_verified_excerpt_card(
                    excerpt,
                    Box::new(cx.listener(move |_, _, _, cx| {
                        rag_dismiss.update(cx, |st, _| st.verified_excerpt = None);
                        cx.notify();
                    })),
                ))
            })
            .when_some(filter_input, |el, inp| {
                el.child(Input::new(&inp).id("library-rag-search-input").w_full())
            })
            .when(searching && break_mode == BreakUiMode::Normal, |el| {
                el.child(quiet_value("Searching approved local folders…", cx))
            })
            .child(render_virtual_or_empty(
                hits,
                (
                    "library-rag-empty",
                    pick(
                        scanning_n > 0 && break_mode == BreakUiMode::Normal,
                        "Indexing approved local folders…",
                        pick(
                            raw_query.trim().is_empty(),
                            "No indexed local citations yet",
                            "No matching citations in approved local folders",
                        ),
                    ),
                    "Grant a project folder in Memory & Projects or clear your search filter.",
                    Some(
                        act_btn(
                            "library-empty-open-projects",
                            "Manage Approved Folders",
                            Btn::Primary,
                            cx.listener(|this, _, _, cx| {
                                this.navigate_local_page(LocalPage::MemoryProjects, cx)
                            }),
                        )
                        .into_any_element(),
                    ),
                ),
                "library-rag-virtual",
                (if narrow_320 { 150.0 } else { 118.0 }, 380.0),
                &rag_scroll,
                cx,
                move |_this, hit, _ix, _win, cx| {
                    let row_h = if narrow_320 { 150.0 } else { 118.0 };
                    let hit_view = hit.clone();
                    let hit_copy = hit.clone();
                    let hit_attach = hit.clone();
                    let tag_sfx = if hit.tags.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", end_truncate(&hit.tags, 36))
                    };
                    let snippet_preview = end_truncate(&hit.snippet.replace('\n', " "), 120);
                    let controls = row_wrap()
                        .child(act_btn(
                            format!("rag-verify-open-{}", hit.id),
                            "Verify",
                            Btn::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                this.handle_rag_hit_action(&hit_view, CitationAction::Inspect, cx);
                            }),
                        ))
                        .child(act_btn(
                            format!("rag-copy-cite-{}", hit.id),
                            "Copy Citation",
                            Btn::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                this.handle_rag_hit_action(&hit_copy, CitationAction::Copy, cx);
                            }),
                        ))
                        .child(act_btn(
                            format!("rag-attach-cite-{}", hit.id),
                            "Attach",
                            Btn::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                this.handle_rag_hit_action(&hit_attach, CitationAction::Attach, cx);
                            }),
                        ));
                    v_flex()
                        .id(format!("rag-row-{}", hit.id))
                        .w_full()
                        .h(px(row_h))
                        .min_w_0()
                        .overflow_hidden()
                        .px_3()
                        .py_2()
                        .gap_1()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .items_start()
                                .justify_between()
                                .flex_wrap()
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(140.))
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_medium()
                                                .child(middle_truncate(&hit.rel_path, 62)),
                                        )
                                        .child(selectable_mono(
                                            format!("rag-cite-mono-{}", hit.id),
                                            format!("[{}]{tag_sfx}", hit.citation),
                                            cx,
                                        )),
                                )
                                .child(controls),
                        )
                        .child(selectable_text(
                            format!("rag-snippet-{}", hit.id),
                            snippet_preview,
                            cx,
                        ))
                },
            ))
    }

    fn handle_rag_hit_action(
        &mut self,
        hit: &LiveRagHit,
        action: CitationAction,
        cx: &mut Context<Self>,
    ) {
        let excerpt = VerifiedExcerpt {
            title: hit.rel_path.clone(),
            citation_or_digest: hit.citation.clone(),
            body: hit.snippet.clone(),
            folder_label: hit.grant_name.clone(),
            is_media: false,
        };
        if let Some(root) = hit.folder_root.clone().filter(|_| hit.is_live) {
            let target = CitationTarget::Passage {
                folder_root: root,
                relative_path: hit.rel_path.clone(),
                citation: hit.citation.clone(),
                indexed_text: hit.snippet.clone(),
            };
            self.verify_and_use_citation(target, excerpt, action, hit.snippet.len() as u64, cx);
            return;
        }
        // Synthetic BreakUI preview rows have no backing disk folder.
        let rag_ent = library_rag_entity(&self.window_id, cx);
        rag_ent.update(cx, |st, _| {
            st.freshness_error = None;
            st.verified_excerpt = Some(excerpt.clone());
        });
        match action {
            CitationAction::Inspect => {}
            CitationAction::Copy => {
                cx.write_to_clipboard(ClipboardItem::new_string(hit.citation.clone()));
                self.set_local_status_notice(
                    format!("Copied preview citation {} to clipboard.", hit.citation),
                    cx,
                );
            }
            CitationAction::Attach => {
                self.set_local_status_notice(
                    "Preview citations are synthetic BreakUI data and are not attached to Chat."
                        .into(),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn sync_websites_readonly(&self, force: bool, cx: &mut Context<Self>) {
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let should_run = {
            let st = ui_ent.read(cx);
            force || (!st.website_library_loaded && !st.website_library_loading)
        };
        if !should_run {
            return;
        }
        let data_dir = self.service.data_dir();
        let expected_gen = ui_ent.update(cx, |s, _| {
            s.website_library_loading = true;
            s.website_load_gen = s.website_load_gen.saturating_add(1);
            s.website_load_gen
        });
        let expected_svc_gen = self.session.read(cx).service_generation;
        let ui_done = ui_ent.clone();
        cx.spawn(async move |weak, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { load_saved_websites_readonly(&data_dir) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.session.read(cx).service_generation != expected_svc_gen {
                    return;
                }
                ui_done.update(cx, |s, _| {
                    if s.website_load_gen != expected_gen {
                        return;
                    }
                    s.website_library_loading = false;
                    s.website_library_loaded = true;
                    s.website_records = loaded.0;
                    s.website_store_notice = loaded.1;
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn start_website_import(
        &mut self,
        raw_url: String,
        scope: WebsiteImportScope,
        cx: &mut Context<Self>,
    ) {
        self.ensure_content_tools_observers(cx);
        if !self.require_local_downloads_allowed(cx) {
            return;
        }
        let trimmed = raw_url.trim().to_owned();
        if let Err(msg) = parse_website_import_url(&trimmed) {
            self.update_local_ui(cx, |s| {
                s.website_import_phase = WebsiteImportPhase::Failed {
                    url: trimmed.clone(),
                    scope,
                    message: msg.clone(),
                };
                s.status_notice = Some(msg);
            });
            return;
        }
        let data_dir = self.service.data_dir();
        let expected_svc_gen = self.session.read(cx).service_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let expected_gen = ui_ent.update(cx, |s, _| {
            s.website_import_gen = s.website_import_gen.saturating_add(1);
            s.website_import_phase = WebsiteImportPhase::InProgress {
                handle: ActiveWebsiteImportHandle {
                    url: trimmed.clone(),
                    scope,
                    cancel: Arc::clone(&cancel),
                },
            };
            s.status_notice = Some(format!(
                "Capturing {} preview via cloak-web…",
                middle_truncate(&trimmed, 52)
            ));
            s.website_import_gen
        });
        cx.notify();
        let url_bg = trimmed.clone();
        let cancel_bg = Arc::clone(&cancel);
        let ui_done = ui_ent.clone();
        cx.spawn(async move |weak, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move { run_cloak_web_import(&data_dir, &url_bg, scope, cancel_bg) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let sess = this.session.read(cx);
                if sess.locked
                    || sess.service_generation != expected_svc_gen
                    || !direct_downloads_allowed(
                        sess.security_profile,
                        sess.offline_session_enforced,
                    )
                    || cancel.load(Ordering::Acquire)
                {
                    return;
                }
                ui_done.update(cx, |s, _| {
                    if s.website_import_gen != expected_gen {
                        return;
                    }
                    match outcome {
                        Ok(Some(preview)) => {
                            let n = preview.pages.len();
                            s.website_import_phase = WebsiteImportPhase::Preview {
                                url: trimmed.clone(),
                                scope,
                                preview,
                                saving: false,
                            };
                            s.status_notice = Some(format!(
                                "Preview ready ({}). Review and click Save Snapshot to store on disk.",
                                human_plural(n, "page", "pages")
                            ));
                        }
                        Ok(None) => {
                            s.website_import_phase = WebsiteImportPhase::Idle;
                        }
                        Err(msg) => {
                            s.website_import_phase = WebsiteImportPhase::Failed {
                                url: trimmed.clone(),
                                scope,
                                message: msg.clone(),
                            };
                            s.status_notice = Some(msg);
                        }
                    }
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel_website_import(&self, cx: &mut Context<Self>) {
        self.update_local_ui(cx, |s| {
            s.website_import_gen = s.website_import_gen.saturating_add(1);
            s.website_import_phase = WebsiteImportPhase::Idle;
            s.status_notice = Some("Cancelled website capture.".into());
        });
    }

    fn commit_website_preview(&self, cx: &mut Context<Self>) {
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let (url, preview, expected_gen) = {
            let mut extracted = None;
            let next_gen = ui_ent.update(cx, |s, _| {
                if let WebsiteImportPhase::Preview {
                    url,
                    preview,
                    saving,
                    ..
                } = &mut s.website_import_phase
                    && !*saving
                {
                    *saving = true;
                    s.website_save_gen = s.website_save_gen.saturating_add(1);
                    extracted = Some((url.clone(), preview.clone()));
                }
                s.website_save_gen
            });
            let Some((url, preview)) = extracted else {
                return;
            };
            (url, preview, next_gen)
        };
        let data_dir = self.service.data_dir();
        let expected_svc_gen = self.session.read(cx).service_generation;
        let ui_done = ui_ent.clone();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let saved = cx
                .background_executor()
                .spawn(async move { save_website_snapshot(&data_dir, &url, &preview) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.session.read(cx).service_generation != expected_svc_gen {
                    return;
                }
                let requery = ui_done.update(cx, |s, _| {
                    if s.website_save_gen != expected_gen {
                        return None;
                    }
                    match saved {
                        Ok((rec, all)) => {
                            let idx_label = if rec.indexed {
                                "indexed and searchable offline"
                            } else {
                                "stored offline (search indexing failed)"
                            };
                            s.website_records = all;
                            s.website_library_loaded = true;
                            s.website_import_phase = WebsiteImportPhase::Idle;
                            s.website_opened = None;
                            s.status_notice = Some(format!(
                                "Saved '{}' ({}, {idx_label}).",
                                rec.title,
                                human_plural(rec.page_count, "page", "pages")
                            ));
                            (!s.website_search_query.trim().is_empty())
                                .then(|| s.website_search_query.clone())
                        }
                        Err(err) => {
                            if let WebsiteImportPhase::Preview { saving, .. } =
                                &mut s.website_import_phase
                            {
                                *saving = false;
                            }
                            s.status_notice =
                                Some(format!("Could not save website snapshot: {err}"));
                            None
                        }
                    }
                });
                if let Some(q) = requery {
                    this.launch_website_search(q, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_saved_website(
        &self,
        rec: SavedWebsiteRecord,
        initial_page_ix: usize,
        cx: &mut Context<Self>,
    ) {
        let data_dir = self.service.data_dir();
        let expected_svc_gen = self.session.read(cx).service_generation;
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let expected_gen = ui_ent.update(cx, |s, _| {
            s.website_open_gen = s.website_open_gen.saturating_add(1);
            s.website_open_gen
        });
        let id = rec.id.clone();
        let ui_done = ui_ent.clone();
        cx.spawn(async move |weak, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { read_saved_website_pages(&data_dir, &id) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.session.read(cx).service_generation != expected_svc_gen {
                    return;
                }
                ui_done.update(cx, |s, _| {
                    if s.website_open_gen != expected_gen {
                        return;
                    }
                    match loaded {
                        Ok(pages) => {
                            let selected_page_ix =
                                initial_page_ix.min(pages.len().saturating_sub(1));
                            s.website_opened = Some(OpenedWebsiteView {
                                record: rec,
                                pages,
                                selected_page_ix,
                            });
                        }
                        Err(err) => {
                            s.status_notice =
                                Some(format!("Could not reopen saved website: {err}"));
                        }
                    }
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_saved_website(&self, id: String, cx: &mut Context<Self>) {
        let data_dir = self.service.data_dir();
        let expected_svc_gen = self.session.read(cx).service_generation;
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let expected_gen = ui_ent.update(cx, |s, _| {
            s.website_delete_gen = s.website_delete_gen.saturating_add(1);
            s.website_delete_gen
        });
        let id_bg = id.clone();
        let ui_done = ui_ent.clone();
        cx.spawn(async move |weak, cx| {
            let removed = cx
                .background_executor()
                .spawn(async move { remove_saved_website(&data_dir, &id_bg) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.session.read(cx).service_generation != expected_svc_gen {
                    return;
                }
                let requery = ui_done.update(cx, |s, _| {
                    if s.website_delete_gen != expected_gen {
                        return None;
                    }
                    match removed {
                        Ok(all) => {
                            s.website_records = all;
                            if s.website_opened.as_ref().is_some_and(|v| v.record.id == id) {
                                s.website_opened = None;
                            }
                            s.website_search_hits.retain(|h| h.record_id != id);
                            s.status_notice =
                                Some("Removed saved offline website from disk and index.".into());
                            (!s.website_search_query.trim().is_empty())
                                .then(|| s.website_search_query.clone())
                        }
                        Err(err) => {
                            s.status_notice = Some(format!(
                                "Could not fully remove saved website (kept so you can retry): {err}"
                            ));
                            None
                        }
                    }
                });
                if let Some(q) = requery {
                    this.launch_website_search(q, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn launch_website_search(&self, query: String, cx: &mut Context<Self>) {
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let trimmed = query.trim().to_owned();
        let (expected_gen, records) = ui_ent.update(cx, |s, _| {
            s.website_search_query = query;
            s.website_search_gen = s.website_search_gen.saturating_add(1);
            if trimmed.is_empty() {
                s.website_searching = false;
                s.website_search_hits.clear();
                return (s.website_search_gen, Vec::new());
            }
            s.website_searching = true;
            (s.website_search_gen, s.website_records.clone())
        });
        if trimmed.is_empty() {
            return;
        }
        let data_dir = self.service.data_dir();
        let expected_svc_gen = self.session.read(cx).service_generation;
        let ui_done = ui_ent.clone();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { search_saved_websites_offline(&data_dir, &records, &trimmed) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.session.read(cx).service_generation != expected_svc_gen {
                    return;
                }
                ui_done.update(cx, |s, _| {
                    if s.website_search_gen != expected_gen {
                        return;
                    }
                    s.website_searching = false;
                    match res {
                        Ok(hits) => s.website_search_hits = hits,
                        Err(err) => {
                            s.website_search_hits.clear();
                            s.status_notice = Some(format!("Offline website search failed: {err}"));
                        }
                    }
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_local_ai_about_website_page(
        &mut self,
        title: String,
        url: String,
        page_text: String,
        question: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let q = question.trim();
        let ask = if q.is_empty() {
            "Summarize the key points from this saved page."
        } else {
            q
        };
        let excerpt = end_truncate(page_text.trim(), 12_000);
        let prompt = format!(
            "Answer the question using this saved page as reference material.\n\n\
             Question: {ask}\n\n\
             Saved page: {title} ({url})\n{excerpt}"
        );
        self.chat_input.update(cx, |inp, cx| {
            inp.set_value(prompt, window, cx);
        });
        let attach_label = format!("saved-page: {}", end_truncate(&title, 48));
        let _ = self
            .service
            .workspace_attach_file(&attach_label, page_text.len() as u64);
        self.set_local_status_notice(
            format!("Prepared Local AI prompt from saved page '{title}' in Chat."),
            cx,
        );
        self.select_sphere(CloakSphere::Chat, window, cx);
    }

    pub(crate) fn render_local_websites_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_content_tools_observers(cx);
        let sess = self.session.read(cx).clone();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let break_mode = ui_ent.read(cx).break_ui_mode;
        if break_mode == BreakUiMode::Normal {
            self.sync_websites_readonly(false, cx);
        }
        let raw_search = ui_ent
            .read(cx)
            .website_search_input
            .as_ref()
            .map(|inp| inp.read(cx).value().to_string())
            .unwrap_or_default();
        if break_mode == BreakUiMode::Normal && ui_ent.read(cx).website_search_query != raw_search {
            self.launch_website_search(raw_search.clone(), cx);
        }
        let ui = ui_ent.read(cx);
        let (
            narrow_320,
            websites_scroll,
            url_input,
            search_input,
            question_input,
            scope,
            records,
            store_notice,
            opened,
            searching,
            search_hits,
        ) = (
            ui.narrow_320_preview,
            ui.websites_scroll.clone(),
            ui.website_url_input.clone(),
            ui.website_search_input.clone(),
            ui.website_question_input.clone(),
            ui.website_scope,
            ui.website_records.clone(),
            ui.website_store_notice.clone(),
            ui.website_opened.clone(),
            ui.website_searching,
            ui.website_search_hits.clone(),
        );
        let phase_summary = match &ui.website_import_phase {
            WebsiteImportPhase::Idle => WebsitePhaseView::Idle,
            WebsiteImportPhase::InProgress { handle } => WebsitePhaseView::InProgress {
                url: handle.url.clone(),
                scope: handle.scope,
            },
            WebsiteImportPhase::Preview {
                url,
                scope,
                preview,
                saving,
            } => WebsitePhaseView::Preview {
                url: url.clone(),
                scope: *scope,
                preview: preview.clone(),
                saving: *saving,
            },
            WebsiteImportPhase::Failed {
                url,
                scope,
                message,
            } => WebsitePhaseView::Failed {
                url: url.clone(),
                scope: *scope,
                message: message.clone(),
            },
        };
        let is_importing = matches!(phase_summary, WebsitePhaseView::InProgress { .. });
        let online_ok =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);
        let url_for_click = url_input.clone();

        let live_tuples: Vec<(String, String, String)> = records
            .iter()
            .map(|r| (r.url.clone(), r.title.clone(), website_record_meta(r)))
            .collect();
        let display_count = if break_mode == BreakUiMode::Normal {
            records.len()
        } else {
            websites_for_mode(&live_tuples, break_mode).len()
        };

        let capture_btn = if is_importing {
            act_btn(
                "website-cancel-btn",
                "Cancel Capture",
                Btn::Ghost,
                cx.listener(|this, _, _, cx| this.cancel_website_import(cx)),
            )
        } else {
            btn(
                "website-capture-btn",
                "Import Preview",
                Btn::Primary,
                !online_ok,
                cx.listener(move |this, _, _, cx| {
                    let raw = url_for_click
                        .as_ref()
                        .map(|i| i.read(cx).value().trim().to_owned())
                        .unwrap_or_default();
                    let cur_scope = local_ui_entity(&this.window_id, cx).read(cx).website_scope;
                    this.start_website_import(raw, cur_scope, cx);
                }),
            )
        };

        let scope_row = grouped_rows(
            "websites-scope-group",
            [self.local_choice_row(
                "Capture Scope",
                "Uses the local cloak-web helper to preview Markdown pages before saving to disk.",
                (
                    "website-scope",
                    &[("Single Page", "Single Page"), ("Site Docs", "Site Docs")],
                    scope.label(),
                ),
                |s, label| {
                    s.website_scope = if label == "Site Docs" {
                        WebsiteImportScope::Site
                    } else {
                        WebsiteImportScope::Page
                    };
                },
                cx,
            )],
            cx,
        );

        let phase_card: Option<AnyElement> = match phase_summary {
            WebsitePhaseView::Idle => None,
            WebsitePhaseView::InProgress { url, scope: sc } => Some(
                banner(
                    NoticeTone::InfoBlue,
                    "Capturing Website Preview",
                    format!(
                        "Running cloak-web ({}) for {}… Nothing is saved until you review and confirm.",
                        sc.label(),
                        middle_truncate(&url, 64)
                    ),
                    cx,
                )
                .into_any_element(),
            ),
            WebsitePhaseView::Failed {
                url,
                scope: sc,
                message,
            } => {
                let retry_url = url.clone();
                Some(
                    v_flex()
                        .id("website-import-failed-card")
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .py_2p5()
                        .gap_1p5()
                        .rounded(px(10.))
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(rgb(NoticeTone::ErrorRed.border_hex(cx.theme().is_dark())))
                        .child(
                            wrap_bar()
                                .justify_between()
                                .child(section_heading_xs("Website Capture Failed — Draft Preserved"))
                                .child(btn_pair(
                                    btn(
                                        "website-retry-btn",
                                        "Retry",
                                        Btn::Primary,
                                        !online_ok || retry_url.trim().is_empty(),
                                        cx.listener(move |this, _, _, cx| {
                                            this.start_website_import(retry_url.clone(), sc, cx);
                                        }),
                                    ),
                                    act_btn(
                                        "website-failed-dismiss-btn",
                                        "Dismiss",
                                        Btn::Ghost,
                                        cx.listener(|this, _, _, cx| {
                                            this.update_local_ui(cx, |s| {
                                                s.website_import_phase = WebsiteImportPhase::Idle;
                                            });
                                        }),
                                    ),
                                )),
                        )
                        .child(selectable_text("website-failed-msg", message, cx))
                        .into_any_element(),
                )
            }
            WebsitePhaseView::Preview {
                url,
                scope: sc,
                preview,
                saving,
            } => {
                let first = preview.pages.first();
                let preview_title = first
                    .map(|p| p.title.clone())
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| middle_truncate(&url, 48));
                let excerpt = first
                    .map(|p| end_truncate(p.text.trim(), 1_400))
                    .unwrap_or_default();
                let warnings_note = if preview.warnings.is_empty() {
                    String::new()
                } else {
                    format!(" Warnings: {}", preview.warnings.join(" "))
                };
                Some(
                    ClampedPreviewCard {
                        card_id: "website-preview-card",
                        sheet_id: "website-preview-sheet",
                        mono_id: "website-preview-url",
                        body_id: "website-preview-body",
                        heading: format!(
                            "Preview Ready ({}) · {}",
                            human_plural(preview.pages.len(), "page", "pages"),
                            end_truncate(&preview_title, 48)
                        ),
                        subtitle: format!(
                            "Scope: {} · Review below and click Save Snapshot to persist & index.{warnings_note}",
                            sc.label()
                        ),
                        mono_line: url,
                        body: excerpt,
                        mono_body: false,
                        primary_btn: Some((
                            "website-save-preview-btn",
                            pick(saving, "Saving & Indexing…", "Save Snapshot"),
                            saving,
                            Box::new(cx.listener(|this, _, _, cx| {
                                this.commit_website_preview(cx);
                            })),
                        )),
                        secondary_btn: None,
                        dismiss_btn: (
                            "website-discard-preview-btn",
                            "Discard Preview",
                            "Discard",
                            Box::new(cx.listener(|this, _, _, cx| {
                                this.update_local_ui(cx, |s| {
                                    s.website_import_phase = WebsiteImportPhase::Idle;
                                    s.status_notice =
                                        Some("Discarded website preview without saving.".into());
                                });
                            })),
                        ),
                    }
                    .into_any_element(),
                )
            }
        };

        let reader_card: Option<AnyElement> = opened.map(|view| {
            let page_ix = view
                .selected_page_ix
                .min(view.pages.len().saturating_sub(1));
            let page = view.pages.get(page_ix);
            let page_title = page
                .map(|p| p.title.clone())
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| view.record.title.clone());
            let page_url = page
                .map(|p| p.url.clone())
                .unwrap_or_else(|| view.record.url.clone());
            let page_body = page.map(|p| p.text.clone()).unwrap_or_default();
            let copy_md = page_body.clone();
            let (ask_title, ask_url, ask_body) =
                (page_title.clone(), page_url.clone(), page_body.clone());
            let q_input_click = question_input.clone();
            let total_pages = view.pages.len();
            let page_heading = if total_pages > 1 {
                format!(
                    "Saved Snapshot ({}/{}) · {}",
                    page_ix + 1,
                    total_pages,
                    end_truncate(&view.record.title, 44)
                )
            } else {
                format!("Saved Snapshot · {}", end_truncate(&view.record.title, 48))
            };
            let next_btn = (total_pages > 1).then(|| {
                let next_ix = (page_ix + 1) % total_pages;
                (
                    "website-reader-next-page-btn",
                    "Next Page",
                    false,
                    Box::new(cx.listener(move |this, _, _, cx| {
                        this.update_local_ui(cx, |s| {
                            if let Some(open) = &mut s.website_opened {
                                open.selected_page_ix = next_ix;
                            }
                        });
                    })) as ClickCallback,
                )
            });
            let copy_btn = Some((
                "website-reader-copy-btn",
                "Copy Markdown",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_md.clone()));
                    this.set_local_status_notice(
                        "Copied saved website Markdown to clipboard.".into(),
                        cx,
                    );
                })) as ClickCallback,
            ));
            v_flex()
                .w_full()
                .min_w_0()
                .gap_1p5()
                .child(ClampedPreviewCard {
                    card_id: "website-reader-card",
                    sheet_id: "website-reader-sheet",
                    mono_id: "website-reader-url",
                    body_id: "website-reader-body",
                    heading: page_heading,
                    subtitle: format!(
                        "{} · Saved {}",
                        website_record_meta(&view.record),
                        view.record.saved_at
                    ),
                    mono_line: page_url,
                    body: page_body,
                    mono_body: false,
                    primary_btn: next_btn,
                    secondary_btn: copy_btn,
                    dismiss_btn: (
                        "website-reader-close-btn",
                        "Close Reader",
                        "Close",
                        Box::new(cx.listener(|this, _, _, cx| {
                            this.update_local_ui(cx, |s| s.website_opened = None);
                        })),
                    ),
                })
                .child(input_bar(
                    "website-ask-ai-input",
                    question_input.as_ref(),
                    btn(
                        "website-ask-ai-btn",
                        "Ask Local AI",
                        Btn::Primary,
                        sess.locked,
                        cx.listener(move |this, _, window, cx| {
                            let q = q_input_click
                                .as_ref()
                                .map(|i| i.read(cx).value().to_string())
                                .unwrap_or_default();
                            this.ask_local_ai_about_website_page(
                                ask_title.clone(),
                                ask_url.clone(),
                                ask_body.clone(),
                                q,
                                window,
                                cx,
                            );
                        }),
                    ),
                ))
                .into_any_element()
        });

        let search_results_card: Option<AnyElement> =
            if break_mode == BreakUiMode::Normal && !raw_search.trim().is_empty() {
                let rec_lookup: BTreeMap<String, SavedWebsiteRecord> =
                    records.iter().map(|r| (r.id.clone(), r.clone())).collect();
                if searching {
                    Some(quiet_value("Searching indexed offline websites…", cx).into_any_element())
                } else if search_hits.is_empty() {
                    Some(
                        banner(
                            NoticeTone::Neutral,
                            "No Offline Website Matches",
                            format!(
                                "No indexed offline pages matched '{}'.",
                                end_truncate(raw_search.trim(), 48)
                            ),
                            cx,
                        )
                        .into_any_element(),
                    )
                } else {
                    let rows = search_hits.into_iter().enumerate().map(|(ix, hit)| {
                        let rec_opt = rec_lookup.get(&hit.record_id).cloned();
                        let page_ix = hit.page_ix;
                        let title = format!(
                            "{} · page {} [{}]",
                            end_truncate(&hit.site_title, 44),
                            page_ix + 1,
                            hit.citation
                        );
                        let open_btn = btn(
                            format!("website-search-open-{ix}"),
                            "Open Page",
                            Btn::Ghost,
                            rec_opt.is_none(),
                            cx.listener(move |this, _, _, cx| {
                                if let Some(rec) = rec_opt.clone() {
                                    this.open_saved_website(rec, page_ix, cx);
                                }
                            }),
                        );
                        selectable_row(
                            format!("website-search-hit-{ix}"),
                            title,
                            format!(
                                "{}\n{}",
                                hit.site_url,
                                end_truncate(&hit.snippet.replace('\n', " "), 220)
                            ),
                            false,
                            open_btn,
                            cx,
                        )
                    });
                    Some(grouped_rows("websites-search-hits-group", rows, cx).into_any_element())
                }
            } else {
                None
            };

        let list_body: AnyElement = if break_mode == BreakUiMode::Normal {
            if records.is_empty() {
                render_empty_state(
                    "websites-empty",
                    "No offline websites saved yet",
                    "Import a public http(s) documentation URL via cloak-web when Private cloud is \
                     active, review the preview, and click Save Snapshot to persist and index.",
                    None,
                    cx,
                )
                .into_any_element()
            } else if records.len() > 12 {
                let rows = Arc::new(records);
                let count = rows.len();
                render_virtual_rows(
                    "websites-saved-virtual",
                    count,
                    if narrow_320 { 126.0 } else { 92.0 },
                    320.0,
                    &websites_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let rec = rows[ix].clone();
                        let rec_open = rec.clone();
                        let rec_id = rec.id.clone();
                        vrow_line(
                            format!("website-row-{}", rec.id),
                            end_truncate(&rec.title, 64),
                            format!(
                                "{} · {}",
                                middle_truncate(&rec.url, 56),
                                website_record_meta(&rec)
                            ),
                            btn_pair(
                                act_btn(
                                    format!("website-open-{}", rec.id),
                                    "Open",
                                    Btn::Ghost,
                                    cx.listener(move |this, _, _, cx| {
                                        this.open_saved_website(rec_open.clone(), 0, cx);
                                    }),
                                ),
                                act_btn(
                                    format!("website-remove-{}", rec.id),
                                    "Remove",
                                    Btn::Ghost,
                                    cx.listener(move |this, _, _, cx| {
                                        this.delete_saved_website(rec_id.clone(), cx);
                                    }),
                                ),
                            ),
                            cx,
                        )
                    },
                )
                .into_any_element()
            } else {
                let rows = records.into_iter().map(|rec| {
                    let rec_open = rec.clone();
                    let rec_id = rec.id.clone();
                    row_sub(
                        end_truncate(&rec.title, 64),
                        format!(
                            "{} · {}",
                            middle_truncate(&rec.url, 56),
                            website_record_meta(&rec)
                        ),
                        btn_pair(
                            act_btn(
                                format!("website-open-{}", rec.id),
                                "Open",
                                Btn::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    this.open_saved_website(rec_open.clone(), 0, cx);
                                }),
                            ),
                            act_btn(
                                format!("website-remove-{}", rec.id),
                                "Remove",
                                Btn::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    this.delete_saved_website(rec_id.clone(), cx);
                                }),
                            ),
                        ),
                        cx,
                    )
                });
                grouped_rows("websites-saved-group", rows, cx).into_any_element()
            }
        } else {
            let saved_sites = websites_for_mode(&live_tuples, break_mode);
            if saved_sites.is_empty() {
                render_empty_state(
                    "websites-empty",
                    "No offline websites saved yet",
                    "Import a public http(s) documentation URL via cloak-web when Private cloud is active.",
                    None,
                    cx,
                )
                .into_any_element()
            } else if saved_sites.len() > 12 || break_mode == BreakUiMode::Huge {
                let rows = Arc::new(saved_sites);
                let count = rows.len();
                render_virtual_rows(
                    "websites-saved-virtual",
                    count,
                    if narrow_320 { 114.0 } else { 82.0 },
                    320.0,
                    &websites_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let (url, title, meta) = &rows[ix];
                        vrow_line(
                            format!("website-row-{ix}"),
                            end_truncate(title, 64),
                            format!("{} · {meta}", middle_truncate(url, 56)),
                            quiet_value("BreakUI preview", cx),
                            cx,
                        )
                    },
                )
                .into_any_element()
            } else {
                let rows = saved_sites.into_iter().map(|(url, title, meta)| {
                    kv_sub(
                        title,
                        format!("{} · {meta}", middle_truncate(&url, 64)),
                        "BreakUI preview",
                        cx,
                    )
                });
                grouped_rows("websites-saved-group", rows, cx).into_any_element()
            }
        };

        local_page_shell("local-websites-page")
            .child(page_header(
                "Websites · Offline Importer",
                Some(
                    "Capture clean readable Markdown copies of documentation pages via cloak-web, \
                     preview before saving, and index locally for offline search."
                        .into(),
                ),
                Some(
                    row_wrap()
                        .child(act_btn(
                            "websites-reload-btn",
                            "Reload",
                            Btn::Ghost,
                            cx.listener(|this, _, _, cx| this.sync_websites_readonly(true, cx)),
                        ))
                        .child(local_boundary_pill(
                            pick(online_ok, "Import ready", "Offline read-only"),
                            if online_ok {
                                PrivacyBadgeTone::PrivateCloud
                            } else {
                                PrivacyBadgeTone::LocalOnly
                            },
                            cx,
                        ))
                        .into_any_element(),
                ),
                cx,
            ))
            .when(!online_ok, |el| {
                el.child(render_inline_mode_switch_bar(
                    "websites-mode-switch",
                    "Website snapshot capture",
                    sess.security_profile,
                    sess.offline_session_enforced,
                    cx,
                ))
            })
            .when_some(store_notice, |el, note| {
                el.child(banner(
                    NoticeTone::InfoBlue,
                    "Website Library Notice",
                    note,
                    cx,
                ))
            })
            .child(scope_row)
            .child(input_bar(
                "website-capture-url-input",
                url_input.as_ref(),
                capture_btn,
            ))
            .when_some(phase_card, |el, card| el.child(card))
            .when_some(reader_card, |el, card| el.child(card))
            .when_some(search_input, |el, inp| {
                el.child(Input::new(&inp).id("websites-offline-search-input").w_full())
            })
            .when_some(search_results_card, |el, card| el.child(card))
            .child(section_sub(
                format!(
                    "Saved Offline Websites ({})",
                    human_plural(display_count, "site", "sites")
                ),
                "Persisted snapshots stay readable offline even in Strict Offline; only successfully \
                 indexed snapshots are marked searchable.",
                cx,
            ))
            .child(list_body)
    }

    fn render_freshness_error_card(
        &self,
        btn_id: &'static str,
        text_id: &'static str,
        title: &'static str,
        err_msg: String,
        cx: &mut Context<Self>,
    ) -> Div {
        v_flex()
            .w_full()
            .min_w_0()
            .px_3()
            .py_2p5()
            .gap_1p5()
            .rounded(px(10.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(rgb(NoticeTone::ErrorRed.border_hex(cx.theme().is_dark())))
            .child(
                wrap_bar()
                    .justify_between()
                    .child(section_heading_xs(title))
                    .child(act_btn(
                        btn_id,
                        "Rescan Folders",
                        Btn::Primary,
                        cx.listener(|this, _, _, cx| this.trigger_manual_rag_rescan(cx)),
                    )),
            )
            .child(selectable_text(text_id, err_msg, cx))
    }

    fn handle_media_action(
        &self,
        entry: &IndexedMediaEntry,
        action: CitationAction,
        cx: &mut Context<Self>,
    ) {
        self.verify_and_use_citation(
            CitationTarget::Media {
                folder_root: entry.folder_root.clone(),
                relative_path: entry.relative_path.clone(),
                expected_sha256: entry.sha256.clone(),
            },
            VerifiedExcerpt {
                title: entry.relative_path.clone(),
                citation_or_digest: format!("sha256:{}", entry.sha256),
                body: String::new(),
                folder_label: entry.grant_name.clone(),
                is_media: true,
            },
            action,
            entry.size_bytes,
            cx,
        );
    }

    fn sync_notebooks_readonly(&self, force: bool, cx: &mut Context<Self>) {
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let should_run = {
            let st = ui_ent.read(cx);
            force || (!st.notebook_library_loaded && !st.notebook_library_loading)
        };
        if !should_run {
            return;
        }
        let data_dir = self.service.data_dir();
        let expected_gen = ui_ent.update(cx, |s, _| {
            s.notebook_library_loading = true;
            s.notebook_load_gen = s.notebook_load_gen.saturating_add(1);
            s.notebook_load_gen
        });
        let expected_svc_gen = self.session.read(cx).service_generation;
        let ui_done = ui_ent.clone();
        cx.spawn(async move |weak, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    NotebookService::open_live(&data_dir)
                        .map(|svc| svc.snapshot())
                        .map_err(|e| e.to_string())
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let sess = this.session.read(cx);
                if sess.service_generation != expected_svc_gen {
                    return;
                }
                ui_done.update(cx, |s, cx| {
                    if s.notebook_load_gen != expected_gen {
                        return;
                    }
                    s.notebook_library_loading = false;
                    s.notebook_library_loaded = true;
                    match loaded {
                        Ok(snap) => {
                            s.notebook_error_notice = None;
                            apply_notebook_snapshot(s, snap, None, cx);
                        }
                        Err(err) => {
                            s.notebook_error_notice =
                                Some(format!("Could not read local notebook library: {err}"));
                        }
                    }
                    cx.notify();
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn run_notebook_mutation(
        &self,
        locked_msg: &'static str,
        cx: &mut Context<Self>,
        work: impl FnOnce(
            PathBuf,
        )
            -> Result<(NotebookLibrarySnapshot, NotebookDocument, String), String>
        + Send
        + 'static,
    ) {
        if self.session.read(cx).locked {
            return self.update_local_ui(cx, |s| {
                s.notebook_error_notice = Some(locked_msg.into());
            });
        }
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let data_dir = self.service.data_dir();
        let expected_gen = ui_ent.update(cx, |s, _| {
            s.notebook_mutate_gen = s.notebook_mutate_gen.saturating_add(1);
            s.notebook_error_notice = None;
            s.notebook_mutate_gen
        });
        let expected_svc_gen = self.session.read(cx).service_generation;
        let ui_done = ui_ent.clone();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { work(data_dir) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let sess = this.session.read(cx);
                if sess.locked || sess.service_generation != expected_svc_gen {
                    return;
                }
                ui_done.update(cx, |s, cx| {
                    if s.notebook_mutate_gen != expected_gen {
                        return;
                    }
                    match res {
                        Ok((snap, doc, notice)) => {
                            s.notebook_library_loaded = true;
                            s.notebook_error_notice = None;
                            s.notebook_launch_notice = Some(notice);
                            apply_notebook_snapshot(s, snap, Some(doc.document_id), cx);
                        }
                        Err(err) => s.notebook_error_notice = Some(err),
                    }
                    cx.notify();
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn create_notebook_from_selected_template(&self, cx: &mut Context<Self>) {
        let slug = local_ui_entity(&self.window_id, cx)
            .read(cx)
            .notebook_selected_id
            .clone();
        let kind = NotebookTemplateKind::parse(&slug).unwrap_or(NotebookTemplateKind::BioEmu2Mlx);
        self.run_notebook_mutation(
            "Unlock Cloak before creating a local notebook.",
            cx,
            move |data_dir| {
                let mut svc = NotebookService::open_live(&data_dir).map_err(|e| e.to_string())?;
                let doc = svc
                    .create_from_template(kind, None)
                    .map_err(|e| format!("Could not create notebook from template: {e}"))?;
                let notice = format!(
                    "Created saved marimo notebook '{}' ({} · rev {} · Network: Off).",
                    doc.title, doc.document_id, doc.local_document_revision
                );
                Ok((svc.snapshot(), doc, notice))
            },
        );
    }

    fn import_notebook_from_input(&self, cx: &mut Context<Self>) {
        let raw_path = local_ui_entity(&self.window_id, cx)
            .read(cx)
            .notebook_import_path_input
            .as_ref()
            .map(|inp| inp.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        if raw_path.is_empty() {
            return self.update_local_ui(cx, |s| {
                s.notebook_error_notice =
                    Some("Enter a local .ipynb or .py file path to import.".into());
            });
        }
        self.run_notebook_mutation(
            "Unlock Cloak before importing a local notebook.",
            cx,
            move |data_dir| {
                let (snap, doc) = import_local_notebook_file(&data_dir, Path::new(&raw_path))?;
                let warn_sfx = if doc.conversion_warnings.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", doc.conversion_warnings.join("; "))
                };
                let notice = format!(
                    "Imported '{}' ({} · SourceOnly read-only preview){warn_sfx}.",
                    doc.title, doc.document_id
                );
                Ok((snap, doc, notice))
            },
        );
    }

    fn update_selected_notebook_runtime(
        &self,
        doc_id: String,
        expected_rev: u64,
        runtime_kind: NotebookRuntimeKind,
        trust_state: NotebookTrustLevel,
        cx: &mut Context<Self>,
    ) {
        let sess = self.session.read(cx);
        let (profile, offline) = (sess.security_profile, sess.offline_session_enforced);
        self.run_notebook_mutation(
            "Unlock Cloak before changing notebook runtime settings.",
            cx,
            move |data_dir| {
                let mut svc = NotebookService::open_live(&data_dir).map_err(|e| e.to_string())?;
                let cur = svc.get(&doc_id).map_err(|e| e.to_string())?;
                if cur.local_document_revision != expected_rev {
                    return Err(format!(
                        "Notebook changed to revision {} while updating; reload first.",
                        cur.local_document_revision
                    ));
                }
                let doc = svc
                    .set_trust_and_runtime(
                        &doc_id,
                        trust_state,
                        runtime_kind,
                        NotebookNetworkPolicy::Off,
                        profile,
                        offline,
                    )
                    .map_err(|e| e.to_string())?;
                let notice = format!(
                    "Updated '{}' runtime to {} ({:?} · Network: Off).",
                    doc.title,
                    runtime_kind_label(doc.runtime_kind),
                    doc.trust_state
                );
                Ok((svc.snapshot(), doc, notice))
            },
        );
    }

    fn resolve_notebook_proposal(
        &self,
        doc_id: String,
        expected_rev: u64,
        proposal_id: String,
        commit: bool,
        cx: &mut Context<Self>,
    ) {
        self.run_notebook_mutation(
            "Unlock Cloak before reviewing proposed cell edits.",
            cx,
            move |data_dir| {
                let mut svc = NotebookService::open_live(&data_dir).map_err(|e| e.to_string())?;
                let cur = svc.get(&doc_id).map_err(|e| e.to_string())?;
                if cur.local_document_revision != expected_rev {
                    return Err(format!(
                        "Notebook changed to revision {} before review completed; reload first.",
                        cur.local_document_revision
                    ));
                }
                let doc = if commit {
                    svc.commit_cell_edits(&doc_id, &proposal_id, false)
                } else {
                    svc.dismiss_cell_edit(&doc_id, &proposal_id)
                }
                .map_err(|e| e.to_string())?;
                let notice = format!(
                    "{} proposed cell edit on '{}' (rev {}).",
                    pick(commit, "Committed", "Dismissed"),
                    doc.title,
                    doc.local_document_revision
                );
                Ok((svc.snapshot(), doc, notice))
            },
        );
    }

    fn open_notebook_in_external_browser_checked(&self, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.update_local_ui(cx, |s| {
                s.notebook_error_notice =
                    Some("Unlock Cloak before opening a local notebook session.".into());
            });
        }
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let selected_doc = ui_ent.read(cx).selected_notebook_doc().cloned();
        let Some(doc) = selected_doc else {
            return self.update_local_ui(cx, |s| {
                s.notebook_launch_notice = None;
                s.notebook_error_notice = Some(
                    "Templates are unsaved read-only previews. Create or select a saved local \
                     notebook first before opening an external browser session."
                        .into(),
                );
            });
        };
        let sess_snap = self.session.read(cx).clone();
        let data_dir = self.service.data_dir();
        let expected_gen = ui_ent.update(cx, |s, _| {
            s.notebook_launch_gen = s.notebook_launch_gen.saturating_add(1);
            s.notebook_error_notice = None;
            s.notebook_launch_gen
        });
        let expected_svc_gen = sess_snap.service_generation;
        let profile = sess_snap.security_profile;
        let offline = sess_snap.offline_session_enforced;
        let ui_done = ui_ent.clone();
        cx.spawn(async move |weak, cx| {
            let check = cx
                .background_executor()
                .spawn(async move {
                    check_notebook_external_launch_readiness(&data_dir, &doc, profile, offline)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let sess = this.session.read(cx);
                if sess.locked || sess.service_generation != expected_svc_gen {
                    return;
                }
                let is_current = ui_done.read(cx).notebook_launch_gen == expected_gen;
                if !is_current {
                    return;
                }
                match check {
                    Ok(url) => {
                        cx.open_url(&url);
                        ui_done.update(cx, |s, cx| {
                            s.notebook_error_notice = None;
                            s.notebook_launch_notice = Some(format!(
                                "Verified live loopback marimo session at {url} and opened in external browser."
                            ));
                            cx.notify();
                        });
                    }
                    Err(reason) => {
                        ui_done.update(cx, |s, cx| {
                            s.notebook_launch_notice = None;
                            s.notebook_error_notice = Some(reason);
                            cx.notify();
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn render_local_notebooks_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_content_tools_observers(cx);
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let break_mode = ui_ent.read(cx).break_ui_mode;
        if break_mode == BreakUiMode::Normal {
            self.sync_notebooks_readonly(false, cx);
        }
        let sess = self.session.read(cx).clone();
        let (
            selected_template,
            selected_doc,
            saved_docs,
            diff_mode,
            diff_label,
            launch_notice,
            error_notice,
            import_input,
            diff_state,
        ) = ui_ent.update(cx, |st, cx| {
            let ds = st.ensure_notebook_diff(cx);
            let docs = if break_mode == BreakUiMode::Empty {
                Vec::new()
            } else {
                st.notebook_library_snapshot
                    .as_ref()
                    .map(|snap| snap.notebooks.clone())
                    .unwrap_or_default()
            };
            (
                st.notebook_selected_id.clone(),
                (break_mode != BreakUiMode::Empty)
                    .then(|| st.selected_notebook_doc().cloned())
                    .flatten(),
                docs,
                st.notebook_diff_mode,
                st.notebook_diff_label.clone(),
                st.notebook_launch_notice.clone(),
                st.notebook_error_notice.clone(),
                st.notebook_import_path_input.clone(),
                ds,
            )
        });
        let diff_toggle = h_flex()
            .flex_shrink_0()
            .gap_1()
            .children(
                [
                    (DiffMode::Unified, "nb-diff-unified", "Unified"),
                    (DiffMode::Split, "nb-diff-split", "Split"),
                ]
                .into_iter()
                .map(|(mode, id, lbl)| {
                    choice_btn(
                        id,
                        lbl,
                        diff_mode == mode,
                        cx.listener(move |this, _, _, cx| {
                            local_ui_entity(&this.window_id, cx).update(cx, |s, cx| {
                                s.notebook_diff_mode = mode;
                                s.rebuild_notebook_diff(cx);
                                cx.notify();
                            });
                            cx.notify();
                        }),
                    )
                }),
            )
            .into_any_element();

        let pending_prop = selected_doc
            .as_ref()
            .and_then(|d| d.proposed_edits.iter().find(|p| !p.committed).cloned());
        let header_actions = row_wrap()
            .child(btn(
                "notebook-reload-btn",
                "Reload Library",
                Btn::Ghost,
                sess.locked,
                cx.listener(|this, _, _, cx| this.sync_notebooks_readonly(true, cx)),
            ))
            .child(btn(
                "notebook-create-template-btn",
                "Save Template to Library",
                Btn::Ghost,
                sess.locked,
                cx.listener(|this, _, _, cx| this.create_notebook_from_selected_template(cx)),
            ))
            .child(btn(
                "notebook-launch-external-btn",
                "Open in External Browser",
                Btn::Primary,
                sess.locked,
                cx.listener(|this, _, _, cx| {
                    this.open_notebook_in_external_browser_checked(cx);
                }),
            ))
            .into_any_element();

        local_page_shell("local-notebooks-page")
            .child(page_header(
                format!(
                    "Notebooks · marimo {PINNED_MARIMO_VERSION} (Python {PINNED_PYTHON_VERSION})"
                ),
                Some(
                    "Inspect real saved marimo notebooks and pending cell edits inline via GPUI \
                     Diff; live sessions open only in an external browser when a loopback server \
                     is verified ready (never an inline webview)."
                        .into(),
                ),
                Some(header_actions),
                cx,
            ))
            .child(banner(
                NoticeTone::Neutral,
                "External Browser Execution Boundary",
                MARIMO_SANDBOX_HONESTY_NOTICE,
                cx,
            ))
            .when_some(error_notice, |el, msg| {
                el.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .py_2()
                        .gap_1()
                        .rounded(px(10.))
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(rgb(NoticeTone::SecurityOrange.border_hex(cx.theme().is_dark())))
                        .child(section_heading_xs("Notebook Runtime / Action Notice"))
                        .child(selectable_text("notebook-error-notice-text", msg, cx)),
                )
            })
            .when_some(launch_notice, |el, msg| {
                el.child(banner(NoticeTone::InfoBlue, "Notebook Library", msg, cx))
            })
            .child(input_bar(
                "notebook-import-path-input",
                import_input.as_ref(),
                btn(
                    "notebook-import-btn",
                    "Import .ipynb / .py",
                    Btn::Ghost,
                    sess.locked,
                    cx.listener(|this, _, _, cx| this.import_notebook_from_input(cx)),
                ),
            ))
            .child(section_sub(
                format!(
                    "Saved Local Notebooks ({})",
                    human_plural(saved_docs.len(), "notebook", "notebooks")
                ),
                "Read-only snapshot from NotebookService; zero fabricated notebooks when disk is empty.",
                cx,
            ))
            .child(if saved_docs.is_empty() {
                render_empty_state(
                    "notebooks-saved-empty",
                    "No saved local notebooks on disk yet",
                    "Preview a template below and click Save Template to Library, or import an existing .ipynb / .py file.",
                    None,
                    cx,
                )
                .into_any_element()
            } else {
                let active_id = selected_doc.as_ref().map(|d| d.document_id.as_str());
                let rows = saved_docs.iter().map(|doc| {
                    let is_sel = active_id == Some(doc.document_id.as_str());
                    let doc_id = doc.document_id.clone();
                    let rev = doc.local_document_revision;
                    let pending_n = doc.proposed_edits.iter().filter(|p| !p.committed).count();
                    let pending_tag = if pending_n > 0 {
                        format!(" · {} pending", human_plural(pending_n, "edit", "edits"))
                    } else {
                        String::new()
                    };
                    selectable_row(
                        format!("nb-doc-meta-{}", doc.document_id),
                        format!("{} (rev {rev}{pending_tag})", doc.title),
                        format!(
                            "{} · {:?} · {} · {} cells",
                            doc.document_id,
                            doc.trust_state,
                            runtime_kind_label(doc.runtime_kind),
                            doc.cells.len()
                        ),
                        true,
                        choice_btn(
                            format!("nb-select-doc-{}", doc.document_id),
                            pick(is_sel, "Selected", "Inspect"),
                            is_sel,
                            cx.listener(move |this, _, _, cx| {
                                local_ui_entity(&this.window_id, cx).update(cx, |s, cx| {
                                    s.notebook_selected_doc_id = Some(doc_id.clone());
                                    s.notebook_selected_revision = rev;
                                    s.rebuild_notebook_diff(cx);
                                    cx.notify();
                                });
                                cx.notify();
                            }),
                        ),
                        cx,
                    )
                });
                grouped_rows("notebooks-saved-group", rows, cx).into_any_element()
            })
            .when_some(selected_doc.clone(), |el, doc| {
                let doc_id_r = doc.document_id.clone();
                let rev_r = doc.local_document_revision;
                let rt_buttons = row_wrap().children(
                    [
                        (
                            NotebookRuntimeKind::LocalPython,
                            NotebookTrustLevel::LocalTrusted,
                            "Local Python",
                        ),
                        (
                            NotebookRuntimeKind::SealedVm,
                            NotebookTrustLevel::Sealed,
                            "Sealed VM",
                        ),
                        (
                            NotebookRuntimeKind::Wasm,
                            NotebookTrustLevel::Wasm,
                            "WASM",
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(ix, (rk, trust, lbl))| {
                        let id_c = doc_id_r.clone();
                        let active =
                            doc.runtime_kind == rk && trust_allows_runtime(doc.trust_state, rk);
                        choice_btn(
                            format!("nb-runtime-opt-{ix}"),
                            lbl,
                            active,
                            cx.listener(move |this, _, _, cx| {
                                this.update_selected_notebook_runtime(
                                    id_c.clone(),
                                    rev_r,
                                    rk,
                                    trust,
                                    cx,
                                );
                            }),
                        )
                    }),
                );
                let mut rows = vec![
                    selectable_row(
                        "nb-selected-source-meta",
                        "Saved Source Path & SHA-256",
                        format!(
                            "{}\nsha256:{}",
                            doc.source_path.display(),
                            doc.source_sha256
                        ),
                        true,
                        quiet_value(format!("rev {}", doc.local_document_revision), cx),
                        cx,
                    ),
                    row_sub(
                        "Runtime & Trust Boundary (Network: Off)",
                        format!(
                            "Current: {:?} / {} · explicitly approve a runtime before external launch.",
                            doc.trust_state,
                            runtime_kind_label(doc.runtime_kind)
                        ),
                        rt_buttons,
                        cx,
                    ),
                ];
                if let Some(prop) = pending_prop {
                    let (d_commit, p_commit) = (doc.document_id.clone(), prop.proposal_id.clone());
                    let (d_dismiss, p_dismiss) = (doc.document_id.clone(), prop.proposal_id.clone());
                    let rev_p = doc.local_document_revision;
                    rows.push(row_sub(
                        format!("Pending Cell Edit · {} ({})", prop.cell_id, prop.proposed_by),
                        prop.rationale.clone(),
                        btn_pair(
                            btn(
                                "nb-commit-proposal-btn",
                                "Commit Edit",
                                Btn::Primary,
                                sess.locked,
                                cx.listener(move |this, _, _, cx| {
                                    this.resolve_notebook_proposal(
                                        d_commit.clone(),
                                        rev_p,
                                        p_commit.clone(),
                                        true,
                                        cx,
                                    );
                                }),
                            ),
                            btn(
                                "nb-dismiss-proposal-btn",
                                "Dismiss",
                                Btn::Ghost,
                                sess.locked,
                                cx.listener(move |this, _, _, cx| {
                                    this.resolve_notebook_proposal(
                                        d_dismiss.clone(),
                                        rev_p,
                                        p_dismiss.clone(),
                                        false,
                                        cx,
                                    );
                                }),
                            ),
                        ),
                        cx,
                    ));
                }
                el.child(grouped_rows("notebooks-selected-meta-group", rows, cx))
            })
            .child(section_sub(
                "Template Previews (Unsaved — Read-Only)",
                "Select a template to preview its real generated marimo source before saving to your library.",
                cx,
            ))
            .child(wrap_bar().gap_1p5().children(
                notebook_template_catalog().into_iter().map(|tpl| {
                    let slug = tpl.id.to_ascii_lowercase();
                    let active = selected_doc.is_none() && selected_template == slug;
                    let slug_click = slug.clone();
                    choice_btn(
                        format!("notebook-tpl-{slug}"),
                        tpl.title,
                        active,
                        cx.listener(move |this, _, _, cx| {
                            local_ui_entity(&this.window_id, cx).update(cx, |s, cx| {
                                s.notebook_selected_doc_id = None;
                                s.notebook_selected_id = slug_click.clone();
                                s.rebuild_notebook_diff(cx);
                                cx.notify();
                            });
                            cx.notify();
                        }),
                    )
                }),
            ))
            .child(header_bar(
                if diff_label.is_empty() {
                    format!("Template Preview (unsaved) · {selected_template}.py")
                } else {
                    diff_label
                },
                Some(
                    "Authoritative marimo source & cell-edit diff powered by cloak_core::notebooks."
                        .into(),
                ),
                Some(diff_toggle),
                cx,
            ))
            .child(
                div()
                    .id("notebook-inline-diff-gutter")
                    .w_full()
                    .min_w_0()
                    .h(px(260.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .overflow_hidden()
                    .child(
                        Diff::new(&diff_state)
                            .line_number(true)
                            .change_indicator(DiffChangeIndicator::Bars)
                            .soft_wrap(true)
                            .w_full()
                            .h(px(260.)),
                    ),
            )
    }

    fn trigger_recipe_preview(&self, fmt: &'static str, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let expected_gen = ui_ent.update(cx, |s, _| {
            s.recipe_gen = s.recipe_gen.saturating_add(1);
            s.recipe_running = true;
            s.recipe_gen
        });
        let expected_svc_gen = self.session.read(cx).service_generation;
        let snap = self.service.workspace_agent_snapshot();
        let threads: Vec<Arc<ConversationThread>> = snap
            .thread_summaries
            .iter()
            .filter_map(|s| self.service.workspace_thread_by_id(&s.id))
            .collect();
        let ui_done = ui_ent.clone();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { build_scrubbed_recipe_preview(fmt, &threads) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let sess = this.session.read(cx);
                if sess.locked || sess.service_generation != expected_svc_gen {
                    return;
                }
                ui_done.update(cx, |s, _| {
                    if s.recipe_gen != expected_gen {
                        return;
                    }
                    s.recipe_running = false;
                    let notice = if result.raw_turn_count == 0 {
                        format!(
                            "No local conversation turns available for {fmt} preview \
                             (0 threads with messages). Start a local chat first."
                        )
                    } else {
                        format!(
                            "Built {fmt} preview from {} ({}, {} unique, {} deduped): \
                             {} redacted, {} (~{}).",
                            human_plural(result.thread_count, "thread", "threads"),
                            human_plural(result.raw_turn_count, "turn", "turns"),
                            result.included_record_count,
                            result.deduped_count,
                            human_plural(result.secrets_redacted, "secret", "secrets"),
                            format_bytes(result.output_bytes as u64),
                            human_plural(result.approx_tokens, "token", "tokens"),
                        )
                    };
                    s.recipe_preview = Some(result);
                    s.status_notice = Some(notice);
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn render_local_recipes_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_content_tools_observers(cx);
        let sess = self.session.read(cx).clone();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let (fmt, running, preview) = {
            let ui = ui_ent.read(cx);
            (
                ui.recipe_format,
                ui.recipe_running,
                ui.recipe_preview.clone(),
            )
        };
        let ws = self.service.workspace_agent_snapshot();
        let available_threads = ws.thread_summaries.len();
        let available_msgs: usize = ws.thread_summaries.iter().map(|t| t.message_count).sum();

        let preview_section: Option<AnyElement> = preview.map(|res| {
            if res.raw_turn_count == 0 {
                banner(
                    NoticeTone::InfoBlue,
                    "No Local Conversation Turns to Export",
                    format!(
                        "Inspected local workspace threads for {} (0 threads with messages, 0 turns). \
                         Start a local conversation in Chat first, then preview again.",
                        res.format
                    ),
                    cx,
                )
                .into_any_element()
            } else {
                let copy_jsonl = res.full_jsonl.clone();
                let trunc_note = if res.truncated_preview {
                    " Preview shows complete leading JSONL lines; Copy copies full scrubbed JSONL."
                } else {
                    ""
                };
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(metrics_rows(
                        [
                            (
                                "Threads & Turns",
                                format!("{} / {}", res.thread_count, res.raw_turn_count),
                                format!(
                                    "{} unique ({} deduped)",
                                    res.included_record_count, res.deduped_count
                                ),
                            ),
                            (
                                "Secrets Redacted",
                                res.secrets_redacted.to_string(),
                                "PrivacyShield::scrub_secrets".into(),
                            ),
                            (
                                "Scrubbed Output",
                                format_bytes(res.output_bytes as u64),
                                format!(
                                    "~{} · {}",
                                    human_plural(res.approx_tokens, "token", "tokens"),
                                    res.format
                                ),
                            ),
                        ],
                        cx,
                    ))
                    .child(ClampedPreviewCard {
                        card_id: "recipe-preview-card",
                        sheet_id: "recipe-preview-sheet",
                        mono_id: "recipe-preview-meta",
                        body_id: "recipe-preview-jsonl",
                        heading: format!("Scrubbed {} Preview", res.format),
                        subtitle: format!(
                            "Computed locally over {} ({}, {} redacted).{trunc_note}",
                            human_plural(res.thread_count, "thread", "threads"),
                            human_plural(res.raw_turn_count, "turn", "turns"),
                            human_plural(res.secrets_redacted, "secret", "secrets"),
                        ),
                        mono_line: format!(
                            "format={} | records={} | deduped={} | secrets_redacted={} | bytes={}",
                            res.format,
                            res.included_record_count,
                            res.deduped_count,
                            res.secrets_redacted,
                            res.output_bytes,
                        ),
                        body: res.preview_excerpt,
                        mono_body: true,
                        primary_btn: Some((
                            "recipe-preview-copy-btn",
                            "Copy Scrubbed JSONL",
                            false,
                            Box::new(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    copy_jsonl.clone(),
                                ));
                                this.set_local_status_notice(
                                    "Copied full scrubbed recipe JSONL to clipboard.".into(),
                                    cx,
                                );
                            })),
                        )),
                        secondary_btn: None,
                        dismiss_btn: (
                            "recipe-preview-clear-btn",
                            "Clear Preview",
                            "Clear",
                            Box::new(cx.listener(|this, _, _, cx| {
                                this.update_local_ui(cx, |s| s.recipe_preview = None);
                            })),
                        ),
                    })
                    .into_any_element()
            }
        });

        local_page_shell("local-recipes-page")
            .child(page_header(
                "Local Recipes & Data Builders",
                Some(
                    "Build Privacy-Shield-scrubbed ChatML, ShareGPT, DPO, and GRPO training \
                     JSONL over real local workspace conversations."
                        .into(),
                ),
                Some(
                    local_boundary_pill("Automatic secret scrub", PrivacyBadgeTone::LocalOnly, cx)
                        .into_any_element(),
                ),
                cx,
            ))
            .child(grouped_rows(
                "recipes-builder-group",
                [
                    self.local_choice_row(
                        "Export Dataset Format",
                        "Secrets are scrubbed with PrivacyShield::scrub_secrets before formatting.",
                        (
                            "recipe-fmt",
                            &[
                                ("ChatML JSONL", "ChatML JSONL"),
                                ("ShareGPT JSONL", "ShareGPT JSONL"),
                                ("DPO JSONL", "DPO JSONL"),
                                ("GRPO JSONL", "GRPO JSONL"),
                            ],
                            fmt,
                        ),
                        |s, label| {
                            if s.recipe_format != label {
                                s.recipe_format = label;
                                s.recipe_preview = None;
                            }
                        },
                        cx,
                    ),
                    action_row(
                        "Generate Scrubbed Recipe Preview",
                        format!(
                            "Target format: {fmt} · Live workspace: {} ({}).",
                            human_plural(available_threads, "thread", "threads"),
                            human_plural(available_msgs, "message", "messages"),
                        ),
                        (
                            "recipe-preview-run",
                            pick(running, "Scrubbing…", "Preview Recipe"),
                            Btn::Primary,
                            sess.locked || running,
                        ),
                        cx.listener(move |this, _, _, cx| {
                            this.trigger_recipe_preview(fmt, cx);
                        }),
                        cx,
                    ),
                ],
                cx,
            ))
            .when_some(preview_section, |el, section| el.child(section))
    }

    pub(crate) fn render_local_media_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_content_tools_observers(cx);
        let sess = self.session.read(cx).clone();
        let caps = self.service.platform_capabilities();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let (break_mode, narrow_320, media_scroll) = (
            ui.break_ui_mode,
            ui.narrow_320_preview,
            ui.media_scroll.clone(),
        );
        let active_grants = self.active_project_grants();
        if break_mode == BreakUiMode::Normal {
            self.sync_live_rag_state(
                &active_grants,
                None,
                sess.locked,
                sess.service_generation,
                cx,
            );
        }
        let rag_ent = library_rag_entity(&self.window_id, cx);
        let (live_media, freshness_error, verified_excerpt) = {
            let st = rag_ent.read(cx);
            (
                st.all_media_entries(),
                st.freshness_error.clone(),
                st.verified_excerpt.clone().filter(|e| e.is_media),
            )
        };
        let os_media_note = match caps.os {
            "macos" => "macOS: Apple Vision OCR + symlink-safe local PNG/WAV SHA-256 verification.",
            "windows" => {
                "Windows: Local folder OCR + symlink-safe PNG/WAV SHA-256 verification (Apple Photos unavailable)."
            }
            _ => {
                "Linux: Local folder OCR + symlink-safe PNG/WAV SHA-256 verification (Apple Photos unavailable)."
            }
        };
        let win_id_mount = self.window_id.clone();
        let item_count = if break_mode == BreakUiMode::Normal {
            live_media.len()
        } else {
            media_items_for_mode(break_mode).len()
        };
        let right_slot = row_wrap()
            .child(ResponsiveRescanButton {
                id: "media-rescan-folders-btn",
                disabled: sess.locked || active_grants.is_empty(),
                on_click: Box::new(cx.listener(|this, _, _, cx| {
                    this.trigger_manual_rag_rescan(cx);
                })),
            })
            .child(local_boundary_pill(
                human_plural(item_count, "item", "items").as_str(),
                PrivacyBadgeTone::LocalOnly,
                cx,
            ))
            .into_any_element();

        let list_body = if break_mode == BreakUiMode::Normal {
            render_virtual_or_empty(
                live_media,
                (
                    "media-empty",
                    "No indexed local media files",
                    "Approve a project folder containing PNG screenshots or PCM WAV recordings to verify and search offline.",
                    None,
                ),
                "local-media-virtual",
                (if narrow_320 { 126.0 } else { 96.0 }, 340.0),
                &media_scroll,
                cx,
                |_this, m, _ix, _win, cx| {
                    let m_copy = m.clone();
                    let m_attach = m.clone();
                    vrow_line(
                        format!("media-row-{}", m.id),
                        middle_truncate(&m.relative_path, 56),
                        format!(
                            "{} · {} · sha256:{}",
                            m.kind,
                            format_bytes(m.size_bytes),
                            middle_truncate(&m.sha256, 20)
                        ),
                        btn_pair(
                            act_btn(
                                format!("media-verify-copy-{}", m.id),
                                "Verify & Copy",
                                Btn::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    this.handle_media_action(&m_copy, CitationAction::Copy, cx);
                                }),
                            ),
                            act_btn(
                                format!("media-attach-{}", m.id),
                                "Attach",
                                Btn::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    this.handle_media_action(&m_attach, CitationAction::Attach, cx);
                                }),
                            ),
                        ),
                        cx,
                    )
                },
            )
        } else {
            let items = media_items_for_mode(break_mode);
            render_virtual_or_empty(
                items,
                (
                    "media-empty",
                    "No indexed local media files",
                    "Approve a media folder in Local Access to search OCR text, captions, and audio transcripts offline.",
                    None,
                ),
                "local-media-virtual",
                (if narrow_320 { 112.0 } else { 78.0 }, 340.0),
                &media_scroll,
                cx,
                |_this, m, _ix, _win, cx| {
                    vrow_line(
                        format!("media-row-{}", m.id),
                        middle_truncate(&m.filename, 56),
                        end_truncate(&m.summary, 120),
                        quiet_value(format!("{} · {}", m.kind, format_bytes(m.size_bytes)), cx),
                        cx,
                    )
                },
            )
        };

        local_page_shell("local-media-page")
            .child(window_mount_hook(move |window, cx| {
                bind_library_rag_window_close(&win_id_mount, window, cx);
            }))
            .child(page_header(
                "Local Media Search",
                Some(os_media_note.into()),
                Some(right_slot),
                cx,
            ))
            .when_some(freshness_error, |el, err_msg| {
                el.child(self.render_freshness_error_card(
                    "media-freshness-rescan-btn",
                    "media-freshness-error-text",
                    "Media Changed Since Indexing — Rescan Required",
                    err_msg,
                    cx,
                ))
            })
            .when_some(verified_excerpt, |el, excerpt| {
                let rag_dismiss = rag_ent.clone();
                el.child(render_verified_excerpt_card(
                    excerpt,
                    Box::new(cx.listener(move |_, _, _, cx| {
                        rag_dismiss.update(cx, |st, _| st.verified_excerpt = None);
                        cx.notify();
                    })),
                ))
            })
            .child(list_body)
    }
}

enum WebsitePhaseView {
    Idle,
    InProgress {
        url: String,
        scope: WebsiteImportScope,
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

#[derive(IntoElement)]
struct ClampedPreviewCard {
    card_id: &'static str,
    sheet_id: &'static str,
    mono_id: &'static str,
    body_id: &'static str,
    heading: String,
    subtitle: String,
    mono_line: String,
    body: String,
    mono_body: bool,
    primary_btn: Option<(&'static str, &'static str, bool, ClickCallback)>,
    secondary_btn: Option<(&'static str, &'static str, bool, ClickCallback)>,
    dismiss_btn: (&'static str, &'static str, &'static str, ClickCallback),
}

impl RenderOnce for ClampedPreviewCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (dismiss_id, dismiss_full, dismiss_short, on_dismiss) = self.dismiss_btn;
        let dismiss_lbl = compact_label(window, dismiss_full, dismiss_short);
        let controls = row_wrap()
            .when_some(self.primary_btn, |bar, (id, label, disabled, on_click)| {
                bar.child(btn(id, label, Btn::Primary, disabled, on_click))
            })
            .when_some(
                self.secondary_btn,
                |bar, (id, label, disabled, on_click)| {
                    bar.child(btn(id, label, Btn::Ghost, disabled, on_click))
                },
            )
            .child(act_btn(dismiss_id, dismiss_lbl, Btn::Ghost, on_dismiss));
        card_box(self.card_id, cx)
            .child(
                wrap_bar()
                    .justify_between()
                    .child(section_heading_xs(self.heading))
                    .child(controls),
            )
            .child(quiet_value(self.subtitle, cx))
            .child(selectable_mono(self.mono_id, self.mono_line, cx))
            .when(!self.body.is_empty(), |card| {
                let inner = if self.mono_body {
                    selectable_mono(self.body_id, self.body, cx)
                } else {
                    selectable_text(self.body_id, self.body, cx)
                };
                card.child(
                    clamped_sheet(self.sheet_id, window)
                        .p_2()
                        .rounded(px(8.))
                        .bg(cx.theme().background)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(inner),
                )
            })
    }
}

fn website_record_meta(rec: &SavedWebsiteRecord) -> String {
    let pages = human_plural(rec.page_count, "page", "pages");
    if rec.indexed {
        format!("Saved offline · {pages} · searchable")
    } else if let Some(err) = &rec.index_error {
        format!(
            "Saved offline · {pages} · not indexed ({})",
            end_truncate(err, 48)
        )
    } else {
        format!("Saved offline · {pages} · not indexed")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedWebsiteUrl {
    pub normalized: String,
    pub host: String,
    pub port: u16,
    pub is_ip_literal: bool,
}

fn is_blocked_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        || (a == 100 && (64..=127).contains(&b))
        || (a == 198 && matches!(b, 18 | 19))
}

fn is_blocked_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_blocked_ipv4(v4);
    }
    let segs = ip.segments();
    let embedded_v4 = Ipv4Addr::new(
        (segs[6] >> 8) as u8,
        (segs[6] & 0xff) as u8,
        (segs[7] >> 8) as u8,
        (segs[7] & 0xff) as u8,
    );
    // IPv4-compatible `::/96` and NAT64 well-known `64:ff9b::/96`
    if ((segs[0..6] == [0; 6] && ip != Ipv6Addr::LOCALHOST && ip != Ipv6Addr::UNSPECIFIED)
        || (segs[0] == 0x0064 && segs[1] == 0xff9b && segs[2..6] == [0; 4]))
        && is_blocked_ipv4(embedded_v4)
    {
        return true;
    }
    let s0 = segs[0];
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (s0 & 0xfe00) == 0xfc00
        || (s0 & 0xffc0) == 0xfe80
        || (s0 & 0xffc0) == 0xfec0
        || (s0 == 0x0064 && segs[1] == 0xff9b && segs[2] == 0x0001)
        || (s0 == 0x0100 && segs[1] == 0 && segs[2] == 0 && segs[3] == 0)
        || s0 == 0x2002
        || (s0 == 0x2001 && segs[1] == 0x0000)
        || (s0 == 0x2001 && segs[1] == 0x0002 && segs[2] == 0x0000)
        || (s0 == 0x2001 && (0x0010..=0x002f).contains(&segs[1]))
        || (s0 == 0x2001 && segs[1] == 0x0db8)
}

fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4),
        IpAddr::V6(v6) => is_blocked_ipv6(v6),
    }
}

/// Validates an http(s) URL for `cloak-web` import, rejecting credentials and all SSRF targets.
pub(crate) fn parse_website_import_url(raw: &str) -> Result<ParsedWebsiteUrl, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Enter a full http:// or https:// website address without spaces.".into());
    }
    let Some((scheme_raw, rest)) = trimmed.split_once("://") else {
        return Err("Enter a full http:// or https:// website address.".into());
    };
    let scheme = scheme_raw.to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "http" => 80u16,
        "https" => 443u16,
        _ => return Err("Use an http or https website address without login details.".into()),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('\\') {
        return Err("Enter a valid http:// or https:// website address.".into());
    }
    if authority.contains('@') {
        return Err("Use an http or https website address without login details.".into());
    }
    let (host_raw, port_raw, bracketed) = if let Some(after_open) = authority.strip_prefix('[') {
        let Some((inside, tail)) = after_open.split_once(']') else {
            return Err("Enter a valid http:// or https:// website address.".into());
        };
        let port = match tail {
            "" => None,
            t if t.starts_with(':') => Some(&t[1..]),
            _ => return Err("Enter a valid http:// or https:// website address.".into()),
        };
        (inside, port, true)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        if h.contains(':') {
            return Err("Enter a valid http:// or https:// website address.".into());
        }
        (h, Some(p), false)
    } else {
        (authority, None, false)
    };
    let port = match port_raw {
        None => default_port,
        Some(p) => match p.parse::<u16>() {
            Ok(n) if n > 0 => n,
            _ => return Err("Website URL contains an invalid port number.".into()),
        },
    };
    let host = host_raw.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return Err("Enter a full http:// or https:// website address.".into());
    }
    let normalized = format!("{scheme}://{rest}");
    if bracketed {
        let Ok(v6) = host.parse::<Ipv6Addr>() else {
            return Err("Website URL contains an invalid IPv6 address.".into());
        };
        if is_blocked_ipv6(v6) {
            return Err(WEBSITE_SSRF_BLOCKED_MSG.into());
        }
        return Ok(ParsedWebsiteUrl {
            normalized,
            host,
            port,
            is_ip_literal: true,
        });
    }
    if host == "localhost"
        || [".localhost", ".local", ".internal", ".home.arpa"]
            .iter()
            .any(|s| host.ends_with(s))
    {
        return Err(WEBSITE_SSRF_BLOCKED_MSG.into());
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_blocked_ip(ip) {
            return Err(WEBSITE_SSRF_BLOCKED_MSG.into());
        }
        return Ok(ParsedWebsiteUrl {
            normalized,
            host,
            port,
            is_ip_literal: true,
        });
    }
    let last_label = host.rsplit('.').next().unwrap_or("");
    let looks_numeric_ip = !last_label.is_empty()
        && (last_label.chars().all(|c| c.is_ascii_digit())
            || last_label.starts_with("0x")
            || last_label.starts_with("0X"));
    if !host.contains('.') || looks_numeric_ip {
        return Err(WEBSITE_SSRF_BLOCKED_MSG.into());
    }
    if host.split('.').any(|label| {
        label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    }) {
        return Err("Website URL contains an invalid hostname.".into());
    }
    Ok(ParsedWebsiteUrl {
        normalized,
        host,
        port,
        is_ip_literal: false,
    })
}

fn check_dns_ssrf_safe(parsed: &ParsedWebsiteUrl) -> Result<(), String> {
    if parsed.is_ip_literal {
        return Ok(());
    }
    let host = parsed.host.clone();
    let port = parsed.port;
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::spawn(move || {
        let res = (host.as_str(), port)
            .to_socket_addrs()
            .map(|iter| iter.collect::<Vec<_>>());
        let _ = tx.send(res);
    });
    if let Ok(Ok(addrs)) = rx.recv_timeout(Duration::from_secs(3))
        && addrs.into_iter().any(|a| is_blocked_ip(a.ip()))
    {
        return Err(WEBSITE_SSRF_BLOCKED_MSG.into());
    }
    Ok(())
}

fn cloak_web_binary_name() -> &'static str {
    if cfg!(windows) {
        "cloak-web.exe"
    } else {
        "cloak-web"
    }
}

fn is_regular_non_symlink(path: &Path) -> bool {
    reject_symlink_path(path).is_ok()
        && fs::symlink_metadata(path).is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
}

/// Locates the `cloak-web` helper binary without following symlinks in bundled/data dirs.
pub(crate) fn find_cloak_web_helper(data_dir: &Path) -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("CLOAK_WEB_HELPER_BIN") {
        let trimmed = explicit.trim();
        if trimmed.is_empty() {
            return None;
        }
        let path = PathBuf::from(trimmed);
        return is_regular_non_symlink(&path).then_some(path);
    }
    let bin = cloak_web_binary_name();
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        for cand in [
            exe_dir.join("web-tools").join(bin),
            exe_dir
                .parent()
                .map(|p| p.join("Resources").join("web-tools").join(bin))
                .unwrap_or_default(),
        ] {
            if !cand.as_os_str().is_empty() && is_regular_non_symlink(&cand) {
                return Some(cand);
            }
        }
    }
    let data_cand = data_dir.join("web-tools").join(bin);
    if is_regular_non_symlink(&data_cand) {
        return Some(data_cand);
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join(bin);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn build_cloak_web_command(helper: &Path, args: &[String]) -> Command {
    #[cfg(target_os = "linux")]
    {
        let caps = cloak_core::probe_linux_sandbox_capabilities();
        if caps.bwrap_path.is_some() && caps.unprivileged_userns_allowed != Some(false) {
            let helper_dir = helper
                .parent()
                .unwrap_or_else(|| Path::new("/"))
                .to_path_buf();
            let mut policy = cloak_core::LinuxSandboxPolicy::local_inference_worker(
                helper_dir.clone(),
                helper_dir,
                None,
            );
            policy.read_only_paths.clear();
            if Path::new("/run/systemd/resolve").is_dir() {
                policy
                    .read_only_paths
                    .push(PathBuf::from("/run/systemd/resolve"));
            }
            if let Ok(cmd) = cloak_core::wrap_command_with_bwrap(&policy, helper, args) {
                return cmd;
            }
        }
    }
    let mut cmd = Command::new(helper);
    cmd.args(args);
    cmd
}

/// Runs `cloak-web` off the UI thread with SSRF checks, bounded output, and cancellation.
pub(crate) fn run_cloak_web_import(
    data_dir: &Path,
    raw_url: &str,
    scope: WebsiteImportScope,
    cancel: Arc<AtomicBool>,
) -> Result<Option<WebsitePreview>, String> {
    let parsed = parse_website_import_url(raw_url)?;
    if cancel.load(Ordering::Acquire) {
        return Ok(None);
    }
    let Some(helper) = find_cloak_web_helper(data_dir) else {
        return Err(WEBSITE_HELPER_MISSING_MSG.into());
    };
    check_dns_ssrf_safe(&parsed)?;
    if cancel.load(Ordering::Acquire) {
        return Ok(None);
    }
    let args = vec![
        "import".to_owned(),
        "--scope".to_owned(),
        scope.cli_arg().to_owned(),
        "--url".to_owned(),
        parsed.normalized.clone(),
    ];
    let mut child = build_cloak_web_command(&helper, &args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                WEBSITE_HELPER_MISSING_MSG.to_owned()
            } else {
                format!("Could not start cloak-web helper: {e}")
            }
        })?;
    let job = cloak_core::ProcessJobObject::attach_pid(child.id()).ok();
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Could not attach stdout pipe to cloak-web.".to_owned())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "Could not attach stderr pipe to cloak-web.".to_owned())?;
    let out_thread = std::thread::spawn(move || -> Result<Vec<u8>, String> {
        let mut buf = Vec::new();
        stdout
            .take((MAX_WEBSITE_STDOUT_BYTES + 1) as u64)
            .read_to_end(&mut buf)
            .map_err(|e| format!("Failed reading cloak-web output: {e}"))?;
        if buf.len() > MAX_WEBSITE_STDOUT_BYTES {
            return Err("Website preview exceeded 16 MB safety limit.".into());
        }
        Ok(buf)
    });
    let err_thread = std::thread::spawn(move || -> String {
        let mut buf = Vec::new();
        let _ = stderr
            .take(MAX_WEBSITE_STDERR_BYTES as u64)
            .read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });
    let deadline = Instant::now() + WEBSITE_IMPORT_TIMEOUT;
    let status = loop {
        if cancel.load(Ordering::Acquire) {
            if let Some(j) = &job {
                j.terminate_all();
            }
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    if let Some(j) = &job {
                        j.terminate_all();
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(
                        "Website capture timed out before finishing. Check the URL and retry."
                            .into(),
                    );
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                if let Some(j) = &job {
                    j.terminate_all();
                }
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Website capture failed while waiting: {e}"));
            }
        }
    };
    if let Some(j) = &job {
        j.disarm();
    }
    let stdout_bytes = out_thread
        .join()
        .map_err(|_| "Website capture reader panicked.".to_owned())??;
    let stderr_text = err_thread.join().unwrap_or_default();
    if !status.success() {
        let last_err = stderr_text
            .lines()
            .map(str::trim)
            .rfind(|l| !l.is_empty() && *l != "READY")
            .unwrap_or("The website could not be read. Check the address and try again.");
        return Err(last_err.to_owned());
    }
    let mut preview: WebsitePreview = serde_json::from_slice(&stdout_bytes)
        .map_err(|_| "The website helper returned an unreadable preview.".to_owned())?;
    preview.pages.retain(|p| !p.text.trim().is_empty());
    if preview.pages.is_empty() {
        let w = preview.warnings.join(" ");
        return Err(if w.is_empty() {
            "No readable pages were found at this address.".into()
        } else {
            w
        });
    }
    for page in &mut preview.pages {
        if page.url.trim().is_empty() {
            page.url = parsed.normalized.clone();
        }
        if page.title.trim().is_empty() {
            page.title = page.url.clone();
        }
    }
    Ok(Some(preview))
}

fn is_safe_website_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn websites_root_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("websites")
}

fn websites_library_path(data_dir: &Path) -> PathBuf {
    websites_root_dir(data_dir).join("library.json")
}

fn websites_pages_root(data_dir: &Path) -> PathBuf {
    websites_root_dir(data_dir).join("pages")
}

fn websites_rag_db_path(data_dir: &Path) -> PathBuf {
    websites_root_dir(data_dir).join("index.sqlite3")
}

/// Strictly side-effect-free, symlink-safe loader for persisted offline website snapshots.
pub(crate) fn load_saved_websites_readonly(
    data_dir: &Path,
) -> (Vec<SavedWebsiteRecord>, Option<String>) {
    let legacy_db = data_dir.join("websites.sqlite3");
    let legacy_note = if reject_symlink_path(&legacy_db).is_ok()
        && fs::symlink_metadata(&legacy_db)
            .is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
    {
        Some(
            "Legacy websites.sqlite3 detected on disk (left untouched). \
             GPUI snapshots persist to websites/library.json and websites/pages/."
                .to_owned(),
        )
    } else {
        None
    };
    let lib_path = websites_library_path(data_dir);
    let raw = match read_bounded_regular_file_if_present(
        &lib_path,
        MAX_WEBSITE_LIBRARY_BYTES,
        "websites library",
    ) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return (Vec::new(), legacy_note),
        Err(err) => {
            return (
                Vec::new(),
                Some(format!("Could not read saved websites library: {err}")),
            );
        }
    };
    match serde_json::from_slice::<Vec<SavedWebsiteRecord>>(&raw) {
        Ok(mut records) => {
            records.retain(|r| is_safe_website_id(&r.id));
            records.sort_by(|a, b| b.saved_at.cmp(&a.saved_at).then_with(|| a.id.cmp(&b.id)));
            (records, legacy_note)
        }
        Err(err) => (
            Vec::new(),
            Some(format!(
                "Saved websites library JSON is unreadable ({err}); left untouched on disk."
            )),
        ),
    }
}

/// Persists a confirmed preview to owner-only disk files and indexes via `LocalFolderRagIndex`.
pub(crate) fn save_website_snapshot(
    data_dir: &Path,
    source_url: &str,
    preview: &WebsitePreview,
) -> Result<(SavedWebsiteRecord, Vec<SavedWebsiteRecord>), String> {
    let first = preview
        .pages
        .first()
        .ok_or_else(|| "There are no pages to save.".to_owned())?;
    let root_dir = websites_root_dir(data_dir);
    let pages_root = websites_pages_root(data_dir);
    let lib_path = websites_library_path(data_dir);
    let rag_db = websites_rag_db_path(data_dir);
    reject_symlink_path(&root_dir).map_err(|e| e.to_string())?;
    reject_symlink_path(&pages_root).map_err(|e| e.to_string())?;
    reject_symlink_path(&lib_path).map_err(|e| e.to_string())?;
    reject_symlink_path(&rag_db).map_err(|e| e.to_string())?;

    let id = Uuid::new_v4().to_string();
    let site_dir = pages_root.join(&id);
    reject_symlink_path(&site_dir).map_err(|e| e.to_string())?;
    make_owner_only_dir(&root_dir).map_err(|e| format!("create websites dir: {e}"))?;
    make_owner_only_dir(&pages_root).map_err(|e| format!("create websites pages dir: {e}"))?;
    make_owner_only_dir(&site_dir).map_err(|e| format!("create snapshot dir: {e}"))?;

    let pages_json = serde_json::to_vec_pretty(&preview.pages)
        .map_err(|e| format!("serialize website pages: {e}"))?;
    write_owner_only_atomically(&site_dir.join("pages.json"), &pages_json)
        .map_err(|e| format!("write website pages.json: {e}"))?;

    let md_dir = site_dir.join("md");
    make_owner_only_dir(&md_dir).map_err(|e| format!("create snapshot markdown dir: {e}"))?;
    for (ix, page) in preview.pages.iter().enumerate() {
        let md_path = md_dir.join(format!("page-{:03}.md", ix + 1));
        let md = format!(
            "# {}\n\nSource: {}\n\n{}\n",
            page.title.trim(),
            page.url.trim(),
            page.text.trim()
        );
        write_owner_only_atomically(&md_path, md.as_bytes())
            .map_err(|e| format!("write snapshot markdown: {e}"))?;
    }

    let (indexed, rag_folder_id, index_error) = match LocalFolderRagIndex::open(&rag_db)
        .and_then(|mut idx| idx.add_and_index_folder(&md_dir))
    {
        Ok(summary) if summary.file_count > 0 && summary.chunk_count > 0 => {
            (true, Some(summary.id), None)
        }
        Ok(_) => (
            false,
            None,
            Some("RAG index produced 0 searchable chunks for captured pages.".into()),
        ),
        Err(err) => (false, None, Some(err.to_string())),
    };

    let record = SavedWebsiteRecord {
        id,
        url: if first.url.trim().is_empty() {
            source_url.trim().to_owned()
        } else {
            first.url.trim().to_owned()
        },
        title: if first.title.trim().is_empty() {
            source_url.trim().to_owned()
        } else {
            first.title.trim().to_owned()
        },
        page_count: preview.pages.len(),
        saved_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        indexed,
        rag_folder_id,
        index_error,
    };

    let updated = match with_file_lock(&lib_path, || -> std::io::Result<Vec<SavedWebsiteRecord>> {
        let mut records = match read_bounded_regular_file_if_present(
            &lib_path,
            MAX_WEBSITE_LIBRARY_BYTES,
            "websites library",
        )? {
            Some(bytes) => serde_json::from_slice::<Vec<SavedWebsiteRecord>>(&bytes)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?,
            None => Vec::new(),
        };
        records.retain(|r| r.id != record.id && is_safe_website_id(&r.id));
        records.insert(0, record.clone());
        let encoded = serde_json::to_vec_pretty(&records)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        write_owner_only_atomically(&lib_path, &encoded)?;
        Ok(records)
    }) {
        Ok(records) => records,
        Err(e) => {
            if let Some(fid) = record.rag_folder_id.as_deref()
                && let Ok(mut idx) = LocalFolderRagIndex::open(&rag_db)
            {
                let _ = idx.remove_folder(fid);
            }
            let _ = fs::remove_dir_all(&site_dir);
            return Err(format!("persist websites library: {e}"));
        }
    };

    Ok((record, updated))
}

/// Reopens persisted pages for a saved website snapshot (read-only, symlink-safe).
pub(crate) fn read_saved_website_pages(
    data_dir: &Path,
    id: &str,
) -> Result<Vec<WebsitePage>, String> {
    if !is_safe_website_id(id) {
        return Err("Invalid website snapshot identifier.".into());
    }
    let pages_path = websites_pages_root(data_dir).join(id).join("pages.json");
    let Some(bytes) =
        read_bounded_regular_file_if_present(&pages_path, MAX_WEBSITE_PAGES_BYTES, "website pages")
            .map_err(|e| e.to_string())?
    else {
        return Err("Saved website snapshot pages were not found on disk.".into());
    };
    let pages: Vec<WebsitePage> =
        serde_json::from_slice(&bytes).map_err(|e| format!("Invalid saved pages JSON: {e}"))?;
    if pages.is_empty() {
        return Err("Saved website snapshot contains no readable pages.".into());
    }
    Ok(pages)
}

fn parse_website_page_ix(relative_path: &str) -> usize {
    Path::new(relative_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|stem| stem.strip_prefix("page-"))
        .and_then(|num| num.parse::<usize>().ok())
        .map(|n| n.saturating_sub(1))
        .unwrap_or(0)
}

/// Strictly side-effect-free offline search across indexed saved websites (`websites/index.sqlite3`).
pub(crate) fn search_saved_websites_offline(
    data_dir: &Path,
    records: &[SavedWebsiteRecord],
    query: &str,
) -> Result<Vec<WebsiteSearchHit>, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let rag_db = websites_rag_db_path(data_dir);
    reject_symlink_path(&rag_db).map_err(|e| e.to_string())?;
    match fs::symlink_metadata(&rag_db) {
        Ok(meta) if !meta.file_type().is_symlink() && meta.is_file() => {}
        Ok(_) => return Err("Website search index path is not a regular file.".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("inspect website search index: {e}")),
    }
    let by_folder_id: BTreeMap<&str, &SavedWebsiteRecord> = records
        .iter()
        .filter_map(|r| r.rag_folder_id.as_deref().map(|fid| (fid, r)))
        .collect();
    let idx = LocalFolderRagIndex::open(&rag_db)
        .map_err(|e| format!("open website search index: {e}"))?;
    let hits = idx
        .scoped_search(None, trimmed, 40)
        .map_err(|e| format!("search website index: {e}"))?;
    let mut out = Vec::new();
    for hit in hits {
        if !hit.relative_path.to_ascii_lowercase().ends_with(".md") {
            continue;
        }
        let Some(rec) = by_folder_id.get(hit.folder_id.as_str()) else {
            continue;
        };
        out.push(WebsiteSearchHit {
            record_id: rec.id.clone(),
            site_title: rec.title.clone(),
            site_url: rec.url.clone(),
            page_ix: parse_website_page_ix(&hit.relative_path),
            citation: hit.citation,
            snippet: hit.snippet,
        });
    }
    Ok(out)
}

/// Deletes a persisted website snapshot cleanly: removes its local RAG index entry AND page
/// files FIRST (propagating real SQLite/I/O failures), and ONLY removes the library record once
/// both succeed so partial failures remain visible and retriable.
pub(crate) fn remove_saved_website(
    data_dir: &Path,
    id: &str,
) -> Result<Vec<SavedWebsiteRecord>, String> {
    if !is_safe_website_id(id) {
        return Err("Invalid website snapshot identifier.".into());
    }
    let lib_path = websites_library_path(data_dir);
    let site_dir = websites_pages_root(data_dir).join(id);
    let rag_db = websites_rag_db_path(data_dir);
    reject_symlink_path(&lib_path).map_err(|e| e.to_string())?;
    reject_symlink_path(&site_dir).map_err(|e| e.to_string())?;
    reject_symlink_path(&rag_db).map_err(|e| e.to_string())?;

    let existing_records = match read_bounded_regular_file_if_present(
        &lib_path,
        MAX_WEBSITE_LIBRARY_BYTES,
        "websites library",
    )
    .map_err(|e| format!("read websites library: {e}"))?
    {
        Some(bytes) => serde_json::from_slice::<Vec<SavedWebsiteRecord>>(&bytes)
            .map_err(|e| format!("parse websites library: {e}"))?,
        None => Vec::new(),
    };
    let removed_rag_id = existing_records
        .iter()
        .find(|r| r.id == id)
        .and_then(|r| r.rag_folder_id.clone());

    if let Some(fid) = removed_rag_id.as_deref() {
        match fs::symlink_metadata(&rag_db) {
            Ok(meta) if !meta.file_type().is_symlink() && meta.is_file() => {
                let mut idx = LocalFolderRagIndex::open(&rag_db)
                    .map_err(|e| format!("open website search index for cleanup: {e}"))?;
                idx.remove_folder(fid)
                    .map_err(|e| format!("remove indexed website entries ({fid}): {e}"))?;
            }
            Ok(_) => {
                return Err(
                    "Website search index path is not a regular file; refused cleanup.".into(),
                );
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(format!("inspect website search index before removal: {e}"));
            }
        }
    }

    match fs::symlink_metadata(&site_dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err("Website snapshot directory is a symlink; refused deletion.".into());
        }
        Ok(meta) if meta.is_dir() => {
            fs::remove_dir_all(&site_dir)
                .map_err(|e| format!("remove saved website pages ({}): {e}", site_dir.display()))?;
        }
        Ok(_) => {
            fs::remove_file(&site_dir)
                .map_err(|e| format!("remove saved website entry ({}): {e}", site_dir.display()))?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(format!("inspect saved website pages before removal: {e}"));
        }
    }

    with_file_lock(&lib_path, || -> std::io::Result<Vec<SavedWebsiteRecord>> {
        let mut records = match read_bounded_regular_file_if_present(
            &lib_path,
            MAX_WEBSITE_LIBRARY_BYTES,
            "websites library",
        )? {
            Some(bytes) => serde_json::from_slice::<Vec<SavedWebsiteRecord>>(&bytes)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?,
            None => Vec::new(),
        };
        records.retain(|r| r.id != id && is_safe_website_id(&r.id));
        let encoded = serde_json::to_vec_pretty(&records)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        write_owner_only_atomically(&lib_path, &encoded)?;
        Ok(records)
    })
    .map_err(|e| format!("update websites library: {e}"))
}

/// Computes a real Privacy-Shield-scrubbed JSONL preview across actual local workspace turns.
pub(crate) fn build_scrubbed_recipe_preview(
    format: &'static str,
    threads: &[Arc<ConversationThread>],
) -> RecipePreviewResult {
    let mut thread_count = 0usize;
    let mut raw_turn_count = 0usize;
    let mut secrets_redacted = 0usize;
    let mut seen = BTreeSet::new();
    let mut lines = Vec::new();
    let mut deduped_count = 0usize;

    let mut push_record = |val: serde_json::Value| {
        if let Ok(line) = serde_json::to_string(&val) {
            if seen.insert(line.clone()) {
                lines.push(line);
            } else {
                deduped_count += 1;
            }
        }
    };

    for thread in threads {
        let mut scrubbed_msgs: Vec<(String, String)> = Vec::new();
        for msg in thread.messages.iter() {
            if msg.streaming {
                continue;
            }
            let trimmed = msg.content.trim();
            if trimmed.is_empty() {
                continue;
            }
            let (scrubbed, count) = PrivacyShield::scrub_secrets(trimmed);
            secrets_redacted += count;
            scrubbed_msgs.push((msg.role.to_ascii_lowercase(), scrubbed));
        }
        if scrubbed_msgs.is_empty() {
            continue;
        }
        thread_count += 1;
        raw_turn_count += scrubbed_msgs.len();

        let mut pending_system: Option<String> = None;
        let mut ix = 0usize;
        while ix < scrubbed_msgs.len() {
            let (role, content) = &scrubbed_msgs[ix];
            if role == "system" {
                pending_system = Some(match pending_system.take() {
                    Some(prev) => format!("{prev}\n{content}"),
                    None => content.clone(),
                });
                ix += 1;
                continue;
            }
            if role == "user" {
                let next_asst = scrubbed_msgs
                    .get(ix + 1)
                    .filter(|(r, _)| r == "assistant")
                    .map(|(_, c)| c.as_str());
                let sys = pending_system.take();
                let record = match format {
                    "ShareGPT JSONL" => {
                        let mut convs = Vec::new();
                        if let Some(s) = sys {
                            convs.push(serde_json::json!({ "from": "system", "value": s }));
                        }
                        convs.push(serde_json::json!({ "from": "human", "value": content }));
                        if let Some(reply) = next_asst {
                            convs.push(serde_json::json!({ "from": "gpt", "value": reply }));
                        }
                        serde_json::json!({ "conversations": convs })
                    }
                    "DPO JSONL" => {
                        let prompt = match sys {
                            Some(s) => format!("[System]\n{s}\n\n{content}"),
                            None => content.clone(),
                        };
                        serde_json::json!({
                            "prompt": prompt,
                            "chosen": next_asst.unwrap_or(""),
                            "rejected": ""
                        })
                    }
                    "GRPO JSONL" => {
                        let prompt = match sys {
                            Some(s) => format!("[System]\n{s}\n\n{content}"),
                            None => content.clone(),
                        };
                        serde_json::json!({
                            "prompt": prompt,
                            "reference_answer": next_asst.unwrap_or("")
                        })
                    }
                    _ => {
                        let mut msgs = Vec::new();
                        if let Some(s) = sys {
                            msgs.push(serde_json::json!({ "role": "system", "content": s }));
                        }
                        msgs.push(serde_json::json!({ "role": "user", "content": content }));
                        if let Some(reply) = next_asst {
                            msgs.push(serde_json::json!({ "role": "assistant", "content": reply }));
                        }
                        serde_json::json!({ "messages": msgs })
                    }
                };
                push_record(record);
                ix += if next_asst.is_some() { 2 } else { 1 };
            } else {
                // Non-user standalone message (e.g. unpaired assistant): include in chat formats,
                // skip in DPO/GRPO which require an explicit user prompt.
                let sys = pending_system.take();
                match format {
                    "ShareGPT JSONL" => {
                        let from = if role == "assistant" {
                            "gpt"
                        } else {
                            role.as_str()
                        };
                        let mut convs = Vec::new();
                        if let Some(s) = sys {
                            convs.push(serde_json::json!({ "from": "system", "value": s }));
                        }
                        convs.push(serde_json::json!({ "from": from, "value": content }));
                        push_record(serde_json::json!({ "conversations": convs }));
                    }
                    "DPO JSONL" | "GRPO JSONL" => {}
                    _ => {
                        let mut msgs = Vec::new();
                        if let Some(s) = sys {
                            msgs.push(serde_json::json!({ "role": "system", "content": s }));
                        }
                        msgs.push(serde_json::json!({ "role": role, "content": content }));
                        push_record(serde_json::json!({ "messages": msgs }));
                    }
                }
                ix += 1;
            }
        }
        if let Some(sys) = pending_system {
            match format {
                "ShareGPT JSONL" => {
                    push_record(
                        serde_json::json!({ "conversations": [{ "from": "system", "value": sys }] }),
                    );
                }
                "DPO JSONL" | "GRPO JSONL" => {}
                _ => {
                    push_record(
                        serde_json::json!({ "messages": [{ "role": "system", "content": sys }] }),
                    );
                }
            }
        }
    }

    let full_jsonl = lines.join("\n");
    let output_bytes = full_jsonl.len();
    let approx_tokens = if output_bytes == 0 {
        0
    } else {
        output_bytes.div_ceil(4)
    };
    const MAX_PREVIEW_LINES: usize = 12;
    const MAX_PREVIEW_CHARS: usize = 3_600;
    let mut excerpt_lines = Vec::new();
    let mut used_chars = 0usize;
    let mut truncated_preview = false;
    for (i, line) in lines.iter().enumerate() {
        if i >= MAX_PREVIEW_LINES {
            truncated_preview = true;
            break;
        }
        let lc = line.chars().count();
        if !excerpt_lines.is_empty() && used_chars + lc > MAX_PREVIEW_CHARS {
            truncated_preview = true;
            break;
        }
        used_chars += lc + 1;
        excerpt_lines.push(line.clone());
    }

    RecipePreviewResult {
        format,
        thread_count,
        raw_turn_count,
        included_record_count: lines.len(),
        deduped_count,
        secrets_redacted,
        output_bytes,
        approx_tokens,
        full_jsonl,
        preview_excerpt: excerpt_lines.join("\n"),
        truncated_preview,
    }
}

fn runtime_kind_label(kind: NotebookRuntimeKind) -> &'static str {
    match kind {
        NotebookRuntimeKind::LocalPython => "Local Python",
        NotebookRuntimeKind::SealedVm => "Sealed VM",
        NotebookRuntimeKind::Wasm => "WASM",
    }
}

fn apply_notebook_snapshot(
    state: &mut crate::spheres::local::state::LocalUiState,
    snap: NotebookLibrarySnapshot,
    select_doc_id: Option<String>,
    cx: &mut App,
) {
    let target_id = select_doc_id.or_else(|| {
        state
            .notebook_selected_doc_id
            .as_ref()
            .filter(|id| snap.notebooks.iter().any(|d| d.document_id == **id))
            .cloned()
    });
    state.notebook_selected_revision = target_id
        .as_deref()
        .and_then(|id| snap.notebooks.iter().find(|d| d.document_id == id))
        .map_or(0, |d| d.local_document_revision);
    state.notebook_selected_doc_id = target_id;
    state.notebook_library_snapshot = Some(snap);
    state.rebuild_notebook_diff(cx);
}

pub(crate) fn import_local_notebook_file(
    data_dir: &Path,
    path: &Path,
) -> Result<(NotebookLibrarySnapshot, NotebookDocument), String> {
    if !path.is_absolute() {
        return Err("Enter an absolute local path to a .ipynb or .py file.".into());
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if ext != "ipynb" && ext != "py" {
        return Err("Only .ipynb and .py files can be imported as local notebooks.".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        if fs::symlink_metadata(path).is_ok_and(|m| m.file_attributes() & 0x400 != 0) {
            return Err("Reparse points are refused for notebook import.".into());
        }
    }
    let Some(bytes) =
        read_bounded_regular_file_if_present(path, MAX_NOTEBOOK_IMPORT_BYTES, "notebook import")
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    "Symbolic links and parent traversal paths are refused for notebook import."
                        .to_owned()
                } else {
                    format!("Could not read notebook file: {e}")
                }
            })?
    else {
        return Err(format!("File not found ({}).", path.display()));
    };
    if bytes.is_empty() {
        return Err("Notebook import file must be non-empty and under 4 MB.".into());
    }
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Imported Notebook");
    let mut svc = NotebookService::open_live(data_dir).map_err(|e| e.to_string())?;
    let doc = if ext == "ipynb" {
        svc.import_ipynb(title, &bytes)
    } else {
        svc.import_python_script(title, &bytes)
    }
    .map_err(|e| e.to_string())?;
    Ok((svc.snapshot(), doc))
}

fn is_executable_file(path: &Path, reject_symlinks: bool) -> bool {
    if reject_symlinks && reject_symlink_path(path).is_err() {
        return false;
    }
    let meta = if reject_symlinks {
        fs::symlink_metadata(path)
    } else {
        fs::metadata(path)
    };
    let Ok(m) = meta else {
        return false;
    };
    if (reject_symlinks && m.file_type().is_symlink()) || !m.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        (m.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_local_executable_on_path(bin_names: &[&str], data_dir: &Path) -> Option<PathBuf> {
    let pack_dirs = [
        data_dir.join("packs").join("notebooks").join("bin"),
        data_dir.join("packs").join("notebooks"),
        data_dir.join("runtime").join("notebooks").join("bin"),
    ];
    for dir in &pack_dirs {
        for name in bin_names {
            let cand = dir.join(name);
            if is_executable_file(&cand, true) {
                return Some(cand);
            }
        }
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in bin_names {
            let cand = dir.join(name);
            if is_executable_file(&cand, false) {
                return Some(cand);
            }
        }
    }
    None
}

fn configured_marimo_loopback_port() -> u16 {
    std::env::var("CLOAK_MARIMO_LOOPBACK_PORT")
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|&p| p > 0)
        .unwrap_or(DEFAULT_MARIMO_LOOPBACK_PORT)
}

fn probe_loopback_marimo_ready(port: u16) -> bool {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(120)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(120)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(120)));
    let req = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    if stream.write_all(req.as_bytes()).is_err() || stream.flush().is_err() {
        return false;
    }
    let mut buf = [0u8; 64];
    let Ok(n) = stream.read(&mut buf) else {
        return false;
    };
    let line = std::str::from_utf8(&buf[..n])
        .unwrap_or("")
        .lines()
        .next()
        .unwrap_or("");
    let mut parts = line.split_whitespace();
    let Some(proto) = parts.next() else {
        return false;
    };
    if !proto.starts_with("HTTP/1.") {
        return false;
    }
    parts
        .next()
        .and_then(|code| code.parse::<u16>().ok())
        .is_some_and(|code| (200..400).contains(&code))
}

fn has_non_symlink_pack(path: &Path) -> bool {
    reject_symlink_path(path).is_ok()
        && fs::symlink_metadata(path).is_ok_and(|m| !m.file_type().is_symlink())
}

/// Checks real trust policy, runtime pack / binary presence, disk source integrity, and live
/// 127.0.0.1 HTTP 2xx/3xx readiness before allowing an external browser launch.
pub(crate) fn check_notebook_external_launch_readiness(
    data_dir: &Path,
    doc: &NotebookDocument,
    security_profile: SecurityProfile,
    offline_enforced: bool,
) -> Result<String, String> {
    if doc.trust_state == NotebookTrustLevel::SourceOnly {
        return Err(format!(
            "'{}' is in SourceOnly read-only preview. Approve a runtime ({}) above before \
             opening an external browser session.",
            doc.title,
            runtime_kind_label(doc.runtime_kind)
        ));
    }
    if !trust_allows_runtime(doc.trust_state, doc.runtime_kind) {
        return Err(format!(
            "Notebook trust level ({:?}) does not allow runtime {}.",
            doc.trust_state,
            runtime_kind_label(doc.runtime_kind)
        ));
    }
    doc.network_policy
        .validate_for_profile(security_profile, offline_enforced)
        .map_err(|e| e.to_string())?;
    let svc = NotebookService::open_live(data_dir)
        .map_err(|e| format!("Could not verify saved notebook library on disk: {e}"))?;
    let live_doc = svc.get(&doc.document_id).map_err(|_| {
        format!(
            "Saved notebook '{}' no longer exists on disk. Reload the notebook library.",
            doc.title
        )
    })?;
    if !is_regular_non_symlink(&live_doc.source_path) {
        return Err(format!(
            "Notebook source file is missing or not a regular file ({}).",
            live_doc.source_path.display()
        ));
    }
    let port = configured_marimo_loopback_port();
    match doc.runtime_kind {
        NotebookRuntimeKind::SealedVm => {
            let pack = data_dir.join("packs").join("notebooks").join("sealed-vm");
            if !has_non_symlink_pack(&pack) {
                return Err(
                    "Sealed VM notebook runtime pack is not installed on disk. Install the \
                     offline Sealed Notebook pack before opening in an external browser."
                        .into(),
                );
            }
        }
        NotebookRuntimeKind::Wasm => {
            let wasm_bundle = data_dir.join("packs").join("notebooks").join("wasm");
            if !has_non_symlink_pack(&wasm_bundle) {
                return Err(
                    "Offline marimo WASM viewer pack is not installed on disk. Install the \
                     WASM Notebook pack before opening in an external browser."
                        .into(),
                );
            }
        }
        NotebookRuntimeKind::LocalPython => {
            let marimo_bins: &[&str] = if cfg!(windows) {
                &["marimo.exe", "marimo.cmd"]
            } else {
                &["marimo"]
            };
            let python_bins: &[&str] = if cfg!(windows) {
                &["python.exe", "python3.exe", "uv.exe"]
            } else {
                &["python3", "uv"]
            };
            let marimo_bin = find_local_executable_on_path(marimo_bins, data_dir);
            let python_bin = find_local_executable_on_path(python_bins, data_dir);
            if marimo_bin.is_none() {
                let py_note = if python_bin.is_some() {
                    "Local Python is present, but marimo is not installed"
                } else {
                    "Neither Python 3.12 nor marimo 0.26.1 runtime pack is installed"
                };
                return Err(format!(
                    "External browser not opened: {py_note}. Install marimo {PINNED_MARIMO_VERSION} \
                     (or Cloak's Notebook Runtime Pack) and start a loopback session on 127.0.0.1:{port}."
                ));
            }
            if !probe_loopback_marimo_ready(port) {
                let bin_disp = marimo_bin
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "marimo".into());
                return Err(format!(
                    "Found local marimo ({bin_disp}), but no healthy loopback session is listening \
                     on http://127.0.0.1:{port}. Start a local loopback marimo server for '{}' first.",
                    doc.title
                ));
            }
            return Ok(format!("http://127.0.0.1:{port}/"));
        }
    }
    if probe_loopback_marimo_ready(port) {
        Ok(format!("http://127.0.0.1:{port}/"))
    } else {
        Err(format!(
            "No healthy loopback marimo session is listening on http://127.0.0.1:{port}. \
             Start a loopback session for '{}' before opening in an external browser.",
            doc.title
        ))
    }
}
