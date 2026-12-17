//! `Local -> Files & Search` (SQLite FTS5 RAG) and `Local -> Media` renderers with
//! symlink-safe folder inspection, pre-use citation/SHA-256 freshness verification,
//! per-lane generation tokens, and window-close / lock cleanup.

use crate::spheres::local::break_ui::{media_items_for_mode, rag_hits_for_mode};
use crate::spheres::local::content_tools::{
    ClampedPreviewCard, ClickCb, bordered_alert_card, read_input_raw,
    reject_windows_reparse_points, ws_cb,
};
use crate::spheres::local::registry::{
    LocalPage, RowActions, local_boundary_pill, local_page_shell, render_virtual_or_empty,
    vrow_line,
};
use crate::spheres::local::state::local_ui_entity;
use crate::workspace::WorkspaceWindow;
use cloak_core::credentials::WalletSigningKey as SecretBuf;
use cloak_core::library_archive::{Collection, open_archive_bytes, save_archive};
use cloak_core::rag::media::{MediaCollection, digest as media_sha256_digest};
use cloak_core::rag::{LocalFolderRagIndex, RagError, RagFolderSummary, verify_passage};
use cloak_core::storage::{read_bounded_regular_file_if_present, reject_symlink_path};
use cloak_desktop_service::domains::workspace_agent::project_commit::ProjectRoot;
use cloak_desktop_service::{DesktopService, ProjectGrant};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, PrivacyBadgeTone, banner, btn, capped_input, compact_label,
    end_truncate, ensure_global_window_eviction_with, format_bytes, human_plural, metrics_rows,
    middle_truncate, page_header, pick, quiet_value, row_sub, row_wrap, section_card, v_btn,
    v_ghost, v_primary, window_mount_hook,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const MAX_BROWSE_PASSAGES: usize = 200;
const MAX_SEARCH_HITS: usize = 80;
const MAX_MEDIA_DIGEST_FILES: usize = 256;

type ReadyQueryHandle = (
    String,
    String,
    PathBuf,
    String,
    Arc<Mutex<LocalFolderRagIndex>>,
);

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

#[derive(Default)]
struct CancelLane {
    gen_id: u64,
    cancel: Option<Arc<AtomicBool>>,
}

impl CancelLane {
    fn cancel(&mut self) {
        if let Some(f) = self.cancel.take() {
            f.store(false, Ordering::Release);
        }
        self.gen_id = self.gen_id.saturating_add(1);
    }

    fn begin(&mut self) -> (u64, Arc<AtomicBool>) {
        self.cancel();
        let f = Arc::new(AtomicBool::new(true));
        self.cancel = Some(Arc::clone(&f));
        (self.gen_id, f)
    }
}

impl Drop for CancelLane {
    fn drop(&mut self) {
        if let Some(f) = self.cancel.take() {
            f.store(false, Ordering::Release);
        }
    }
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

struct ArchivePrompt {
    pass: Entity<InputState>,
    confirm: Option<Entity<InputState>>,
    _subscriptions: Vec<Subscription>,
}

impl ArchivePrompt {
    fn problem(&self, cx: &App) -> Option<&'static str> {
        let pass = self.pass.read(cx).value();
        if pass.trim().is_empty() {
            return Some("Enter the archive passphrase.");
        }
        if let Some(confirm) = &self.confirm {
            if pass.chars().count() < 12 {
                return Some("Use at least 12 characters.");
            }
            if confirm.read(cx).value() != pass {
                return Some("Enter the same passphrase in both fields.");
            }
        }
        None
    }
}

enum ArchiveAction {
    Export(ProjectGrant, String, Arc<Mutex<LocalFolderRagIndex>>),
    Restore(PathBuf),
}

impl ArchiveAction {
    fn run(
        self,
        file: PathBuf,
        pass: SecretBuf,
        service: DesktopService,
        generation: u64,
        active: Arc<AtomicBool>,
    ) -> Result<String, String> {
        let check = || {
            if !active.load(Ordering::Acquire)
                || !service
                    .snapshot()
                    .is_ok_and(|s| !s.locked && s.service_generation == generation)
            {
                return Err("Library operation cancelled because the session changed.".to_owned());
            }
            Ok(())
        };
        check()?;
        reject_symlink_path(&file).map_err(|e| e.to_string())?;
        reject_windows_reparse_points(&file, "Choose a regular archive file.")?;
        match self {
            Self::Export(grant, folder_id, index) => {
                let root = ProjectRoot::open_verified(
                    grant.root_path.clone(),
                    &grant.dir_identity,
                    true,
                    Default::default(),
                )?;
                let check_grant = || {
                    check()?;
                    root.root()?;
                    if !service.workspace_agent_snapshot().grants.contains(&grant) {
                        return Err(
                            "Folder access changed. Choose an approved folder again.".to_owned()
                        );
                    }
                    Ok(())
                };
                let collection = {
                    let mut db = index
                        .lock()
                        .map_err(|_| "The Library index is unavailable.")?;
                    check_grant()?;
                    Collection::from_folder(&mut db, &folder_id)?
                };
                let bytes = collection.seal(&pass)?;
                check_grant()?;
                save_archive(&file, &bytes)?;
                Ok(format!("Exported encrypted folder to {}.", file.display()))
            }
            Self::Restore(parent) => {
                let bytes =
                    read_bounded_regular_file_if_present(&file, 128 << 20, "Library archive")
                        .map_err(|e| e.to_string())?
                        .ok_or("The selected archive is no longer available.")?;
                let opened = open_archive_bytes(&bytes, &pass)?;
                let collection = opened.collection.filter(|_| opened.version == 1).ok_or(
                    "Choose a folder archive. Full profile backups cannot be restored here.",
                )?;
                let parent = inspect_approved_folder_safe(&parent)?;
                check()?;
                let restored = collection.restore(&parent)?;
                Ok(format!(
                    "Restored to {}. Approve this folder in Memory & Projects to search it.",
                    restored.display()
                ))
            }
        }
    }
}

#[derive(Default)]
struct LibraryRagState {
    _subs: Vec<Subscription>,
    obs_mask: u8,
    scan_gen: u64,
    search: CancelLane,
    verify: CancelLane,
    renewal: CancelLane,
    archive: CancelLane,
    archive_prompt: Option<ArchivePrompt>,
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

impl LibraryRagState {
    fn cancel_archive(&mut self) {
        self.archive.cancel();
        self.archive_prompt = None;
    }

    fn cancel_all(&mut self, clear_cached: bool) {
        self.scan_gen = self.scan_gen.saturating_add(1);
        self.search.cancel();
        self.verify.cancel();
        self.renewal.cancel();
        self.cancel_archive();
        self.folders.clear();
        self.searching = false;
        self.renewal_running = false;
        self.live_hits.clear();
        self.freshness_error = None;
        self.verified_excerpt = None;
        if clear_cached {
            self.last_grants_sig.clear();
            self.last_query = None;
        }
    }

