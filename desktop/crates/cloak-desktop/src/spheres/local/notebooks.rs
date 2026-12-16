//! `Local -> Notebooks (marimo)` renderer backed by `cloak_core::notebooks::NotebookService`,
//! inline GPUI Diff cell-edit review, symlink-safe `.ipynb`/`.py` import, and HTTP 2xx/3xx
//! loopback readiness verification before external browser launch.

use crate::spheres::local::content_tools::{
    bordered_alert_card, is_regular_non_symlink, read_input_trimmed, reject_windows_reparse_points,
};
use crate::spheres::local::registry::{local_page_shell, render_empty_state};
use crate::spheres::local::state::{LocalUiState, local_ui_entity};
use crate::workspace::WorkspaceWindow;
use cloak_core::notebooks::{
    MARIMO_SANDBOX_HONESTY_NOTICE, NotebookDocument, NotebookLibrarySnapshot,
    NotebookNetworkPolicy, NotebookRuntimeKind, NotebookService, NotebookTemplateKind,
    NotebookTrustLevel, PINNED_MARIMO_VERSION, PINNED_PYTHON_VERSION, notebook_template_catalog,
    trust_allows_runtime,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::storage::{read_bounded_regular_file_if_present, reject_symlink_path};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, banner, btn_pair, grouped_rows, header_bar, human_plural,
    input_bar, page_header, pick, quiet_value, row_sub, row_wrap, section_sub, selectable_row,
    view_btn, view_choice, wrap_bar,
};
use gpui_kit::component::{
    ActiveTheme as _,
    diff::{Diff, DiffChangeIndicator, DiffMode},
    h_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::fs;
use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_NOTEBOOK_IMPORT_BYTES: u64 = 4 * 1024 * 1024;
const DEFAULT_MARIMO_LOOPBACK_PORT: u16 = 2718;

fn runtime_kind_label(kind: NotebookRuntimeKind) -> &'static str {
    match kind {
        NotebookRuntimeKind::LocalPython => "Local Python",
        NotebookRuntimeKind::SealedVm => "Sealed VM",
        NotebookRuntimeKind::Wasm => "WASM",
    }
}

fn apply_notebook_snapshot(
    state: &mut LocalUiState,
    snap: NotebookLibrarySnapshot,
    select_doc_id: Option<String>,
    cx: &mut App,
) {
    let target = select_doc_id.or_else(|| {
        state
            .notebook_selected_doc_id
            .as_ref()
            .filter(|id| snap.notebooks.iter().any(|d| d.document_id == **id))
            .cloned()
    });
    state.notebook_selected_revision = target
        .as_deref()
        .and_then(|id| snap.notebooks.iter().find(|d| d.document_id == id))
        .map_or(0, |d| d.local_document_revision);
    state.notebook_selected_doc_id = target;
    state.notebook_library_snapshot = Some(snap);
    state.rebuild_notebook_diff(cx);
}

fn open_checked_notebook(
    data_dir: &Path,
    doc_id: &str,
    expected_rev: u64,
    verb: &str,
) -> Result<NotebookService, String> {
    let svc = NotebookService::open_live(data_dir).map_err(|e| e.to_string())?;
    let cur = svc.get(doc_id).map_err(|e| e.to_string())?;
    if cur.local_document_revision != expected_rev {
        return Err(format!(
            "Notebook changed to revision {} {verb}; reload first.",
            cur.local_document_revision
        ));
    }
    Ok(svc)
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
    reject_windows_reparse_points(path, "Reparse points are refused for notebook import.")?;
    let bytes =
        read_bounded_regular_file_if_present(path, MAX_NOTEBOOK_IMPORT_BYTES, "notebook import")
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    "Symbolic links and parent traversal paths are refused for notebook import."
                        .to_owned()
                } else {
                    format!("Could not read notebook file: {e}")
                }
            })?
            .ok_or_else(|| format!("File not found ({}).", path.display()))?;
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
    let Ok(m) = (if reject_symlinks {
        fs::symlink_metadata(path)
    } else {
        fs::metadata(path)
    }) else {
        return false;
    };
    let is_regular = !(reject_symlinks && m.file_type().is_symlink()) && m.is_file();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        is_regular && (m.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        is_regular
    }
}

