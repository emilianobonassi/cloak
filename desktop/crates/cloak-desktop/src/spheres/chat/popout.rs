//! Secondary GPUI Pop-Out Chat window (`⌘⇧P / Ctrl+Shift+P` + sidebar/toolbar toggle),
//! strictly bound to a single `thread_id` with per-thread draft, scroll position, save-history
//! control, single-stream `Stop` authority, atomic frame persistence, and unconditional teardown
//! on thread delete or session lock (`PRD §4`, `0.11.5` `AppDelegate+Windows.swift` parity).

use super::saved_work::{CloseWindow, SavedWork};
use crate::state::CloakSphere;
use crate::window_frame::{
    POPOUT_WINDOW_FRAME, PersistedWindowFrame, attach_window_frame_debounced_quit,
    default_window_bounds, load_clamped_window_bounds, save_window_frame_atomic,
};
use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::{
    AgentRunState, ConversationThread, DesktopService, EventSubscriber, WorkspaceMessage,
};
use cloak_ui_kit::{
    NoticeTone, PrivacyBadgeTone, end_truncate, middle_truncate, notice_banner, privacy_pill,
};
use gpui_kit::base::{SelectableText, StyledExt as _};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    message_scroller::{MessageScroller, MessageScrollerState},
    text::TextView,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Shared command enum wired from BOTH toolbar/sidebar buttons and the `pop_out_chat` shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PopOutCommand {
    PopOutOrFocus(String),
    Dock(String),
    ToggleActive,
}

struct PopOutEntry {
    handle: AnyWindowHandle,
    window_id: WindowId,
    view: WeakEntity<PopOutChatWindow>,
    parent_window: WeakEntity<WorkspaceWindow>,
    parent_handle: AnyWindowHandle,
    pending_dock: bool,
    last_frame: Option<PersistedWindowFrame>,
    frame_data_dir: Option<PathBuf>,
    _close_sub: Subscription,
}

struct PopOutLaunchSpec {
    service: DesktopService,
    thread_id: String,
    parent_window_id: String,
    parent_entity: WeakEntity<WorkspaceWindow>,
    parent_handle: AnyWindowHandle,
    initial_scroll: Option<ListOffset>,
    frame_data_dir: Option<PathBuf>,
}

#[derive(Default)]
struct PopOutChatGlobal {
    entries: BTreeMap<String, PopOutEntry>,
    opening_threads: BTreeMap<String, u64>,
    next_open_seq: u64,
    lock_generation: u64,
    quitting: bool,
    main_scroll_tops: BTreeMap<String, ListOffset>,
}

impl Global for PopOutChatGlobal {}

impl PopOutChatGlobal {
    fn ensure(cx: &mut App) {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
            cx.on_app_quit(|cx| {
                if cx.has_global::<Self>() {
                    cx.update_global::<Self, _>(|g, _| {
                        g.quitting = true;
                        for e in g.entries.values_mut() {
                            e.pending_dock = false;
                        }
                    });
                }
                async {}
            })
            .detach();
        }
    }
}

pub(super) fn set_pending_dock(thread_id: &str, pending: bool, cx: &mut App) {
    if cx.has_global::<PopOutChatGlobal>() {
        cx.update_global::<PopOutChatGlobal, _>(|g, _| {
            if let Some(e) = g.entries.get_mut(thread_id) {
                e.pending_dock = pending;
            }
        });
    }
}

fn ensure_main_window_for_dock(service: &DesktopService, tid: &str, cx: &mut App) -> bool {
    if crate::workspace::pick_live_workspace_target(cx).is_none()
        && service.snapshot().is_ok_and(|s| !s.locked)
        && service.workspace_thread_by_id(tid).is_some()
    {
        let _ = service.workspace_select_thread(tid);
        crate::workspace::dispatch_tray_action_on_app(cloak_platform::TrayAction::OpenChat, cx);
        return true;
    }
    false
}

/// Returns `true` when `closed_id` is a pop-out chat window closing because it is docking back
/// into the main window (so non-macOS `on_window_closed` does not quit before reopening Chat).
pub fn has_pending_dock_for_window(closed_id: WindowId, cx: &App) -> bool {
    cx.try_global::<PopOutChatGlobal>().is_some_and(|g| {
        g.entries
            .values()
            .any(|e| e.window_id == closed_id && e.pending_dock)
    })
}

fn focus_thread_in_main_deferred(
    service: DesktopService,
    fallback_handle: AnyWindowHandle,
    fallback_entity: WeakEntity<WorkspaceWindow>,
    tid: String,
    cx: &mut App,
) {
    cx.defer(move |cx| {
        cx.activate(true);
        let target = crate::workspace::pick_live_workspace_target(cx).or_else(|| {
            fallback_entity
                .upgrade()
                .map(|_| (fallback_handle, fallback_entity))
        });
        let Some((main_handle, main_entity)) = target else {
            let _ = ensure_main_window_for_dock(&service, &tid, cx);
            return;
        };
        let _ = cx.update_window(main_handle, |_, main_win, cx| {
            let _ = main_entity.update(cx, |ws, cx| {
                if ws.session.read(cx).locked || ws.service.workspace_thread_by_id(&tid).is_none() {
                    return;
                }
                main_win.activate_window();
                let prev_active = ws.service.workspace_agent_snapshot().active_thread_id;
                if prev_active != tid {
                    ws.saved_work.update(cx, |e, cx| e.sync(main_win, cx));
                    let _ = ws.service.workspace_select_thread(&tid);
                    ws.bind_chat_thread(&tid, main_win, cx);
                }
                ws.dismiss_command_wheel(main_win, cx);
                ws.dismiss_quick_bar(main_win, cx);
                ws.select_sphere(CloakSphere::Chat, main_win, cx);
                cx.notify();
            });
        });
    });
}