    fn ready_query_handles(&self) -> Vec<ReadyQueryHandle> {
        self.folders
            .iter()
            .filter_map(|(gid, h)| match h {
                FolderIndexHandle::Ready {
                    grant_name,
                    folder_root,
                    summary,
                    index,
                    ..
                } => Some((
                    gid.clone(),
                    grant_name.clone(),
                    folder_root.clone(),
                    summary.id.clone(),
                    Arc::clone(index),
                )),
                _ => None,
            })
            .collect()
    }
}

cloak_ui_kit::impl_window_store_global!(LibraryRagGlobal, Entity<LibraryRagState>);

fn library_rag_entity(window_id: &str, cx: &mut App) -> Entity<LibraryRagState> {
    if let Some(e) = cx
        .try_global::<LibraryRagGlobal>()
        .and_then(|g| g.inner.windows.get(window_id))
        .cloned()
    {
        return e;
    }
    let created = cx.new(|_| LibraryRagState::default());
    cx.default_global::<LibraryRagGlobal>()
        .inner
        .windows
        .insert(window_id.to_owned(), created.clone());
    created
}

fn bind_library_rag_window_close(window_id: &str, window: &mut Window, cx: &mut App) {
    ensure_global_window_eviction_with::<Entity<LibraryRagState>, LibraryRagGlobal>(
        window_id,
        window,
        cx,
        |ent, cx| ent.update(cx, |st, _| st.cancel_all(true)),
    );
}

fn sub_input_notify(
    inp: Option<Entity<InputState>>,
    cx: &mut Context<WorkspaceWindow>,
) -> Option<Subscription> {
    inp.map(|e| {
        cx.subscribe(&e, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        })
    })
}

pub(super) fn ensure_library_rag_observers(
    ws: &WorkspaceWindow,
    cx: &mut Context<WorkspaceWindow>,
) {
    let rag_ent = library_rag_entity(&ws.window_id, cx);
    let mask = rag_ent.read(cx).obs_mask;
    if mask == 0b111 {
        return;
    }
    let (mut new_subs, mut added) = (Vec::new(), 0u8);
    if mask & 1 == 0 {
        added |= 1;
        let local = local_ui_entity(&ws.window_id, cx);
        new_subs.push(cx.observe(&local, |this, ui, cx| {
            if this.is_any_break_ui_active(cx) || ui.read(cx).active_page != LocalPage::Library {
                library_rag_entity(&this.window_id, cx).update(cx, |st, _| st.cancel_archive());
            }
        }));
        new_subs.push(cx.observe(&ws.session, |this, session, cx| {
            let live = session.read(cx).clone();
            let rag = library_rag_entity(&this.window_id, cx);
            let prev_gen = rag.read(cx).last_service_gen;
            if live.locked || (prev_gen != 0 && prev_gen != live.service_generation) {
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
        }));
    }
    if mask & 0b110 != 0b110 {
        let (rag_inp, web_inp) = {
            let ui = local_ui_entity(&ws.window_id, cx).read(cx);
            (ui.rag_filter_input.clone(), ui.website_search_input.clone())
        };
        for (bit, inp) in [(2u8, rag_inp), (4u8, web_inp)] {
            if mask & bit == 0
                && let Some(s) = sub_input_notify(inp, cx)
            {
                added |= bit;
                new_subs.push(s);
            }
        }
    }
    if added != 0 {
        rag_ent.update(cx, |st, _| {
            st.obs_mask |= added;
            st._subs.extend(new_subs);
        });
    }
}

fn check_regular_dir(path: &Path, unavail_lbl: &str) -> Result<(), String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|_| format!("{unavail_lbl} is unavailable ({}).", path.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "{unavail_lbl} is a symbolic link or not a regular directory."
        ));
    }
    Ok(())
}

/// Validates that an approved folder exists, is a regular directory, and has no symlink/reparse components.
pub(crate) fn inspect_approved_folder_safe(root: &Path) -> Result<PathBuf, String> {
    if !root.is_absolute() {
        return Err("Approved folder path must be an absolute directory path.".into());
    }
    reject_symlink_path(root).map_err(|_| {
        "Approved folder contains a symbolic link or parent traversal and was skipped.".to_owned()
    })?;
    reject_windows_reparse_points(
        root,
        "Approved folder contains a reparse point and was skipped for safety.",
    )?;
    check_regular_dir(root, "Approved folder")?;
    let canonical = fs::canonicalize(root)
        .map_err(|_| format!("Could not resolve approved folder ({}).", root.display()))?;
    check_regular_dir(&canonical, "Resolved approved folder")?;
    Ok(canonical)
}