fn find_local_executable(bin_names: &[&str], data_dir: &Path) -> Option<PathBuf> {
    for rel in [
        "packs/notebooks/bin",
        "packs/notebooks",
        "runtime/notebooks/bin",
    ] {
        let dir = data_dir.join(rel);
        if let Some(f) = bin_names
            .iter()
            .map(|n| dir.join(n))
            .find(|c| is_executable_file(c, true))
        {
            return Some(f);
        }
    }
    std::env::split_paths(&std::env::var_os("PATH")?).find_map(|d| {
        bin_names
            .iter()
            .map(|n| d.join(n))
            .find(|c| is_executable_file(c, false))
    })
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
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(120)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_millis(120)));
    let _ = s.set_write_timeout(Some(Duration::from_millis(120)));
    let req = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    if s.write_all(req.as_bytes()).is_err() || s.flush().is_err() {
        return false;
    }
    let mut buf = [0u8; 64];
    let Ok(n) = s.read(&mut buf) else {
        return false;
    };
    let mut parts = std::str::from_utf8(&buf[..n])
        .unwrap_or("")
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace();
    parts.next().is_some_and(|p| p.starts_with("HTTP/1."))
        && parts
            .next()
            .and_then(|c| c.parse::<u16>().ok())
            .is_some_and(|c| (200..400).contains(&c))
}

fn has_non_symlink_pack(path: &Path) -> bool {
    reject_symlink_path(path).is_ok()
        && fs::symlink_metadata(path).is_ok_and(|m| !m.file_type().is_symlink())
}