/// Returns `true` when `thread_id` currently owns a live pop-out chat window.
pub(crate) fn is_thread_popped_out(thread_id: &str, cx: &App) -> bool {
    cx.try_global::<PopOutChatGlobal>()
        .is_some_and(|g| g.entries.contains_key(thread_id))
}

/// Returns `true` when a live pop-out chat window (matching `thread_id`, if provided) is active.
pub(crate) fn is_popout_chat_focused(thread_id: Option<&str>, cx: &App) -> bool {
    let Some(active) = cx.active_window() else {
        return false;
    };
    let Some(g) = cx.try_global::<PopOutChatGlobal>() else {
        return false;
    };
    match thread_id {
        Some(tid) => g.entries.get(tid).is_some_and(|e| e.handle == active),
        None => g.entries.values().any(|e| e.handle == active),
    }
}

/// Records main Chat's latest live scroll position for `thread_id` so Pop Out opens at the
/// exact same message offset.
pub(crate) fn record_main_scroll_top(thread_id: &str, offset: ListOffset, cx: &mut App) {
    if thread_id.is_empty() {
        return;
    }
    PopOutChatGlobal::ensure(cx);
    cx.update_global::<PopOutChatGlobal, _>(|g, _| {
        g.main_scroll_tops.insert(thread_id.to_owned(), offset);
    });
}