fn load_verified_media_bytes(
    folder_root: &Path,
    relative_path: &str,
    expected_sha256: &str,
) -> Result<Vec<u8>, String> {
    let canon = inspect_approved_folder_safe(folder_root)?;
    let col = MediaCollection::open(&canon).map_err(|_| {
        format!(
            "Approved folder changed or is unavailable ({}). Rescan folders first.",
            canon.display()
        )
    })?;
    let bytes = col.source(relative_path).map_err(|_| {
        format!("Media file changed, moved, or unreadable ({relative_path}). Rescan first.")
    })?;
    let max_b = cloak_desktop_service::domains::workspace_agent::MAX_CHAT_ATTACHMENT_BYTES;
    if bytes.len() as u64 > max_b {
        return Err(format!(
            "Media file exceeds 25 MiB limit ({relative_path})."
        ));
    }
    if media_sha256_digest(&bytes) != expected_sha256 {
        return Err(format!(
            "Media file changed since indexing ({relative_path}). Rescan folders first."
        ));
    }
    Ok(bytes)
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
            let canon = inspect_approved_folder_safe(folder_root)?;
            match verify_passage(&canon, relative_path, citation, indexed_text) {
                Ok(true) => Ok(()),
                Ok(false) => Err(format!(
                    "Source changed or moved since indexing ({relative_path} [{citation}]). Rescan folders first."
                )),
                Err(RagError::FolderChanged | RagError::InvalidFolder(_)) => Err(format!(
                    "Approved folder changed or is unavailable ({}). Rescan folders first.",
                    canon.display()
                )),
                Err(_) => Err(format!(
                    "Source changed, moved, or became unreadable ({relative_path} [{citation}]). Rescan first."
                )),
            }
        }
        CitationTarget::Media {
            folder_root,
            relative_path,
            expected_sha256,
        } => {
            let canon = inspect_approved_folder_safe(folder_root)?;
            let col = MediaCollection::open(&canon).map_err(|_| {
                format!(
                    "Approved folder changed or is unavailable ({}). Rescan folders first.",
                    canon.display()
                )
            })?;
            let bytes = col.source(relative_path).map_err(|_| {
                format!("Media file changed, moved, or unreadable ({relative_path}). Rescan first.")
            })?;
            if media_sha256_digest(&bytes) != *expected_sha256 {
                return Err(format!(
                    "Media file changed since indexing ({relative_path}). Rescan folders first."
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
) -> Result<Option<FolderIndexHandle>, String> {
    let alive = || active.load(Ordering::Acquire);
    if !alive() {
        return Ok(None);
    }
    let canon = inspect_approved_folder_safe(&root)?;
    if !alive() {
        return Ok(None);
    }
    let mut db = LocalFolderRagIndex::in_memory()
        .map_err(|e| format!("Could not initialize local index: {e}"))?;
    let summary = db
        .add_and_index_folder(&canon)
        .map_err(|e| format!("Could not index folder '{grant_name}': {e}"))?;
    let mut media = Vec::new();
    if alive()
        && let Ok(col) = MediaCollection::open(&canon)
        && let Ok((paths, _)) = col.paths()
    {
        for (ix, rel) in paths.into_iter().take(MAX_MEDIA_DIGEST_FILES).enumerate() {
            if !alive() {
                return Ok(None);
            }
            let Ok(bytes) = col.source(&rel) else {
                continue;
            };
            media.push(IndexedMediaEntry {
                id: format!("live-med-{grant_id}-{ix}"),
                grant_name: grant_name.clone(),
                folder_root: canon.clone(),
                kind: pick(
                    rel.to_ascii_lowercase().ends_with(".wav"),
                    "WAV · Audio",
                    "PNG · Image",
                ),
                relative_path: rel,
                size_bytes: bytes.len() as u64,
                sha256: media_sha256_digest(&bytes),
            });
        }
    }
    Ok(alive().then(|| FolderIndexHandle::Ready {
        grant_name,
        folder_root: canon,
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
    let alive = || active.load(Ordering::Acquire);
    let trimmed = query.trim();
    let mut scored: Vec<(f64, LiveRagHit)> = Vec::new();
    for (gid, gname, root, fid, index) in handles {
        if !alive() {
            return Vec::new();
        }
        let Ok(db) = index.lock() else { continue };
        if trimmed.is_empty() {
            let Ok(docs) = db.library_documents(&fid) else {
                continue;
            };
            'browse: for doc in docs {
                for (p_ix, p) in doc.passages.into_iter().enumerate() {
                    if !alive() {
                        return Vec::new();
                    }
                    scored.push((
                        0.0,
                        LiveRagHit {
                            id: format!(
                                "live-rag-{gid}-{}-{p_ix}",
                                doc.relative_path.replace('/', "-")
                            ),
                            grant_name: gname.clone(),
                            folder_root: Some(root.clone()),
                            rel_path: doc.relative_path.clone(),
                            citation: p.citation,
                            snippet: p.text,
                            tags: String::new(),
                            is_live: true,
                        },
                    ));
                    if scored.len() >= MAX_BROWSE_PASSAGES {
                        break 'browse;
                    }
                }
            }
        } else if let Ok(hits) = db.scoped_search(Some(&fid), trimmed, MAX_SEARCH_HITS) {
            for (ix, h) in hits.into_iter().enumerate() {
                if !alive() {
                    return Vec::new();
                }
                let tags = h
                    .tags
                    .iter()
                    .map(|t| format!("#{t}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                scored.push((
                    h.score,
                    LiveRagHit {
                        id: format!("live-hit-{gid}-{ix}"),
                        grant_name: gname.clone(),
                        folder_root: Some(root.clone()),
                        rel_path: h.relative_path,
                        citation: h.citation,
                        snippet: h.snippet,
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
    scored.into_iter().map(|(_, h)| h).collect()
}

fn run_renewal_audit_off_thread(grants: Vec<PathBuf>, active: Arc<AtomicBool>) -> Option<String> {
    let alive = || active.load(Ordering::Acquire);
    if !alive() {
        return None;
    }
    if grants.is_empty() {
        return Some("Renewal report: 0 approved folders granted. Grant a folder in Memory & Projects first.".into());
    }
    let (mut ok, mut flagged, mut files, mut chunks) = (0, 0, 0, 0);
    for path in grants {
        if !alive() {
            return None;
        }
        match inspect_approved_folder_safe(&path).and_then(|c| {
            LocalFolderRagIndex::in_memory()
                .and_then(|mut idx| idx.add_and_index_folder(&c))
                .map_err(|e| e.to_string())
        }) {
            Ok(s) => {
                ok += 1;
                files += s.file_count;
                chunks += s.chunk_count;
            }
            Err(_) => flagged += 1,
        }
    }
    alive().then(|| {
        format!(
            "Renewal audit complete: {} readable, {flagged} flagged/symlinked, {} indexed ({}), .env & key files excluded.",
            human_plural(ok, "folder", "folders"),
            human_plural(files, "file", "files"),
            human_plural(chunks, "passage", "passages"),
        )
    })
}

#[derive(IntoElement)]
struct ResponsiveRescanButton {
    id: &'static str,
    disabled: bool,
    on_click: ClickCb,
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

enum MediaRowItem {
    Live(IndexedMediaEntry),
    Preview {
        id: String,
        filename: String,
        summary: String,
        meta: String,
    },
}

fn grants_signature(grants: &[ProjectGrant]) -> Vec<(String, PathBuf, u64)> {
    grants
        .iter()
        .map(|g| (g.id.clone(), g.root_path.clone(), g.generation))
        .collect()
}

impl WorkspaceWindow {
    pub(super) fn active_project_grants(&self) -> Vec<ProjectGrant> {
        self.service
            .workspace_agent_snapshot()
            .grants
            .into_iter()
            .filter(|g| !g.revoked)
            .collect()
    }

    fn spawn_rag_bg<T: Send + 'static>(
        &self,
        active: Arc<AtomicBool>,
        work: impl FnOnce(Arc<AtomicBool>) -> T + Send + 'static,
        on_done: impl FnOnce(&mut Self, &Entity<LibraryRagState>, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let svc_gen = self.session.read(cx).service_generation;
        let rag_done = library_rag_entity(&self.window_id, cx);
        let worker_flag = Arc::clone(&active);
        cx.spawn(async move |weak, cx| {
            let out = cx
                .background_executor()
                .spawn(async move { work(worker_flag) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let s = this.session.read(cx);
                if s.locked || s.service_generation != svc_gen || !active.load(Ordering::Acquire) {
                    return;
                }
                on_done(this, &rag_done, out, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_live_rag_state(
        &self,
        grants: &[ProjectGrant],
        query: Option<&str>,
        locked: bool,
        service_gen: u64,
        cx: &mut Context<Self>,
    ) {
        let rag = library_rag_entity(&self.window_id, cx);
        if locked {
            let st = rag.read(cx);
            if !st.last_locked
                || !st.folders.is_empty()
                || !st.live_hits.is_empty()
                || st.verified_excerpt.is_some()
                || st.searching
            {
                rag.update(cx, |st, _| {
                    st.cancel_all(true);
                    st.last_locked = true;
                    st.last_service_gen = service_gen;
                });
            }
            return;
        }
        let sig = grants_signature(grants);
        let (rescan, next_q) = rag.update(cx, |st, _| {
            let reset = st.last_service_gen != service_gen || st.last_locked;
            st.last_locked = false;
            st.last_service_gen = service_gen;
            if reset || st.last_grants_sig != sig {
                st.last_grants_sig = sig;
                if let Some(q) = query {
                    st.last_query = Some(q.to_owned());
                }
                st.cancel_all(false);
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
        if rescan {
            self.launch_folder_scans(grants.to_vec(), cx);
        } else if let Some(q) = next_q {
            self.launch_rag_query(q, cx);
        }
    }

    fn trigger_manual_rag_rescan(&self, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let grants = self.active_project_grants();
        let sig = grants_signature(&grants);
        library_rag_entity(&self.window_id, cx).update(cx, |st, _| {
            st.cancel_all(false);
            st.last_grants_sig = sig;
        });
        self.launch_folder_scans(grants, cx);
        cx.notify();
    }

    fn launch_folder_scans(&self, grants: Vec<ProjectGrant>, cx: &mut Context<Self>) {
        let rag = library_rag_entity(&self.window_id, cx);
        let exp_gen = rag.read(cx).scan_gen;
        for g in grants {
            let active = Arc::new(AtomicBool::new(true));
            let (gid, gname, groot) = (g.id, g.name, g.root_path);
            rag.update(cx, |st, _| {
                st.folders.insert(
                    gid.clone(),
                    FolderIndexHandle::Scanning {
                        active: Arc::clone(&active),
                    },
                );
            });
            let (gid_d, gname_d) = (gid.clone(), gname.clone());
            self.spawn_rag_bg(
                active,
                move |flag| scan_approved_folder_off_thread(gid, gname, groot, flag),
                move |this, rag_done, res, cx| {
                    let requery = rag_done.update(cx, |st, _| {
                        if st.scan_gen != exp_gen {
                            return false;
                        }
                        match res {
                            Ok(Some(ready)) => {
                                st.folders.insert(gid_d, ready);
                                true
                            }
                            Ok(None) => false,
                            Err(reason) => {
                                st.folders.insert(
                                    gid_d,
                                    FolderIndexHandle::Failed {
                                        grant_name: gname_d,
                                        reason,
                                    },
                                );
                                false
                            }
                        }
                    });
                    if requery {
                        let q = rag_done.read(cx).last_query.clone().unwrap_or_default();
                        this.launch_rag_query(q, cx);
                    }
                },
                cx,
            );
        }
    }

    fn launch_rag_query(&self, query: String, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let (exp_gen, active, handles) =
            library_rag_entity(&self.window_id, cx).update(cx, |st, _| {
                let handles = st.ready_query_handles();
                if handles.is_empty() {
                    st.search.cancel();
                    st.live_hits.clear();
                    st.searching = false;
                    return (st.search.gen_id, None, Vec::new());
                }
                let (g, f) = st.search.begin();
                st.searching = true;
                (g, Some(f), handles)
            });
        let Some(active) = active else { return };
        self.spawn_rag_bg(
            active,
            move |flag| run_live_rag_query(handles, query, flag),
            move |_, rag_done, hits, cx| {
                rag_done.update(cx, |st, _| {
                    if st.search.gen_id == exp_gen {
                        st.live_hits = hits;
                        st.searching = false;
                    }
                });
            },
            cx,
        );
    }

    fn trigger_renewal_audit(&self, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let grants: Vec<PathBuf> = self
            .active_project_grants()
            .into_iter()
            .map(|g| g.root_path)
            .collect();
        let (exp_gen, active) = library_rag_entity(&self.window_id, cx).update(cx, |st, _| {
            st.renewal_running = true;
            st.renewal.begin()
        });
        self.spawn_rag_bg(
            active,
            move |flag| run_renewal_audit_off_thread(grants, flag),
            move |this, rag_done, report, cx| {
                let ok = rag_done.update(cx, |st, _| {
                    let matched = st.renewal.gen_id == exp_gen;
                    if matched {
                        st.renewal_running = false;
                    }
                    matched
                });
                if ok && let Some(msg) = report {
                    this.update_local_ui(cx, |s| s.rag_renewal_notice = Some(msg));
                }
            },
            cx,
        );
    }

    pub(super) fn grant_still_active_for_root(&self, root: &Path) -> bool {
        let Ok(target) = fs::canonicalize(root) else {
            return false;
        };
        self.active_project_grants()
            .into_iter()
            .any(|g| fs::canonicalize(&g.root_path).is_ok_and(|c| c == target))
    }

    fn record_freshness_failure(
        &mut self,
        rag: &Entity<LibraryRagState>,
        msg: String,
        cx: &mut Context<Self>,
    ) {
        rag.update(cx, |st, _| {
            st.verified_excerpt = None;
            st.freshness_error = Some(msg.clone());
        });
        self.set_local_status_notice(msg, cx);
    }

    fn apply_verified_citation_action(
        &mut self,
        ex: &VerifiedExcerpt,
        action: CitationAction,
        origin_thread_id: &str,
        media_bytes: Option<&[u8]>,
        cx: &mut Context<Self>,
    ) -> String {
        match action {
            CitationAction::Inspect => format!("Verified fresh on disk: {}.", ex.title),
            CitationAction::Copy => {
                let clip = if ex.body.is_empty() {
                    format!("{}\n{}", ex.title, ex.citation_or_digest)
                } else {
                    format!("{} [{}]\n\n{}", ex.title, ex.citation_or_digest, ex.body)
                };
                cx.write_to_clipboard(ClipboardItem::new_string(clip));
                format!(
                    "Verified fresh and copied {} to clipboard.",
                    ex.citation_or_digest
                )
            }
            CitationAction::Attach => {
                let filename = ex.title.clone();
                if origin_thread_id.is_empty() {
                    return format!(
                        "Verified fresh, but could not attach {filename} (open or create a Chat thread first)."
                    );
                }
                let text_bytes;
                let bytes: &[u8] = if ex.is_media {
                    let Some(b) = media_bytes else {
                        return format!(
                            "Verified fresh, but verified bytes for {filename} were unavailable."
                        );
                    };
                    b
                } else {
                    text_bytes = format!(
                        "Source: {} ({})\n\n{}",
                        ex.title, ex.citation_or_digest, ex.body
                    )
                    .into_bytes();
                    &text_bytes
                };
                match self.service.workspace_attach_bytes_to_thread(
                    origin_thread_id,
                    &filename,
                    bytes,
                ) {
                    Ok(_) => format!("Verified fresh and attached {filename} to Chat."),
                    Err(e) => format!("Verified fresh, but could not attach {filename}: {e}"),
                }
            }
        }
    }

    fn verify_and_use_citation(
        &mut self,
        target: CitationTarget,
        excerpt: VerifiedExcerpt,
        action: CitationAction,
        _attach_bytes: u64,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked || self.is_any_break_ui_active(cx) {
            return;
        }
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        if snap.locked {
            return;
        }
        let exp_svc_gen = snap.service_generation;
        let origin_tid = self.service.workspace_agent_snapshot().active_thread_id;
        let root = match &target {
            CitationTarget::Passage { folder_root, .. }
            | CitationTarget::Media { folder_root, .. } => folder_root.clone(),
        };
        let rag = library_rag_entity(&self.window_id, cx);
        if !self.grant_still_active_for_root(&root) {
            return self.record_freshness_failure(
                &rag,
                "Approved folder access was revoked. Re-grant and rescan before using this citation.".into(),
                cx,
            );
        }
        let (exp_gen, active) = rag.update(cx, |st, _| st.verify.begin());
        self.spawn_rag_bg(
            active,
            move |flag| {
                if !flag.load(Ordering::Acquire) {
                    return None;
                }
                if matches!(action, CitationAction::Attach)
                    && let CitationTarget::Media {
                        folder_root,
                        relative_path,
                        expected_sha256,
                    } = &target
                {
                    return Some(
                        load_verified_media_bytes(folder_root, relative_path, expected_sha256)
                            .map(Some),
                    );
                }
                Some(verify_citation_freshness(&target).map(|()| None))
            },
            move |this, rag_done, outcome, cx| {
                let Some(res) = outcome else { return };
                if rag_done.read(cx).verify.gen_id != exp_gen
                    || this.is_any_break_ui_active(cx)
                    || !this
                        .service
                        .snapshot()
                        .is_ok_and(|s| !s.locked && s.service_generation == exp_svc_gen)
                {
                    return;
                }
                if !this.grant_still_active_for_root(&root) {
                    return this.record_freshness_failure(
                        rag_done,
                        "Approved folder access was revoked while verifying. Re-grant and rescan first.".into(),
                        cx,
                    );
                }
                match res {
                    Ok(media_bytes) => {
                        rag_done.update(cx, |st, _| {
                            st.freshness_error = None;
                            st.verified_excerpt = Some(excerpt.clone());
                        });
                        let msg = this.apply_verified_citation_action(
                            &excerpt,
                            action,
                            &origin_tid,
                            media_bytes.as_deref(),
                            cx,
                        );
                        this.set_local_status_notice(msg, cx);
                    }
                    Err(e) => this.record_freshness_failure(rag_done, e, cx),
                }
            },
            cx,
        );
    }

    fn render_rag_excerpt_and_error(
        &self,
        rag: &Entity<LibraryRagState>,
        err: Option<String>,
        excerpt: Option<VerifiedExcerpt>,
        err_meta: (&'static str, &'static str, &'static str),
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, Option<AnyElement>) {
        let err_el = err.map(|msg| {
            let b = v_primary(
                err_meta.0,
                "Rescan Folders",
                false,
                |t, cx| t.trigger_manual_rag_rescan(cx),
                cx,
            );
            bordered_alert_card(
                None,
                NoticeTone::ErrorRed,
                err_meta.2,
                err_meta.1,
                msg,
                Some(b.into_any_element()),
                cx,
            )
        });
        let ex_el = excerpt.map(|ex| {
            let rag_d = rag.clone();
            let pfx = pick(ex.is_media, "Verified Media Digest", "Verified Passage");
            let close_cb = ws_cb(
                move |_, cx| {
                    rag_d.update(cx, |st, _| st.verified_excerpt = None);
                    cx.notify();
                },
                cx,
            );
            ClampedPreviewCard::new(
                "rag-verified-excerpt",
                (
                    format!("{pfx} · {}", ex.title),
                    format!("Verified fresh on disk · Folder: {}", ex.folder_label),
                    ex.citation_or_digest,
                    ex.body,
                ),
                ("Close Preview", "Close", close_cb),
            )
            .into_any_element()
        });
        (err_el, ex_el)
    }

    fn handle_rag_hit_action(
        &mut self,
        hit: &LiveRagHit,
        action: CitationAction,
        cx: &mut Context<Self>,
    ) {
        let ex = VerifiedExcerpt {
            title: hit.rel_path.clone(),
            citation_or_digest: hit.citation.clone(),
            body: hit.snippet.clone(),
            folder_label: hit.grant_name.clone(),
            is_media: false,
        };
        if let Some(root) = hit.folder_root.clone().filter(|_| hit.is_live) {
            return self.verify_and_use_citation(
                CitationTarget::Passage {
                    folder_root: root,
                    relative_path: hit.rel_path.clone(),
                    citation: hit.citation.clone(),
                    indexed_text: hit.snippet.clone(),
                },
                ex,
                action,
                hit.snippet.len() as u64,
                cx,
            );
        }
        library_rag_entity(&self.window_id, cx).update(cx, |st, _| {
            st.freshness_error = None;
            st.verified_excerpt = Some(ex);
        });
        if action == CitationAction::Copy {
            cx.write_to_clipboard(ClipboardItem::new_string(hit.citation.clone()));
            self.set_local_status_notice(
                format!("Copied preview citation {} to clipboard.", hit.citation),
                cx,
            );
        } else if action == CitationAction::Attach {
            self.set_local_status_notice(
                "Preview citations are synthetic BreakUI data and are not attached to Chat.".into(),
                cx,
            );
        }
        cx.notify();
    }

    fn handle_media_action(
        &mut self,
        m: &IndexedMediaEntry,
        action: CitationAction,
        cx: &mut Context<Self>,
    ) {
        self.verify_and_use_citation(
            CitationTarget::Media {
                folder_root: m.folder_root.clone(),
                relative_path: m.relative_path.clone(),
                expected_sha256: m.sha256.clone(),
            },
            VerifiedExcerpt {
                title: m.relative_path.clone(),
                citation_or_digest: format!("sha256:{}", m.sha256),
                body: String::new(),
                folder_label: m.grant_name.clone(),
                is_media: true,
            },
            action,
            m.size_bytes,
            cx,
        );
    }

    fn rescan_btn(
        &self,
        id: &'static str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> ResponsiveRescanButton {
        ResponsiveRescanButton {
            id,
            disabled,
            on_click: ws_cb(|t, cx| t.trigger_manual_rag_rescan(cx), cx),
        }
    }

    fn archive_session(&self, cx: &App) -> Option<u64> {
        let session = self.session.read(cx);
        if session.locked || self.is_any_break_ui_active(cx) {
            return None;
        }
        let live = self.service.snapshot().ok()?;
        (!live.locked && live.service_generation == session.service_generation)
            .then_some(live.service_generation)
    }

    fn open_archive_prompt(&self, export: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rag = library_rag_entity(&self.window_id, cx);
        if self.archive_session(cx).is_none() || rag.read(cx).archive.cancel.is_some() {
            return;
        }
        let pass = cx.new(|cx| capped_input(window, cx, "Passphrase", 1024).masked(true));
        let confirm = export.then(|| {
            cx.new(|cx| capped_input(window, cx, "Confirm passphrase", 1024).masked(true))
        });
        let subscriptions = [Some(pass.clone()), confirm.clone()]
            .into_iter()
            .filter_map(|input| sub_input_notify(input, cx))
            .collect();
        rag.update(cx, |st, _| {
            st.archive_prompt = Some(ArchivePrompt {
                pass,
                confirm,
                _subscriptions: subscriptions,
            });
        });
        cx.notify();
    }

    fn render_archive_prompt(
        prompt: &ArchivePrompt,
        grants: &[ProjectGrant],
        st: &LibraryRagState,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let problem = prompt.problem(cx);
        let export = prompt.confirm.is_some();
        let mut form = section_card(
            "library-archive-form",
            pick(
                export,
                "Export an encrypted folder",
                "Restore an encrypted folder",
            ),
            Some(
                pick(
                    export,
                    "Only indexed files are included. Keep the passphrase to restore them.",
                    "Choose a folder archive and a destination. Files go into a new folder.",
                )
                .into(),
            ),
            cx,
        )
        .child(Input::new(&prompt.pass).id("archive-passphrase").w_full())
        .when_some(prompt.confirm.as_ref(), |el, confirm| {
            el.child(Input::new(confirm).id("archive-confirm").w_full())
        })
        .when_some(problem, |el, text| el.child(quiet_value(text, cx)));
        if export {
            for grant in grants {
                let Some(FolderIndexHandle::Ready { summary, .. }) = st.folders.get(&grant.id)
                else {
                    continue;
                };
                let source = grant.clone();
                form = form.child(row_sub(
                    grant.root_path.display().to_string(),
                    human_plural(summary.file_count, "indexed file", "indexed files"),
                    btn(
                        format!("archive-save-{}", grant.id),
                        "Save…",
                        Btn::Primary,
                        problem.is_some() || summary.file_count == 0,
                        cx.listener(move |this, _, _, cx| {
                            this.pick_library_archive(Some(source.clone()), cx)
                        }),
                    ),
                    cx,
                ));
            }
        } else {
            form = form.child(btn(
                "archive-choose-file",
                "Choose archive…",
                Btn::Primary,
                problem.is_some(),
                cx.listener(|this, _, _, cx| this.pick_library_archive(None, cx)),
            ));
        }
        form.child(btn(
            "archive-cancel",
            "Cancel",
            Btn::Ghost,
            false,
            cx.listener(|this, _, _, cx| {
                library_rag_entity(&this.window_id, cx).update(cx, |st, _| st.cancel_archive());
                cx.notify();
            }),
        ))
    }

    fn pick_library_archive(&self, source: Option<ProjectGrant>, cx: &mut Context<Self>) {
        let Some(generation) = self.archive_session(cx) else {
            return;
        };
        let rag = library_rag_entity(&self.window_id, cx);
        let st = rag.read(cx);
        let Some(prompt) = &st.archive_prompt else {
            return;
        };
        if st.archive.cancel.is_some()
            || prompt.confirm.is_some() != source.is_some()
            || prompt.problem(cx).is_some()
        {
            return;
        }
        let export = if let Some(grant) = source {
            let Some(FolderIndexHandle::Ready { summary, index, .. }) = st.folders.get(&grant.id)
            else {
                return;
            };
            Some(ArchiveAction::Export(
                grant,
                summary.id.clone(),
                Arc::clone(index),
            ))
        } else {
            None
        };
        let (_, active) = rag.update(cx, |st, _| st.archive.begin());
        let service = self.service.clone();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result: anyhow::Result<Option<String>> = async {
                let (action, file) = if let Some(action) = export {
                    let save = cx.update(|cx| {
                        cx.prompt_for_new_path(&service.data_dir(), Some("Collection.cloaklibrary"))
                    });
                    let Some(mut path) = save.await?? else {
                        return Ok(None);
                    };
                    if !path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("cloaklibrary"))
                    {
                        path.as_mut_os_string().push(".cloaklibrary");
                    }
                    (action, path)
                } else {
                    let pick_path = |directories: bool, prompt: &'static str| {
                        cx.update(|cx| {
                            cx.prompt_for_paths(PathPromptOptions {
                                files: !directories,
                                directories,
                                multiple: false,
                                prompt: Some(prompt.into()),
                            })
                        })
                    };
                    let Some(path) = pick_path(false, "Choose a .cloaklibrary folder archive")
                        .await??
                        .and_then(|mut paths| paths.pop())
                    else {
                        return Ok(None);
                    };
                    if !active.load(Ordering::Acquire) {
                        return Ok(None);
                    }
                    let Some(parent) = pick_path(true, "Choose where to restore the folder")
                        .await??
                        .and_then(|mut paths| paths.pop())
                    else {
                        return Ok(None);
                    };
                    (ArchiveAction::Restore(parent), path)
                };
                let pass = weak.update(cx, |this, cx| {
                    if !active.load(Ordering::Acquire)
                        || this.archive_session(cx) != Some(generation)
                    {
                        return None;
                    }
                    let prompt = rag.update(cx, |st, _| st.archive_prompt.take())?;
                    Some(SecretBuf::new(prompt.pass.read(cx).value().to_string()))
                })?;
                let Some(pass) = pass else { return Ok(None) };
                let worker = Arc::clone(&active);
                let runtime = service.runtime_bridge().handle();
                runtime
                    .spawn_blocking(move || action.run(file, pass, service, generation, worker))
                    .await
                    .map_err(|_| anyhow::anyhow!("Library operation interrupted. Try again."))?
                    .map(Some)
                    .map_err(anyhow::Error::msg)
            }
            .await;
            let _ = weak.update(cx, |this, cx| {
                if !active.load(Ordering::Acquire) {
                    return;
                }
                rag.update(cx, |st, _| st.cancel_archive());
                cx.notify();
                if this.archive_session(cx) == Some(generation) {
                    match result {
                        Ok(Some(message)) => this.set_local_status_notice(message, cx),
                        Ok(None) => {}
                        Err(err) => this
                            .set_local_status_notice(format!("Library archive error. {err}"), cx),
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn render_local_library_page(
        &self,
        _narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.ensure_content_tools_observers(cx);
        let sess = self.session.read(cx).clone();
        let mode = self.break_ui_mode(cx);
        let ui = local_ui_entity(&self.window_id, cx).read(cx);
        let (scroll, renewal_note, filter_in) = (
            ui.rag_scroll.clone(),
            ui.rag_renewal_notice.clone(),
            ui.rag_filter_input.clone(),
        );
        let raw_q = read_input_raw(&filter_in, cx);
        let q_low = raw_q.to_ascii_lowercase();
        let grants = self.active_project_grants();
        if mode == BreakUiMode::Normal {
            self.sync_live_rag_state(
                &grants,
                Some(&raw_q),
                sess.locked,
                sess.service_generation,
                cx,
            );
        }
        let rag = library_rag_entity(&self.window_id, cx);
        let st = rag.read(cx);
        let (scan_n, searching, ren_run) = (
            st.folders
                .values()
                .filter(|h| matches!(h, FolderIndexHandle::Scanning { .. }))
                .count(),
            st.searching,
            st.renewal_running,
        );
        let failed: Vec<String> = st
            .folders
            .values()
            .filter_map(|h| match h {
                FolderIndexHandle::Failed { grant_name, reason } => {
                    Some(format!("{grant_name}: {reason}"))
                }
                _ => None,
            })
            .collect();
        let (rf, rfiles, rchunks) = st
            .folders
            .values()
            .fold((0, 0, 0), |(f, fi, ch), h| match h {
                FolderIndexHandle::Ready { summary, .. } => {
                    (f + 1, fi + summary.file_count, ch + summary.chunk_count)
                }
                _ => (f, fi, ch),
            });
        let (fresh_err, excerpt, live_hits) = (
            st.freshness_error.clone(),
            st.verified_excerpt.clone(),
            st.live_hits.clone(),
        );
        let hits: Vec<LiveRagHit> = if mode == BreakUiMode::Normal {
            live_hits
        } else {
            rag_hits_for_mode(mode)
                .into_iter()
                .filter(|h| {
                    q_low.is_empty()
                        || [&h.rel_path, &h.snippet, &h.tags]
                            .iter()
                            .any(|f| f.to_ascii_lowercase().contains(&q_low))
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
        let (idx_val, idx_sub) = if mode != BreakUiMode::Normal {
            (hits.len().to_string(), "BreakUI preview dataset".to_owned())
        } else {
            let v = if scan_n > 0 {
                format!("Scanning ({scan_n})…")
            } else {
                rchunks.to_string()
            };
            let s = if rf > 0 {
                format!(
                    "{} across {} · FTS5 verified",
                    human_plural(rfiles, "file", "files"),
                    human_plural(rf, "folder", "folders")
                )
            } else {
                "SQLite FTS5 · zero fake entries".into()
            };
            (v, s)
        };
        let busy = st.archive.cancel.is_some();
        let archive_disabled =
            sess.locked || mode != BreakUiMode::Normal || busy || st.archive_prompt.is_some();
        let archive_form = st
            .archive_prompt
            .as_ref()
            .filter(|_| !sess.locked && mode == BreakUiMode::Normal && !busy)
            .map(|prompt| Self::render_archive_prompt(prompt, &grants, st, cx));
        let (err_el, ex_el) = self.render_rag_excerpt_and_error(
            &rag,
            fresh_err,
            excerpt,
            (
                "library-freshness-rescan-btn",
                "library-freshness-error-text",
                "Citation Out of Date — Rescan Required",
            ),
            cx,
        );
        let win_id = self.window_id.clone();
        let actions = row_wrap()
            .child(self.rescan_btn(
                "library-rescan-folders-btn",
                sess.locked || grants.is_empty(),
                cx,
            ))
            .child(v_btn(
                "library-renewal-report-btn",
                pick(ren_run, "Auditing…", "Renewal Report"),
                Btn::Ghost,
                sess.locked || ren_run,
                |t, cx| t.trigger_renewal_audit(cx),
                cx,
            ))
            .child(btn(
                "library-open-archive-btn",
                "Export .cloaklibrary",
                Btn::Ghost,
                archive_disabled || rfiles == 0,
                cx.listener(|this, _, window, cx| this.open_archive_prompt(true, window, cx)),
            ))
            .child(btn(
                "library-restore-archive-btn",
                "Restore .cloaklibrary",
                Btn::Ghost,
                archive_disabled,
                cx.listener(|this, _, window, cx| this.open_archive_prompt(false, window, cx)),
            ))
            .into_any_element();
        let empty_act = v_primary(
            "library-empty-open-projects",
            "Manage Approved Folders",
            false,
            |t, cx| t.navigate_local_page(LocalPage::MemoryProjects, cx),
            cx,
        )
        .into_any_element();

        local_page_shell("local-library-page")
            .child(window_mount_hook(move |w, cx| {
                bind_library_rag_window_close(&win_id, w, cx)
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
            .when(!sess.locked && mode == BreakUiMode::Normal, |el| {
                if busy {
                    el.child(quiet_value("Working on the folder archive…", cx))
                } else if let Some(form) = archive_form {
                    el.child(form)
                } else if rfiles == 0 {
                    el.child(quiet_value(
                        "Export is available once an approved folder has indexed files.",
                        cx,
                    ))
                } else {
                    el
                }
            })
            .child(metrics_rows(
                [
                    (
                        "Approved Folders",
                        grants.len().to_string(),
                        "Symlink-safe owner-scoped read".to_owned(),
                    ),
                    ("Indexed Passages", idx_val, idx_sub),
                    (
                        "Secret Guard",
                        "Active".to_owned(),
                        ".env, .pem, .key excluded".to_owned(),
                    ),
                ],
                cx,
            ))
            .when_some(err_el, |el, c| el.child(c))
            .when(!failed.is_empty() && mode == BreakUiMode::Normal, |el| {
                el.child(banner(
                    NoticeTone::SecurityOrange,
                    "Some Approved Folders Could Not Be Indexed",
                    failed.join(" · "),
                    cx,
                ))
            })
            .when_some(renewal_note, |el, m| {
                el.child(banner(
                    NoticeTone::LiveGreen,
                    "Library Renewal Report",
                    m,
                    cx,
                ))
            })
            .when_some(ex_el, |el, c| el.child(c))
            .when_some(filter_in, |el, inp| {
                el.child(Input::new(&inp).id("library-rag-search-input").w_full())
            })
            .when(searching && mode == BreakUiMode::Normal, |el| {
                el.child(quiet_value("Searching approved local folders…", cx))
            })
            .child(render_virtual_or_empty(
                hits,
                (
                    "library-rag-empty",
                    pick(
                        scan_n > 0 && mode == BreakUiMode::Normal,
                        "Indexing approved local folders…",
                        pick(
                            raw_q.trim().is_empty(),
                            "No indexed local citations yet",
                            "No matching citations in approved local folders",
                        ),
                    ),
                    "Grant a project folder in Memory & Projects or clear your search filter.",
                    Some(empty_act),
                ),
                "library-rag-virtual",
                (76.0, 380.0),
                &scroll,
                cx,
                |_, hit, _, _, cx| Self::render_rag_hit_row(hit, cx),
            ))
    }

    fn render_rag_hit_row(hit: &LiveRagHit, cx: &mut Context<Self>) -> Stateful<Div> {
        let tags = if hit.tags.is_empty() {
            String::new()
        } else {
            format!(" · {}", end_truncate(&hit.tags, 36))
        };
        let mut action = |prefix: &str, label: &'static str, action| {
            let h = hit.clone();
            v_ghost(
                format!("{prefix}{}", hit.id),
                label,
                move |t, cx| t.handle_rag_hit_action(&h, action, cx),
                cx,
            )
        };
        let actions = RowActions {
            primary: Some(action(
                "rag-verify-open-",
                "Verify",
                CitationAction::Inspect,
            )),
            more: Some(
                row_wrap()
                    .child(action(
                        "rag-copy-cite-",
                        "Copy Citation",
                        CitationAction::Copy,
                    ))
                    .child(action("rag-attach-cite-", "Attach", CitationAction::Attach)),
            ),
        };
        vrow_line(
            format!("rag-row-{}", hit.id),
            hit.rel_path.clone(),
            format!(
                "[{}]{tags} · {}",
                hit.citation,
                end_truncate(&hit.snippet.replace('\n', " "), 120)
            ),
            actions,
            cx,
        )
    }

    pub(crate) fn render_local_media_page(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.ensure_content_tools_observers(cx);
        let sess = self.session.read(cx).clone();
        let caps = self.service.platform_capabilities();
        let mode = self.break_ui_mode(cx);
        let ui = local_ui_entity(&self.window_id, cx).read(cx);
        let scroll = ui.media_scroll.clone();
        let grants = self.active_project_grants();
        if mode == BreakUiMode::Normal {
            self.sync_live_rag_state(&grants, None, sess.locked, sess.service_generation, cx);
        }
        let rag = library_rag_entity(&self.window_id, cx);
        let (items, fresh_err, excerpt) = {
            let st = rag.read(cx);
            let rows: Vec<MediaRowItem> = if mode == BreakUiMode::Normal {
                st.folders
                    .values()
                    .filter_map(|h| match h {
                        FolderIndexHandle::Ready { media, .. } => Some(media.iter().cloned()),
                        _ => None,
                    })
                    .flatten()
                    .map(MediaRowItem::Live)
                    .collect()
            } else {
                media_items_for_mode(mode)
                    .into_iter()
                    .map(|m| MediaRowItem::Preview {
                        id: m.id,
                        filename: m.filename,
                        summary: m.summary,
                        meta: format!("{} · {}", m.kind, format_bytes(m.size_bytes)),
                    })
                    .collect()
            };
            (
                rows,
                st.freshness_error.clone(),
                st.verified_excerpt.clone().filter(|e| e.is_media),
            )
        };
        let os_note = match caps.os {
            "macos" => "macOS: Apple Vision OCR + symlink-safe local PNG/WAV SHA-256 verification.",
            "windows" => {
                "Windows: Local folder OCR + symlink-safe PNG/WAV SHA-256 verification (Apple Photos unavailable)."
            }
            _ => {
                "Linux: Local folder OCR + symlink-safe PNG/WAV SHA-256 verification (Apple Photos unavailable)."
            }
        };
        let (err_el, ex_el) = self.render_rag_excerpt_and_error(
            &rag,
            fresh_err,
            excerpt,
            (
                "media-freshness-rescan-btn",
                "media-freshness-error-text",
                "Media Changed Since Indexing — Rescan Required",
            ),
            cx,
        );
        let win_id = self.window_id.clone();
        let right = row_wrap()
            .child(self.rescan_btn(
                "media-rescan-folders-btn",
                sess.locked || grants.is_empty(),
                cx,
            ))
            .child(local_boundary_pill(
                human_plural(items.len(), "item", "items").as_str(),
                PrivacyBadgeTone::LocalOnly,
                cx,
            ))
            .into_any_element();

        local_page_shell("local-media-page")
            .child(window_mount_hook(move |w, cx| bind_library_rag_window_close(&win_id, w, cx)))
            .child(page_header("Local Media Search", Some(os_note.into()), Some(right), cx))
            .when_some(err_el, |el, c| el.child(c))
            .when_some(ex_el, |el, c| el.child(c))
            .child(render_virtual_or_empty(
                items,
                (
                    "media-empty",
                    "No indexed local media files",
                    "Approve a project folder containing PNG screenshots or PCM WAV recordings to verify and search offline.",
                    None,
                ),
                "local-media-virtual",
                (76.0, 340.0),
                &scroll,
                cx,
                move |_, item, _, _, cx| match item {
                    MediaRowItem::Live(m) => {
                        let (mc, ma) = (m.clone(), m.clone());
                        let btns = RowActions {
                            primary: Some(v_ghost(
                                format!("media-attach-{}", m.id),
                                "Attach",
                                move |t, cx| t.handle_media_action(&ma, CitationAction::Attach, cx),
                                cx,
                            )),
                            more: Some(row_wrap().child(v_ghost(
                                format!("media-verify-copy-{}", m.id),
                                "Verify & Copy",
                                move |t, cx| t.handle_media_action(&mc, CitationAction::Copy, cx),
                                cx,
                            ))),
                        };
                        vrow_line(
                            format!("media-row-{}", m.id),
                            middle_truncate(&m.relative_path, if narrow { 28 } else { 56 }),
                            format!(
                                "{} · {} · sha256:{}",
                                m.kind,
                                format_bytes(m.size_bytes),
                                middle_truncate(&m.sha256, if narrow { 12 } else { 20 })
                            ),
                            btns,
                            cx,
                        )
                    }
                    MediaRowItem::Preview { id, filename, summary, meta } => vrow_line(
                        format!("media-row-{id}"),
                        middle_truncate(filename, if narrow { 28 } else { 56 }),
                        end_truncate(summary, if narrow { 52 } else { 120 }),
                        quiet_value(meta.clone(), cx),
                        cx,
                    ),
                },
            ))
    }
}