/// Checks real trust policy, runtime pack/binary presence, disk source integrity, and live
/// 127.0.0.1 HTTP 2xx/3xx readiness before allowing an external browser launch.
pub(crate) fn check_notebook_external_launch_readiness(
    data_dir: &Path,
    doc: &NotebookDocument,
    profile: SecurityProfile,
    offline: bool,
) -> Result<String, String> {
    if doc.trust_state == NotebookTrustLevel::SourceOnly {
        return Err(format!(
            "'{}' is in SourceOnly read-only preview. Approve a runtime ({}) first.",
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
        .validate_for_profile(profile, offline)
        .map_err(|e| e.to_string())?;
    let svc = NotebookService::open_live(data_dir)
        .map_err(|e| format!("Could not verify saved notebook library on disk: {e}"))?;
    let live = svc.get(&doc.document_id).map_err(|_| {
        format!(
            "Saved notebook '{}' no longer exists on disk. Reload the notebook library.",
            doc.title
        )
    })?;
    if !is_regular_non_symlink(&live.source_path) {
        return Err(format!(
            "Notebook source file is missing or not a regular file ({}).",
            live.source_path.display()
        ));
    }
    let port = configured_marimo_loopback_port();
    let local_bin = match doc.runtime_kind {
        NotebookRuntimeKind::SealedVm | NotebookRuntimeKind::Wasm => {
            let (rel, name) = if doc.runtime_kind == NotebookRuntimeKind::SealedVm {
                ("packs/notebooks/sealed-vm", "Sealed VM notebook runtime")
            } else {
                ("packs/notebooks/wasm", "Offline marimo WASM viewer")
            };
            if !has_non_symlink_pack(&data_dir.join(rel)) {
                return Err(format!(
                    "{name} pack is not installed on disk. Install it before opening in an external browser."
                ));
            }
            None
        }
        NotebookRuntimeKind::LocalPython => {
            let m_bins: &[&str] = if cfg!(windows) {
                &["marimo.exe", "marimo.cmd"]
            } else {
                &["marimo"]
            };
            let py_bins: &[&str] = if cfg!(windows) {
                &["python.exe", "python3.exe", "uv.exe"]
            } else {
                &["python3", "uv"]
            };
            let Some(bin) = find_local_executable(m_bins, data_dir) else {
                let note = pick(
                    find_local_executable(py_bins, data_dir).is_some(),
                    "Local Python is present, but marimo is not installed",
                    "Neither Python 3.12 nor marimo 0.26.1 runtime pack is installed",
                );
                return Err(format!(
                    "External browser not opened: {note}. Install marimo {PINNED_MARIMO_VERSION} \
                     and start a loopback session on 127.0.0.1:{port}."
                ));
            };
            Some(bin.display().to_string())
        }
    };
    if probe_loopback_marimo_ready(port) {
        return Ok(format!("http://127.0.0.1:{port}/"));
    }
    Err(match local_bin {
        Some(bin) => format!(
            "Found local marimo ({bin}), but no healthy loopback session is listening on http://127.0.0.1:{port} for '{}'.",
            doc.title
        ),
        None => format!(
            "No healthy loopback marimo session is listening on http://127.0.0.1:{port} for '{}'.",
            doc.title
        ),
    })
}

impl WorkspaceWindow {
    fn update_notebook_diff_ui(&self, f: impl FnOnce(&mut LocalUiState), cx: &mut Context<Self>) {
        local_ui_entity(&self.window_id, cx).update(cx, |s, cx| {
            f(s);
            s.rebuild_notebook_diff(cx);
            cx.notify();
        });
        cx.notify();
    }

    fn sync_notebooks_readonly(&self, force: bool, cx: &mut Context<Self>) {
        let st = local_ui_entity(&self.window_id, cx).read(cx);
        if !force && (st.notebook_library_loaded || st.notebook_library_loading) {
            return;
        }
        self.bump_and_spawn_local_bg(
            false,
            |s| &mut s.notebook_load_gen,
            |s| s.notebook_library_loading = true,
            |dir| {
                NotebookService::open_live(&dir)
                    .map(|svc| svc.snapshot())
                    .map_err(|e| e.to_string())
            },
            |s, loaded, cx| {
                s.notebook_library_loading = false;
                s.notebook_library_loaded = true;
                match loaded {
                    Ok(snap) => {
                        s.notebook_error_notice = None;
                        apply_notebook_snapshot(s, snap, None, cx);
                    }
                    Err(e) => {
                        s.notebook_error_notice =
                            Some(format!("Could not read local notebook library: {e}"))
                    }
                }
            },
            cx,
        );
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
            return self.update_local_ui(cx, |s| s.notebook_error_notice = Some(locked_msg.into()));
        }
        self.bump_and_spawn_local_bg(
            true,
            |s| &mut s.notebook_mutate_gen,
            |s| s.notebook_error_notice = None,
            work,
            |s, res, cx| match res {
                Ok((snap, doc, notice)) => {
                    s.notebook_library_loaded = true;
                    s.notebook_error_notice = None;
                    s.notebook_launch_notice = Some(notice);
                    apply_notebook_snapshot(s, snap, Some(doc.document_id), cx);
                }
                Err(e) => s.notebook_error_notice = Some(e),
            },
            cx,
        );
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
            move |dir| {
                let mut svc = NotebookService::open_live(&dir).map_err(|e| e.to_string())?;
                let doc = svc
                    .create_from_template(kind, None)
                    .map_err(|e| format!("Could not create notebook from template: {e}"))?;
                let msg = format!(
                    "Created saved marimo notebook '{}' ({} · rev {} · Network: Off).",
                    doc.title, doc.document_id, doc.local_document_revision
                );
                Ok((svc.snapshot(), doc, msg))
            },
        );
    }

    fn import_notebook_from_input(&self, cx: &mut Context<Self>) {
        let raw = read_input_trimmed(
            &local_ui_entity(&self.window_id, cx)
                .read(cx)
                .notebook_import_path_input,
            cx,
        );
        if raw.is_empty() {
            return self.update_local_ui(cx, |s| {
                s.notebook_error_notice =
                    Some("Enter a local .ipynb or .py file path to import.".into())
            });
        }
        self.run_notebook_mutation(
            "Unlock Cloak before importing a local notebook.",
            cx,
            move |dir| {
                let (snap, doc) = import_local_notebook_file(&dir, Path::new(&raw))?;
                let warn = if doc.conversion_warnings.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", doc.conversion_warnings.join("; "))
                };
                let msg = format!(
                    "Imported '{}' ({} · SourceOnly read-only preview){warn}.",
                    doc.title, doc.document_id
                );
                Ok((snap, doc, msg))
            },
        );
    }

    fn update_selected_notebook_runtime(
        &self,
        doc_id: String,
        expected_rev: u64,
        rk: NotebookRuntimeKind,
        trust: NotebookTrustLevel,
        cx: &mut Context<Self>,
    ) {
        let s = self.session.read(cx);
        let (profile, offline) = (s.security_profile, s.offline_session_enforced);
        self.run_notebook_mutation(
            "Unlock Cloak before changing notebook runtime settings.",
            cx,
            move |dir| {
                let mut svc = open_checked_notebook(&dir, &doc_id, expected_rev, "while updating")?;
                let doc = svc
                    .set_trust_and_runtime(
                        &doc_id,
                        trust,
                        rk,
                        NotebookNetworkPolicy::Off,
                        profile,
                        offline,
                    )
                    .map_err(|e| e.to_string())?;
                let msg = format!(
                    "Updated '{}' runtime to {} ({:?} · Network: Off).",
                    doc.title,
                    runtime_kind_label(doc.runtime_kind),
                    doc.trust_state
                );
                Ok((svc.snapshot(), doc, msg))
            },
        );
    }

    fn resolve_notebook_proposal(
        &self,
        doc_id: String,
        expected_rev: u64,
        prop_id: String,
        commit: bool,
        cx: &mut Context<Self>,
    ) {
        self.run_notebook_mutation(
            "Unlock Cloak before reviewing proposed cell edits.",
            cx,
            move |dir| {
                let mut svc =
                    open_checked_notebook(&dir, &doc_id, expected_rev, "before review completed")?;
                let doc = if commit {
                    svc.commit_cell_edits(&doc_id, &prop_id, false)
                } else {
                    svc.dismiss_cell_edit(&doc_id, &prop_id)
                }
                .map_err(|e| e.to_string())?;
                let msg = format!(
                    "{} proposed cell edit on '{}' (rev {}).",
                    pick(commit, "Committed", "Dismissed"),
                    doc.title,
                    doc.local_document_revision
                );
                Ok((svc.snapshot(), doc, msg))
            },
        );
    }

    fn open_notebook_in_external_browser_checked(&self, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.update_local_ui(cx, |s| {
                s.notebook_error_notice =
                    Some("Unlock Cloak before opening a local notebook session.".into())
            });
        }
        let Some(doc) = local_ui_entity(&self.window_id, cx)
            .read(cx)
            .selected_notebook_doc()
            .cloned()
        else {
            return self.update_local_ui(cx, |s| {
                s.notebook_launch_notice = None;
                s.notebook_error_notice = Some(
                    "Templates are unsaved read-only previews. Create or select a saved local \
                     notebook first."
                        .into(),
                );
            });
        };
        let s = self.session.read(cx);
        let (profile, offline) = (s.security_profile, s.offline_session_enforced);
        let exp_gen = local_ui_entity(&self.window_id, cx).update(cx, |s, _| {
            s.notebook_launch_gen = s.notebook_launch_gen.saturating_add(1);
            s.notebook_error_notice = None;
            s.notebook_launch_gen
        });
        self.spawn_local_bg_guarded(
            (|s| &mut s.notebook_launch_gen, exp_gen),
            |s| !s.locked,
            move |dir| check_notebook_external_launch_readiness(&dir, &doc, profile, offline),
            |s, check, _| match check {
                Ok(url) => {
                    s.notebook_error_notice = None;
                    s.notebook_launch_notice = Some(format!(
                        "Verified live loopback marimo session at {url} and opened in external \
                         browser."
                    ));
                    Some(url)
                }
                Err(reason) => {
                    s.notebook_launch_notice = None;
                    s.notebook_error_notice = Some(reason);
                    None
                }
            },
            |_, open_url, cx| {
                if let Some(url) = open_url {
                    cx.open_url(&url);
                }
            },
            cx,
        );
    }

    fn render_selected_notebook_panel(
        &self,
        doc: &NotebookDocument,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let rev = doc.local_document_revision;
        let rt_btns = row_wrap().children(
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
                (NotebookRuntimeKind::Wasm, NotebookTrustLevel::Wasm, "WASM"),
            ]
            .into_iter()
            .enumerate()
            .map(|(ix, (rk, trust, lbl))| {
                let id_c = doc.document_id.clone();
                view_choice(
                    format!("nb-runtime-opt-{ix}"),
                    lbl,
                    doc.runtime_kind == rk && trust_allows_runtime(doc.trust_state, rk),
                    move |t, cx| {
                        t.update_selected_notebook_runtime(id_c.clone(), rev, rk, trust, cx)
                    },
                    cx,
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
                quiet_value(format!("rev {rev}"), cx),
                cx,
            ),
            row_sub(
                "Runtime & Trust Boundary (Network: Off)",
                format!(
                    "Current: {:?} / {} · explicitly approve a runtime before external launch.",
                    doc.trust_state,
                    runtime_kind_label(doc.runtime_kind)
                ),
                rt_btns,
                cx,
            ),
        ];
        if let Some(prop) = doc.proposed_edits.iter().find(|p| !p.committed) {
            let (dc, pc, dd, pd) = (
                doc.document_id.clone(),
                prop.proposal_id.clone(),
                doc.document_id.clone(),
                prop.proposal_id.clone(),
            );
            let acts = btn_pair(
                view_btn(
                    "nb-commit-proposal-btn",
                    "Commit Edit",
                    Btn::Primary,
                    locked,
                    move |t, cx| t.resolve_notebook_proposal(dc.clone(), rev, pc.clone(), true, cx),
                    cx,
                ),
                view_btn(
                    "nb-dismiss-proposal-btn",
                    "Dismiss",
                    Btn::Ghost,
                    locked,
                    move |t, cx| {
                        t.resolve_notebook_proposal(dd.clone(), rev, pd.clone(), false, cx)
                    },
                    cx,
                ),
            );
            rows.push(row_sub(
                format!(
                    "Pending Cell Edit · {} ({})",
                    prop.cell_id, prop.proposed_by
                ),
                prop.rationale.clone(),
                acts,
                cx,
            ));
        }
        grouped_rows("notebooks-selected-meta-group", rows, cx)
    }

    pub(crate) fn render_local_notebooks_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_content_tools_observers(cx);
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let mode = ui_ent.read(cx).break_ui_mode;
        if mode == BreakUiMode::Normal {
            self.sync_notebooks_readonly(false, cx);
        }
        let locked = self.session.read(cx).locked;
        let diff_state = ui_ent.update(cx, |st, cx| st.ensure_notebook_diff(cx));
        let st = ui_ent.read(cx);
        let saved_docs = if mode == BreakUiMode::Empty {
            Vec::new()
        } else {
            st.notebook_library_snapshot
                .as_ref()
                .map(|s| s.notebooks.clone())
                .unwrap_or_default()
        };
        let sel_doc = (mode != BreakUiMode::Empty)
            .then(|| st.selected_notebook_doc().cloned())
            .flatten();
        let (sel_tpl, diff_mode, diff_label, launch_note, err_note, import_in) = (
            st.notebook_selected_id.clone(),
            st.notebook_diff_mode,
            st.notebook_diff_label.clone(),
            st.notebook_launch_notice.clone(),
            st.notebook_error_notice.clone(),
            st.notebook_import_path_input.clone(),
        );
        let diff_toggle = h_flex()
            .flex_shrink_0()
            .gap_1()
            .children(
                [
                    (DiffMode::Unified, "nb-diff-unified", "Unified"),
                    (DiffMode::Split, "nb-diff-split", "Split"),
                ]
                .into_iter()
                .map(|(m, id, lbl)| {
                    view_choice(
                        id,
                        lbl,
                        diff_mode == m,
                        move |t, cx| t.update_notebook_diff_ui(|s| s.notebook_diff_mode = m, cx),
                        cx,
                    )
                }),
            )
            .into_any_element();
        let hdr_actions = row_wrap()
            .child(view_btn(
                "notebook-reload-btn",
                "Reload Library",
                Btn::Ghost,
                locked,
                |t, cx| t.sync_notebooks_readonly(true, cx),
                cx,
            ))
            .child(view_btn(
                "notebook-create-template-btn",
                "Save Template to Library",
                Btn::Ghost,
                locked,
                |t, cx| t.create_notebook_from_selected_template(cx),
                cx,
            ))
            .child(view_btn(
                "notebook-launch-external-btn",
                "Open in External Browser",
                Btn::Primary,
                locked,
                |t, cx| t.open_notebook_in_external_browser_checked(cx),
                cx,
            ))
            .into_any_element();

        let saved_list = if saved_docs.is_empty() {
            render_empty_state(
                "notebooks-saved-empty",
                "No saved local notebooks on disk yet",
                "Preview a template below and click Save Template to Library, or import an existing .ipynb / .py file.",
                None,
                cx,
            )
            .into_any_element()
        } else {
            let active_id = sel_doc.as_ref().map(|d| d.document_id.as_str());
            let rows: Vec<AnyElement> = saved_docs
                .iter()
                .map(|doc| {
                    let is_sel = active_id == Some(doc.document_id.as_str());
                    let (did, rev) = (doc.document_id.clone(), doc.local_document_revision);
                    let pend = doc.proposed_edits.iter().filter(|p| !p.committed).count();
                    let p_tag = if pend > 0 {
                        format!(" · {} pending", human_plural(pend, "edit", "edits"))
                    } else {
                        String::new()
                    };
                    let sel_b = view_choice(
                        format!("nb-select-doc-{}", doc.document_id),
                        pick(is_sel, "Selected", "Inspect"),
                        is_sel,
                        move |t, cx| {
                            t.update_notebook_diff_ui(
                                |s| {
                                    s.notebook_selected_doc_id = Some(did.clone());
                                    s.notebook_selected_revision = rev;
                                },
                                cx,
                            );
                        },
                        cx,
                    );
                    selectable_row(
                        format!("nb-doc-meta-{}", doc.document_id),
                        format!("{} (rev {rev}{p_tag})", doc.title),
                        format!(
                            "{} · {:?} · {} · {} cells",
                            doc.document_id,
                            doc.trust_state,
                            runtime_kind_label(doc.runtime_kind),
                            doc.cells.len()
                        ),
                        true,
                        sel_b,
                        cx,
                    )
                })
                .collect();
            grouped_rows("notebooks-saved-group", rows, cx).into_any_element()
        };

        local_page_shell("local-notebooks-page")
            .child(page_header(
                format!("Notebooks · marimo {PINNED_MARIMO_VERSION} (Python {PINNED_PYTHON_VERSION})"),
                Some(
                    "Inspect real saved marimo notebooks and pending cell edits inline via GPUI \
                     Diff; live sessions open only in an external browser when a loopback server \
                     is verified ready (never an inline webview)."
                        .into(),
                ),
                Some(hdr_actions),
                cx,
            ))
            .child(banner(
                NoticeTone::Neutral,
                "External Browser Execution Boundary",
                MARIMO_SANDBOX_HONESTY_NOTICE,
                cx,
            ))
            .when_some(err_note, |el, msg| {
                el.child(bordered_alert_card(
                    None,
                    NoticeTone::SecurityOrange,
                    "Notebook Runtime / Action Notice",
                    "notebook-error-notice-text",
                    msg,
                    None,
                    cx,
                ))
            })
            .when_some(launch_note, |el, msg| el.child(banner(NoticeTone::InfoBlue, "Notebook Library", msg, cx)))
            .child(input_bar(
                "notebook-import-path-input",
                import_in.as_ref(),
                view_btn("notebook-import-btn", "Import .ipynb / .py", Btn::Ghost, locked, |t, cx| t.import_notebook_from_input(cx), cx),
            ))
            .child(section_sub(
                format!("Saved Local Notebooks ({})", human_plural(saved_docs.len(), "notebook", "notebooks")),
                "Read-only snapshot from NotebookService; zero fabricated notebooks when disk is empty.",
                cx,
            ))
            .child(saved_list)
            .when_some(sel_doc.as_ref(), |el, doc| el.child(self.render_selected_notebook_panel(doc, locked, cx)))
            .child(section_sub(
                "Template Previews (Unsaved — Read-Only)",
                "Select a template to preview its real generated marimo source before saving to your library.",
                cx,
            ))
            .child(wrap_bar().gap_1p5().children(notebook_template_catalog().into_iter().map(|tpl| {
                let slug = tpl.id.to_ascii_lowercase();
                let active = sel_doc.is_none() && sel_tpl == slug;
                let slug_c = slug.clone();
                view_choice(
                    format!("notebook-tpl-{slug}"),
                    tpl.title,
                    active,
                    move |t, cx| {
                        t.update_notebook_diff_ui(
                            |s| {
                                s.notebook_selected_doc_id = None;
                                s.notebook_selected_id = slug_c.clone();
                            },
                            cx,
                        );
                    },
                    cx,
                )
            })))
            .child(header_bar(
                if diff_label.is_empty() { format!("Template Preview (unsaved) · {sel_tpl}.py") } else { diff_label },
                Some("Authoritative marimo source & cell-edit diff powered by cloak_core::notebooks.".into()),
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
}