/// If any live pop-out chat window currently has OS window focus, docks THAT pop-out cleanly back
/// into the main window and returns `true` (used by native global hotkey dispatch for `pop_out_chat`).
pub(crate) fn dock_focused_popout_if_active(cx: &mut App) -> bool {
    if !cx.has_global::<PopOutChatGlobal>() {
        return false;
    }
    let candidates: Vec<(AnyWindowHandle, WeakEntity<PopOutChatWindow>)> = cx
        .global::<PopOutChatGlobal>()
        .entries
        .values()
        .map(|e| (e.handle, e.view.clone()))
        .collect();
    for (handle, view) in candidates {
        let docked = cx
            .update_window(handle, |_, win, cx| {
                if win.is_window_active() {
                    view.update(cx, |v, cx| {
                        if !v.service.snapshot().is_ok_and(|s| !s.locked) {
                            return false;
                        }
                        v.dock_self(win, cx);
                        true
                    })
                    .unwrap_or(false)
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if docked {
            return true;
        }
    }
    false
}

/// Closes any pop-out window bound to `thread_id` (e.g. immediately when a thread is deleted).
pub(crate) fn close_popout_for_thread(thread_id: &str, cx: &mut App) {
    if !cx.has_global::<PopOutChatGlobal>() {
        return;
    }
    let removed = cx.update_global::<PopOutChatGlobal, _>(|g, _| {
        g.opening_threads.remove(thread_id);
        g.main_scroll_tops.remove(thread_id);
        g.entries.remove(thread_id)
    });
    if let Some(entry) = removed {
        if let (Some(dir), Some(frame)) = (&entry.frame_data_dir, &entry.last_frame) {
            save_window_frame_atomic(dir, POPOUT_WINDOW_FRAME, frame);
        }
        let handle = entry.handle;
        let parent = entry.parent_window;
        cx.defer(move |cx| {
            let _ = cx.update_window(handle, |_, window, _| {
                window.remove_window();
            });
            let _ = parent.update(cx, |_, cx| cx.notify());
        });
    }
}

/// Synchronously clears dialogs, sheets, notifications, focus, and cached GPU/AccessKit
/// content for a locked window — even when occluded on macOS (where GPUI stops the display
/// link) or when a dialog has a non-zero exit transition.
pub(crate) fn flush_locked_window_surface(window: &mut Window, cx: &mut App) {
    let prev_reduce = cx.reduce_motion();
    cx.set_reduce_motion(true);
    window.set_window_title("Cloak");
    window.close_sheet(cx);
    window.clear_notifications(cx);
    window.close_all_dialogs(cx);
    // Drop focus AFTER close_all_dialogs because it restores the prior focus handle.
    window.blur(cx);
    window.refresh();
    window.draw(cx).clear(cx);
    cx.set_reduce_motion(prev_reduce);
}

/// Defers a synchronous lock-surface flush across every open window while `service` is locked
/// (call only on an unlocked -> locked transition so later locked Quit dialogs stay open).
pub fn flush_all_locked_windows(service: DesktopService, cx: &mut App) {
    cx.defer(move |cx| {
        if service.snapshot().is_ok_and(|s| !s.locked) {
            return;
        }
        let handles = cx.windows();
        for handle in handles {
            let popout_view = cx.try_global::<PopOutChatGlobal>().and_then(|g| {
                g.entries
                    .values()
                    .find(|e| e.window_id == handle.window_id())
                    .and_then(|e| e.view.upgrade())
            });
            if let Some(ref view) = popout_view
                && view.read(cx).locked_flushed
            {
                continue;
            }
            let _ = cx.update_window(handle, |_, window, cx| {
                if let Some(ref view) = popout_view {
                    view.update(cx, |v, cx| {
                        v.last_title = "Cloak".into();
                        v.locked_flushed = true;
                        cx.notify();
                    });
                }
                flush_locked_window_surface(window, cx);
            });
        }
    });
}

/// Hides pop-out windows that still hold unsaved local work and closes the rest on lock.
pub fn close_all_popouts_for_lock(cx: &mut App) {
    if !cx.has_global::<PopOutChatGlobal>() {
        return;
    }
    let (to_close, to_hide): (
        Vec<PopOutEntry>,
        Vec<(AnyWindowHandle, WeakEntity<PopOutChatWindow>)>,
    ) = cx.update_global::<PopOutChatGlobal, _>(|g, cx| {
        g.lock_generation = g.lock_generation.saturating_add(1);
        g.opening_threads.clear();
        let all = std::mem::take(&mut g.entries);
        let mut close = Vec::new();
        let mut hide = Vec::new();
        for (tid, entry) in all {
            let keep = entry
                .view
                .upgrade()
                .is_some_and(|v| v.read(cx).editor.read(cx).has_local_work(cx));
            if keep {
                hide.push((entry.handle, entry.view.clone()));
                g.entries.insert(tid, entry);
            } else {
                close.push(entry);
            }
        }
        (close, hide)
    });
    if to_close.is_empty() && to_hide.is_empty() {
        return;
    }
    cx.defer(move |cx| {
        for (handle, view) in to_hide {
            let _ = cx.update_window(handle, |_, window, cx| {
                let mut should_flush = false;
                let _ = view.update(cx, |v, cx| {
                    if v.service.snapshot().is_ok_and(|s| !s.locked) {
                        return;
                    }
                    if !v.locked_flushed || v.last_title != "Cloak" {
                        v.last_title = "Cloak".into();
                        v.locked_flushed = true;
                        should_flush = true;
                        cx.notify();
                    }
                });
                if should_flush {
                    flush_locked_window_surface(window, cx);
                }
            });
        }
        for entry in to_close {
            if let (Some(dir), Some(frame)) = (&entry.frame_data_dir, &entry.last_frame) {
                save_window_frame_atomic(dir, POPOUT_WINDOW_FRAME, frame);
            }
            let _ = entry.view.update(cx, |v, _| v.closed_cleanly = true);
            let _ = cx.update_window(entry.handle, |_, window, _| {
                window.remove_window();
            });
            let _ = entry.parent_window.update(cx, |_, cx| cx.notify());
        }
    });
}

/// ONE shared Pop Out / Dock action invoked by toolbar/sidebar buttons and `⌘⇧P / Ctrl+Shift+P`.
pub(crate) fn execute_popout_command(
    workspace: &mut WorkspaceWindow,
    cmd: PopOutCommand,
    window: &mut Window,
    cx: &mut Context<WorkspaceWindow>,
) -> bool {
    if workspace.session.read(cx).locked {
        return false;
    }
    let ws_snap = workspace.service.workspace_agent_snapshot();
    let target_cmd = match cmd {
        PopOutCommand::ToggleActive => {
            if ws_snap.active_thread_id.is_empty() {
                return false;
            }
            if is_thread_popped_out(&ws_snap.active_thread_id, cx) {
                PopOutCommand::Dock(ws_snap.active_thread_id)
            } else {
                PopOutCommand::PopOutOrFocus(ws_snap.active_thread_id)
            }
        }
        other => other,
    };

    match target_cmd {
        PopOutCommand::Dock(thread_id) => dock_thread_from_main(workspace, &thread_id, window, cx),
        PopOutCommand::PopOutOrFocus(thread_id) => {
            popout_or_focus_thread(workspace, &thread_id, window, cx)
        }
        PopOutCommand::ToggleActive => false,
    }
}

fn dock_thread_from_main(
    workspace: &mut WorkspaceWindow,
    thread_id: &str,
    main_window: &mut Window,
    cx: &mut Context<WorkspaceWindow>,
) -> bool {
    if !cx.has_global::<PopOutChatGlobal>() {
        return false;
    }
    let target_opt = cx
        .try_global::<PopOutChatGlobal>()
        .and_then(|g| g.entries.get(thread_id).map(|e| (e.handle, e.view.clone())));
    let Some((handle, view)) = target_opt else {
        return false;
    };
    let mut latest_frame: Option<PersistedWindowFrame> = None;
    let can_close = cx
        .update_window(handle, |_, pop_win, cx| {
            let allow = view
                .update(cx, |v, cx| {
                    v.editor.update(cx, |e, cx| e.close_for_dock(pop_win, cx))
                })
                .unwrap_or(true);
            if allow {
                latest_frame = PersistedWindowFrame::capture_windowed(pop_win, cx);
                let _ = view.update(cx, |v, _| {
                    v.closed_cleanly = true;
                    v._stream_task = None;
                });
                pop_win.remove_window();
            } else {
                pop_win.activate_window();
            }
            allow
        })
        .unwrap_or(true);
    if !can_close {
        return false;
    }
    if let Some(entry) = cx.update_global::<PopOutChatGlobal, _>(|g, _| g.entries.remove(thread_id))
        && let (Some(dir), Some(frame)) = (
            entry.frame_data_dir.as_ref(),
            latest_frame.as_ref().or(entry.last_frame.as_ref()),
        )
    {
        save_window_frame_atomic(dir, POPOUT_WINDOW_FRAME, frame);
    }
    let prev_active = workspace
        .service
        .workspace_agent_snapshot()
        .active_thread_id;
    let same_active = prev_active == thread_id;
    if !same_active {
        workspace
            .saved_work
            .update(cx, |e, cx| e.sync(main_window, cx));
        let _ = workspace.service.workspace_select_thread(thread_id);
        workspace.bind_chat_thread(thread_id, main_window, cx);
    }
    workspace.select_sphere(CloakSphere::Chat, main_window, cx);
    main_window.activate_window();
    cx.notify();
    true
}

fn popout_or_focus_thread(
    workspace: &mut WorkspaceWindow,
    thread_id: &str,
    main_window: &mut Window,
    cx: &mut Context<WorkspaceWindow>,
) -> bool {
    if thread_id.is_empty()
        || workspace
            .service
            .workspace_thread_by_id(thread_id)
            .is_none()
    {
        return false;
    }
    PopOutChatGlobal::ensure(cx);
    if let Some(existing_handle) = cx
        .global::<PopOutChatGlobal>()
        .entries
        .get(thread_id)
        .map(|e| e.handle)
    {
        if cx
            .update_window(existing_handle, |_, win, _| {
                win.activate_window();
            })
            .is_ok()
        {
            return true;
        }
        cx.update_global::<PopOutChatGlobal, _>(|g, _| {
            if g.entries
                .get(thread_id)
                .is_some_and(|e| e.handle == existing_handle)
            {
                g.entries.remove(thread_id);
            }
        });
    }

    let (already_opening, open_seq, lock_gen, initial_scroll) = cx
        .update_global::<PopOutChatGlobal, _>(|g, _| {
            if g.quitting || g.opening_threads.contains_key(thread_id) {
                return (
                    true,
                    0,
                    g.lock_generation,
                    g.main_scroll_tops.get(thread_id).copied(),
                );
            }
            g.next_open_seq = g.next_open_seq.saturating_add(1);
            let seq = g.next_open_seq;
            g.opening_threads.insert(thread_id.to_owned(), seq);
            (
                false,
                seq,
                g.lock_generation,
                g.main_scroll_tops.get(thread_id).copied(),
            )
        });
    if already_opening {
        return true;
    }

    // Flush main Chat composer draft before detaching ONLY when Chat has been visited or the
    // composer holds non-empty text (never clobber a persisted/Work draft with pre-visit `""`).
    let active_now = workspace
        .service
        .workspace_agent_snapshot()
        .active_thread_id;
    if active_now == thread_id {
        workspace
            .saved_work
            .update(cx, |e, cx| e.sync(main_window, cx));
    }

    let thread_title = workspace
        .service
        .workspace_thread_by_id(thread_id)
        .map(|t| t.title.clone())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Cloak Chat".into());

    let interactive = !cfg!(test) && !workspace.service.is_fixture_mode();
    let frame_data_dir = interactive.then(|| workspace.service.data_dir());
    let (display_id, window_bounds) = frame_data_dir
        .as_deref()
        .map(|dir| load_clamped_window_bounds(dir, POPOUT_WINDOW_FRAME, cx))
        .unwrap_or_else(|| default_window_bounds(POPOUT_WINDOW_FRAME, cx));

    let svc = workspace.service.clone();
    let tid = thread_id.to_owned();
    let parent_win_id = workspace.window_id.clone();
    let parent_entity = cx.weak_entity();
    let parent_handle = main_window.window_handle();

    let tid_for_view = tid.clone();
    let parent_for_view = parent_entity.clone();
    let parent_win_id_view = parent_win_id.clone();
    let svc_for_view = svc.clone();
    let frame_dir_for_view = frame_data_dir.clone();

    let open_task = gpui_kit::open_window(
        WindowOptions {
            display_id,
            window_bounds: Some(window_bounds),
            window_min_size: Some(POPOUT_WINDOW_FRAME.min_size()),
            titlebar: Some(TitlebarOptions {
                title: Some(format!("Cloak · {}", end_truncate(&thread_title, 44)).into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        cx,
        move |window, cx| {
            cx.new(|cx| {
                PopOutChatWindow::new(
                    PopOutLaunchSpec {
                        service: svc_for_view,
                        thread_id: tid_for_view,
                        parent_window_id: parent_win_id_view,
                        parent_entity: parent_for_view,
                        parent_handle,
                        initial_scroll,
                        frame_data_dir: frame_dir_for_view,
                    },
                    window,
                    cx,
                )
            })
        },
    );

    cx.spawn(async move |_weak, cx| {
        let opened = open_task.await;
        cx.update(|cx| {
            PopOutChatGlobal::ensure(cx);
            let (stale_gen, quitting_now, seq_matches) =
                cx.update_global::<PopOutChatGlobal, _>(|g, _| {
                    let matches = g.opening_threads.get(&tid).copied() == Some(open_seq);
                    if matches {
                        g.opening_threads.remove(&tid);
                    }
                    (g.lock_generation != lock_gen, g.quitting, matches)
                });
            let still_exists = svc.workspace_thread_by_id(&tid).is_some();
            let locked_now = svc.snapshot().map_or(true, |s| s.locked);
            let Ok((win_handle, view_entity)) = opened else {
                return;
            };
            if stale_gen || quitting_now || !seq_matches || !still_exists || locked_now {
                let _ = cx.update_window(win_handle, |_, w, _| {
                    w.remove_window();
                });
                return;
            }
            if !cx.windows().contains(&win_handle) {
                return;
            }
            let Ok((initial_frame, already_closed)) = cx.update_window(win_handle, |_, w, cx| {
                (
                    PersistedWindowFrame::capture_windowed(w, cx),
                    view_entity.read(cx).closed_cleanly,
                )
            }) else {
                return;
            };
            if already_closed {
                return;
            }
            let live_win_id = win_handle.window_id();
            let tid_close = tid.clone();
            let svc_close = svc.clone();
            let parent_close = parent_entity.clone();
            let close_sub = cx.on_window_closed(move |cx, closed_id| {
                if closed_id == live_win_id && cx.has_global::<PopOutChatGlobal>() {
                    let (removed, quitting) = cx.update_global::<PopOutChatGlobal, _>(|g, _| {
                        let matches = g
                            .entries
                            .get(&tid_close)
                            .is_some_and(|e| e.window_id == closed_id);
                        let entry = if matches {
                            g.entries.remove(&tid_close)
                        } else {
                            None
                        };
                        (entry, g.quitting)
                    });
                    if let Some(entry) = removed {
                        if let (Some(dir), Some(frame)) = (&entry.frame_data_dir, &entry.last_frame)
                        {
                            save_window_frame_atomic(dir, POPOUT_WINDOW_FRAME, frame);
                        }
                        if entry.pending_dock && !quitting {
                            if !ensure_main_window_for_dock(&svc_close, &tid_close, cx) {
                                focus_thread_in_main_deferred(
                                    svc_close.clone(),
                                    entry.parent_handle,
                                    entry.parent_window,
                                    tid_close.clone(),
                                    cx,
                                );
                            }
                        } else {
                            let par = parent_close.clone();
                            cx.defer(move |cx| {
                                if par.update(cx, |_, cx| cx.notify()).is_err()
                                    && let Some(live) = crate::workspace::any_workspace_entity(cx)
                                {
                                    live.update(cx, |_, cx| cx.notify());
                                }
                            });
                        }
                    }
                }
            });
            cx.update_global::<PopOutChatGlobal, _>(|g, _| {
                g.entries.insert(
                    tid.clone(),
                    PopOutEntry {
                        handle: win_handle,
                        window_id: live_win_id,
                        view: view_entity.downgrade(),
                        parent_window: parent_entity.clone(),
                        parent_handle,
                        pending_dock: false,
                        last_frame: initial_frame,
                        frame_data_dir,
                        _close_sub: close_sub,
                    },
                );
            });
            let _ = parent_entity.update(cx, |_, cx| cx.notify());
        });
    })
    .detach();

    true
}

/// Focused single-conversation secondary GPUI window strictly bound to `thread_id`.
struct PopOutChatWindow {
    service: DesktopService,
    thread_id: String,
    parent_window_id: String,
    parent_entity: WeakEntity<WorkspaceWindow>,
    parent_handle: AnyWindowHandle,
    frame_data_dir: Option<PathBuf>,
    closed_cleanly: bool,
    focus_handle: FocusHandle,
    editor: Entity<SavedWork>,
    last_title: String,
    locked_flushed: bool,
    scroller: Entity<MessageScrollerState>,
    scroller_count: usize,
    status_notice: Option<String>,
    subscriber: Arc<Mutex<EventSubscriber>>,
    _stream_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl PopOutChatWindow {
    fn new(spec: PopOutLaunchSpec, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let PopOutLaunchSpec {
            service,
            thread_id,
            parent_window_id,
            parent_entity,
            parent_handle,
            initial_scroll,
            frame_data_dir,
        } = spec;
        let initial_thread = service.workspace_thread_by_id(&thread_id);
        let initial_count = initial_thread.as_deref().map_or(0, |t| t.messages.len());
        let initial_title = initial_thread
            .as_deref()
            .map(|t| t.title.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Cloak Chat");
        let last_title = format!("Cloak · {}", end_truncate(initial_title, 44));

        let focus_handle = cx.focus_handle();
        let input = SavedWork::composer(window, cx);
        let editor =
            SavedWork::attach(service.clone(), input.clone(), &thread_id, true, window, cx);
        let scroller = cx.new(|cx| {
            let mut sc =
                MessageScrollerState::new(initial_count, cx).with_uniform_item_height(px(84.));
            if let Some(off) = initial_scroll
                && off.item_ix < initial_count
            {
                sc.scroll_to_offset(off, cx);
            } else if initial_count > 0 {
                sc.scroll_to_end(cx);
            }
            sc
        });

        let subscriber = service.subscribe(32);
        let wakeup_rx = subscriber
            .lock()
            .expect("popout subscriber lock")
            .wakeup_receiver();
        let my_handle = window.window_handle();
        let my_win_id = my_handle.window_id();
        let weak_close = cx.weak_entity();
        let close_sub = cx.on_window_closed(move |cx, closed_id| {
            if closed_id == my_win_id {
                let weak = weak_close.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, _| {
                        this._stream_task = None;
                    });
                });
            }
        });

        let bounds_sub = cx.observe_window_bounds(window, |this, window, cx| {
            if let Some(frame) = PersistedWindowFrame::capture_windowed(window, cx)
                && cx.has_global::<PopOutChatGlobal>()
            {
                let tid = this.thread_id.clone();
                cx.update_global::<PopOutChatGlobal, _>(|g, _| {
                    if let Some(e) = g.entries.get_mut(&tid) {
                        e.last_frame = Some(frame);
                    }
                });
            }
        });

        let weak_should_close = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak_should_close
                .update(cx, |this, cx| {
                    if !this.service.snapshot().is_ok_and(|s| !s.locked)
                        && this.editor.read(cx).has_local_work(cx)
                    {
                        return false;
                    }
                    set_pending_dock(&this.thread_id, false, cx);
                    let allow = this.editor.update(cx, |e, cx| e.close(window, cx));
                    if allow {
                        this.flush_before_os_close(window, cx);
                    }
                    allow
                })
                .unwrap_or(true)
        });

        let stream_task = cx.spawn(async move |weak_self, cx| {
            while wakeup_rx.recv().await.is_ok() {
                let keep_going = cx.update_window(my_handle, |_, window, cx| {
                    weak_self.update(cx, |this, cx| {
                        let _ = this.service.drain_subscriber(&this.subscriber);
                        let locked = this.service.snapshot().map_or(true, |s| s.locked);
                        let missing = this
                            .service
                            .workspace_thread_by_id(&this.thread_id)
                            .is_none();
                        if missing || (locked && !this.editor.read(cx).has_local_work(cx)) {
                            set_pending_dock(&this.thread_id, false, cx);
                            this._stream_task = None;
                            window.remove_window();
                            return false;
                        }
                        if locked && !this.locked_flushed {
                            this.last_title = "Cloak".into();
                            this.locked_flushed = true;
                            cx.defer_in(window, |_, win, cx| {
                                flush_locked_window_surface(win, cx);
                            });
                        }
                        cx.notify();
                        true
                    })
                });
                if !matches!(keep_going, Ok(Ok(true))) {
                    break;
                }
            }
        });

        let input_fh = input.focus_handle(cx);
        window.focus(&input_fh, cx);

        let mut subs = vec![close_sub, bounds_sub];
        if let Some(dir) = frame_data_dir.clone() {
            subs.extend(attach_window_frame_debounced_quit(
                dir,
                POPOUT_WINDOW_FRAME,
                window,
                cx,
            ));
        }
        Self {
            service,
            thread_id,
            parent_window_id,
            parent_entity,
            parent_handle,
            frame_data_dir,
            closed_cleanly: false,
            focus_handle,
            editor,
            last_title,
            locked_flushed: false,
            scroller,
            scroller_count: initial_count,
            status_notice: None,
            subscriber,
            _stream_task: Some(stream_task),
            _subs: subs,
        }
    }

    fn flush_before_os_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed_cleanly {
            return;
        }
        self.closed_cleanly = true;
        let current_frame = PersistedWindowFrame::capture_windowed(window, cx);
        let tid = self.thread_id.clone();
        let removed = if cx.has_global::<PopOutChatGlobal>() {
            cx.update_global::<PopOutChatGlobal, _>(|g, _| g.entries.remove(&tid))
        } else {
            None
        };
        let dir_opt = removed
            .as_ref()
            .and_then(|e| e.frame_data_dir.as_ref())
            .or(self.frame_data_dir.as_ref());
        let frame_opt =
            current_frame.or_else(|| removed.as_ref().and_then(|e| e.last_frame.clone()));
        if let (Some(dir), Some(frame)) = (dir_opt, frame_opt) {
            save_window_frame_atomic(dir, POPOUT_WINDOW_FRAME, &frame);
        }
        self._stream_task = None;
        let par = self.parent_entity.clone();
        cx.defer(move |cx| {
            if par.update(cx, |_, cx| cx.notify()).is_err()
                && let Some(live) = crate::workspace::any_workspace_entity(cx)
            {
                live.update(cx, |_, cx| cx.notify());
            }
        });
    }

    fn cancel_pending_review(&mut self, cx: &mut Context<Self>) {
        match self
            .service
            .workspace_cancel_pending_thread_review(&self.thread_id)
        {
            Ok(_) => {
                self.status_notice = Some("Request cancelled — nothing was sent.".into());
            }
            Err(err) => {
                self.status_notice = Some(err);
            }
        }
        cx.notify();
    }

    fn dock_self(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed_cleanly || !self.service.snapshot().is_ok_and(|s| !s.locked) {
            return;
        }
        if !self.editor.update(cx, |e, cx| e.close_for_dock(window, cx)) {
            return;
        }
        self.closed_cleanly = true;
        let current_frame = PersistedWindowFrame::capture_windowed(window, cx);
        let tid = self.thread_id.clone();
        let parent_entity = self.parent_entity.clone();
        let parent_handle = self.parent_handle;

        let removed = if cx.has_global::<PopOutChatGlobal>() {
            cx.update_global::<PopOutChatGlobal, _>(|g, _| g.entries.remove(&tid))
        } else {
            None
        };
        let dir_opt = removed
            .as_ref()
            .and_then(|e| e.frame_data_dir.as_ref())
            .or(self.frame_data_dir.as_ref());
        let frame_opt =
            current_frame.or_else(|| removed.as_ref().and_then(|e| e.last_frame.clone()));
        if let (Some(dir), Some(frame)) = (dir_opt, frame_opt) {
            save_window_frame_atomic(dir, POPOUT_WINDOW_FRAME, &frame);
        }

        let svc = self.service.clone();
        let reopened = ensure_main_window_for_dock(&svc, &tid, cx);
        self._stream_task = None;
        window.remove_window();

        if !reopened {
            focus_thread_in_main_deferred(svc, parent_handle, parent_entity, tid, cx);
        }
    }

    fn sync_scroller_count(&mut self, count: usize, cx: &mut Context<Self>) {
        if self.scroller_count == count {
            return;
        }
        let prev = self.scroller_count;
        self.scroller_count = count;
        self.scroller.update(cx, |sc, cx| {
            if count > prev && count - prev <= 16 {
                sc.append(count - prev, cx);
            } else {
                sc.reset(count, cx);
            }
        });
    }

    fn posture_badge(&self, thread: &ConversationThread) -> (String, PrivacyBadgeTone) {
        let snap = self.service.snapshot().ok();
        let offline = snap.as_ref().is_some_and(|s| s.offline_session_enforced);
        let profile = snap
            .as_ref()
            .map(|s| s.security_profile)
            .unwrap_or(SecurityProfile::LocalOnly);
        if offline {
            return ("Strict Offline".into(), PrivacyBadgeTone::LocalOnly);
        }
        if let Some(lock) = &thread.locked_route {
            let tone = if lock.is_cloud {
                PrivacyBadgeTone::PrivateCloud
            } else {
                PrivacyBadgeTone::LocalOnly
            };
            return (lock.privacy_label.clone(), tone);
        }
        match profile {
            SecurityProfile::LocalOnly => ("On this device".into(), PrivacyBadgeTone::LocalOnly),
            SecurityProfile::AnonCloud => {
                ("Anonymous cloud".into(), PrivacyBadgeTone::AnonymousTor)
            }
            SecurityProfile::PrivateCloud => {
                ("Cloud allowed".into(), PrivacyBadgeTone::PrivateCloud)
            }
        }
    }
}

impl Focusable for PopOutChatWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PopOutChatWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(frame) = PersistedWindowFrame::capture_windowed(window, cx)
            && cx.has_global::<PopOutChatGlobal>()
        {
            let tid = self.thread_id.clone();
            cx.update_global::<PopOutChatGlobal, _>(|g, _| {
                if let Some(e) = g.entries.get_mut(&tid) {
                    e.last_frame = Some(frame);
                }
            });
        }

        if !self.service.snapshot().is_ok_and(|s| !s.locked) {
            set_pending_dock(&self.thread_id, false, cx);
            if self.editor.read(cx).has_local_work(cx) {
                if !self.locked_flushed || self.last_title != "Cloak" {
                    self.last_title = "Cloak".into();
                    window.set_window_title("Cloak");
                    cx.defer_in(window, |this, win, cx| {
                        if this.service.snapshot().is_ok_and(|s| !s.locked) {
                            return;
                        }
                        if !this.locked_flushed {
                            this.locked_flushed = true;
                            flush_locked_window_surface(win, cx);
                        }
                    });
                }
                return div()
                    .id("popout-chat-locked")
                    .size_full()
                    .bg(cx.theme().background);
            }
            self._stream_task = None;
            window.remove_window();
            return div().id("popout-chat-locked").size_full();
        }
        self.locked_flushed = false;
        let Some(thread) = self.service.workspace_thread_by_id(&self.thread_id) else {
            set_pending_dock(&self.thread_id, false, cx);
            self._stream_task = None;
            window.remove_window();
            return div().id("popout-chat-closed").size_full();
        };
        let desired_title = format!("Cloak · {}", end_truncate(&thread.title, 44));
        if self.last_title != desired_title {
            self.last_title = desired_title.clone();
            window.set_window_title(&desired_title);
        }

        let msg_count = thread.messages.len();
        self.sync_scroller_count(msg_count, cx);
        let (posture_label, posture_tone) = self.posture_badge(&thread);
        let paranoid_now = self.service.workspace_agent_snapshot().paranoid_mode;
        let saved_now = thread.saved;
        let dock_hotkey = crate::spheres::settings::shortcut_display_for(
            &self.parent_window_id,
            &self.service.db_path(),
            "pop_out_chat",
            cx,
        );
        let messages: Arc<[WorkspaceMessage]> = Arc::clone(&thread.messages);
        let scroller_state = self.scroller.clone();
        let activity_text = match &thread.run_state {
            AgentRunState::Running { activity, .. } => Some(activity.clone()),
            AgentRunState::Preparing => Some("Preparing model and permissions...".into()),
            AgentRunState::Applying => Some("Applying reviewed changes...".into()),
            AgentRunState::Stopping => Some("Stopping cleanly...".into()),
            _ => None,
        };
        let awaiting_approval_reason = match &thread.run_state {
            AgentRunState::AwaitingApproval { reason } => Some(reason.clone()),
            _ => None,
        };
        let pending_review_detail = if let Some(preview) = &thread.cloud_inspector {
            Some(format!(
                "Folder disclosure required before sending excerpts to {} ({}). Nothing has been sent yet.",
                preview.provider_name, preview.destination_host
            ))
        } else if let Some(reason) = awaiting_approval_reason {
            Some(format!("{reason} Nothing has been sent yet."))
        } else {
            thread.pending_mode_upgrade_prompt.clone()
        };
        let needs_review = match &thread.run_state {
            AgentRunState::NeedsReview { reason } => Some(reason.clone()),
            _ => None,
        };
        let review_ready = matches!(thread.run_state, AgentRunState::ReviewReady);

        v_flex()
            .id("popout-chat-window-root")
            .on_action(cx.listener(|this, _: &CloseWindow, window, cx| {
                set_pending_dock(&this.thread_id, false, cx);
                if this.editor.update(cx, |e, cx| e.close(window, cx)) {
                    this.flush_before_os_close(window, cx);
                    window.remove_window();
                }
            }))
            .track_focus(&self.focus_handle)
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let db = this.service.db_path();
                if crate::spheres::settings::match_shortcut_action(
                    &this.parent_window_id,
                    &db,
                    &ev.keystroke,
                    cx,
                )
                .as_deref()
                    == Some("pop_out_chat")
                {
                    cx.stop_propagation();
                    this.dock_self(window, cx);
                }
            }))
            .child(
                h_flex()
                    .id("popout-chat-toolbar")
                    .w_full()
                    .min_w_0()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .child(end_truncate(&thread.title, 34)),
                            )
                            .child(privacy_pill(posture_label, posture_tone, cx)),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .child({
                                let mut b = Button::new("popout-chat-save-toggle")
                                    .xsmall()
                                    .disabled(paranoid_now)
                                    .label(if saved_now { "Saved" } else { "Unsaved (RAM)" })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let tid = this.thread_id.clone();
                                        this.editor.update(cx, |e, cx| {
                                            e.set_saved(&tid, !saved_now, window, cx);
                                        });
                                        cx.notify();
                                    }));
                                b = if saved_now { b.primary() } else { b.ghost() };
                                b
                            })
                            .child(
                                Button::new("popout-chat-dock-btn")
                                    .xsmall()
                                    .ghost()
                                    .label(format!("Return ({dock_hotkey})"))
                                    .tooltip("Return this conversation to the main window")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.dock_self(window, cx);
                                    })),
                            ),
                    ),
            )
            .when_some(thread.persistence_error.clone(), |el, err| {
                el.child(div().px_3().pt_2().child(notice_banner(
                    NoticeTone::ErrorRed,
                    "Encrypted chat history error",
                    Some(err.into()),
                    cx,
                )))
            })
            .when_some(pending_review_detail, |el, detail| {
                el.child(
                    h_flex()
                        .id("popout-chat-pending-review-bar")
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .pt_2()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(div().flex_1().min_w_0().child(notice_banner(
                            NoticeTone::SecurityOrange,
                            "Return to Chat to review this request",
                            Some(detail.into()),
                            cx,
                        )))
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .child(
                                    Button::new("popout-chat-review-return-btn")
                                        .xsmall()
                                        .primary()
                                        .label("Return to Chat")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.dock_self(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("popout-chat-review-cancel-btn")
                                        .xsmall()
                                        .ghost()
                                        .label("Cancel")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cancel_pending_review(cx);
                                        })),
                                ),
                        ),
                )
            })
            .when_some(needs_review, |el, msg| {
                el.child(
                    h_flex()
                        .id("popout-chat-needs-review-bar")
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .pt_2()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(div().flex_1().min_w_0().child(notice_banner(
                            NoticeTone::SecurityOrange,
                            "Chat Notice",
                            Some(msg.into()),
                            cx,
                        )))
                        .child(
                            Button::new("popout-chat-needs-review-return-btn")
                                .xsmall()
                                .ghost()
                                .label("Return to Chat")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.dock_self(window, cx);
                                })),
                        ),
                )
            })
            .when(review_ready, |el| {
                el.child(
                    h_flex()
                        .id("popout-chat-review-ready-bar")
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .pt_2()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(div().flex_1().min_w_0().child(notice_banner(
                            NoticeTone::SecurityOrange,
                            "Return to Chat to review staged edits",
                            Some("Proposed file changes have not been written to disk yet.".into()),
                            cx,
                        )))
                        .child(
                            Button::new("popout-chat-review-ready-return-btn")
                                .xsmall()
                                .primary()
                                .label("Return to Chat")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.dock_self(window, cx);
                                })),
                        ),
                )
            })
            .when_some(self.status_notice.clone(), |el, msg| {
                el.child(div().px_3().pt_2().child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Chat Notice",
                    Some(msg.into()),
                    cx,
                )))
            })
            .when_some(activity_text, |el, activity| {
                el.child(
                    h_flex()
                        .id("popout-chat-running-bar")
                        .mx_3()
                        .mt_2()
                        .px_2p5()
                        .py_1p5()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .rounded(px(8.))
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(cx.theme().primary)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .font_medium()
                                .child(activity),
                        ),
                )
            })
            .child(
                v_flex()
                    .id("popout-chat-transcript")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .p_3()
                    .overflow_hidden()
                    .map(|area| {
                        if msg_count == 0 {
                            area.items_center().justify_center().child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(concat!(
                                        "Popped-out conversation stays bound to this thread ",
                                        "even when the main window switches chats or spheres.",
                                    )),
                            )
                        } else {
                            area.child(
                                MessageScroller::new(
                                    "popout-chat-message-scroller",
                                    scroller_state,
                                    move |index, _, cx| {
                                        let Some(msg) = messages.get(index) else {
                                            return div().into_any_element();
                                        };
                                        let is_user = msg.role == "user";
                                        let mid = msg.id;
                                        v_flex()
                                            .id(format!("popout-msg-{mid}"))
                                            .w_full()
                                            .min_w_0()
                                            .p_2p5()
                                            .gap_1()
                                            .rounded(px(10.))
                                            .bg(if is_user {
                                                cx.theme().secondary
                                            } else {
                                                cx.theme().background
                                            })
                                            .border_1()
                                            .border_color(cx.theme().border)
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_semibold()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(format!(
                                                        "{} · {} · {}{}",
                                                        if is_user { "You" } else { "Cloak" },
                                                        msg.mode.label(),
                                                        msg.created_at,
                                                        if is_user {
                                                            ""
                                                        } else {
                                                            super::completion_status_suffix(
                                                                msg.completion_status,
                                                            )
                                                        }
                                                    )),
                                            )
                                            .child(if !is_user {
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .text_sm()
                                                    .text_color(cx.theme().foreground)
                                                    .child(
                                                        SelectableText::new(
                                                            format!("popout-msg-sel-{mid}"),
                                                            msg.content.clone(),
                                                        )
                                                        .document_order(mid),
                                                    )
                                                    .into_any_element()
                                            } else {
                                                TextView::markdown(
                                                    format!("popout-msg-md-{mid}"),
                                                    msg.content.clone(),
                                                )
                                                .selectable(true)
                                                .into_any_element()
                                            })
                                            .when(!msg.citations.is_empty(), |card| {
                                                card.child(
                                                    h_flex().w_full().gap_1().flex_wrap().children(
                                                        msg.citations.iter().map(|c| {
                                                            div()
                                                                .px_1p5()
                                                                .py_0p5()
                                                                .rounded_sm()
                                                                .bg(cx.theme().secondary)
                                                                .border_1()
                                                                .border_color(cx.theme().border)
                                                                .text_xs()
                                                                .text_color(
                                                                    cx.theme().muted_foreground,
                                                                )
                                                                .child(middle_truncate(c, 34))
                                                        }),
                                                    ),
                                                )
                                            })
                                            .into_any_element()
                                    },
                                )
                                .flex_1()
                                .min_h_0(),
                            )
                        }
                    }),
            )
            .child(
                div()
                    .id("popout-chat-composer")
                    .w_full()
                    .min_w_0()
                    .p_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
                    .child(self.editor.clone()),
            )
    }
}
