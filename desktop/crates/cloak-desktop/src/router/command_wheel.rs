//! Live GPUI 6-Sector 2-Ring Radial Command Wheel & Quick Bar transient shell overlays
//! (`0.11.5` parity with `CommandWheelModel.swift`, `CommandWheel.swift`, `commandWheel.ts`,
//! and `CommandWheelWindow.tsx`).

use crate::router::from_core_profile;
use crate::workspace::WorkspaceWindow;
use cloak_core::private_inbox::{PrivateInboxSource, PrivateInboxStore};
use cloak_core::scrub_engine::ScrubEngine;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::{
    AgentRunState, ChatMode, TurnSubmissionOutcome, build_redacted_notification,
};
use cloak_platform::chrome::{
    CloakDestination, CommandWheelContext, QuickBarModel, RadialCommandWheelGeometry,
    RadialCommandWheelSnapshot, SettingsSubRoute, ShellCommand, TransientSurfaceKind,
    TransientWindowManager, WheelActionItem, WheelHit, WheelPlatform, WheelSector, WheelTint,
};
use cloak_ui_kit::{PrivacyBadgeTone, human_plural, privacy_pill};
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

gpui_kit::actions!(cloak_command_wheel, [WheelTabNext, WheelTabPrev]);
const COMMAND_WHEEL_KEY_CONTEXT: &str = "CloakCommandWheel";

/// Per-window live Radial Command Wheel presentation & hit-testing state.
#[derive(Debug, Clone)]
pub struct CommandWheelOverlayState {
    pub visible: bool,
    pub snapshot: RadialCommandWheelSnapshot,
    pub hit: WheelHit,
    pub locked_sector: Option<WheelSector>,
    pub keyboard_driven: bool,
    pub visibility_generation: u64,
    pub hidden_spheres: BTreeSet<String>,
    pub pinned_sphere_apps: BTreeSet<String>,
    pub darkbloom_available: bool,
    pub balance_summary: Option<String>,
}

impl Default for CommandWheelOverlayState {
    fn default() -> Self {
        let ctx = CommandWheelContext::default();
        Self {
            visible: false,
            snapshot: RadialCommandWheelSnapshot::build(&ctx),
            hit: WheelHit::Center,
            locked_sector: None,
            keyboard_driven: false,
            visibility_generation: 0,
            hidden_spheres: BTreeSet::new(),
            pinned_sphere_apps: BTreeSet::new(),
            darkbloom_available: cfg!(target_os = "macos"),
            balance_summary: None,
        }
    }
}

impl CommandWheelOverlayState {
    pub fn active_sector(&self) -> Option<WheelSector> {
        self.locked_sector.or_else(|| self.hit.active_sector())
    }

    pub fn hovered_ring2_item(&self) -> Option<&WheelActionItem> {
        match self.hit {
            WheelHit::Ring2(sector, idx) => self.snapshot.item(sector, idx),
            _ => None,
        }
    }
}

/// Per-window live Quick Bar composer overlay state (strictly isolated from main Chat draft).
#[derive(Clone, Default)]
pub struct QuickBarOverlayState {
    pub model: QuickBarModel,
    pub input: Option<Entity<InputState>>,
    pub last_status: Option<String>,
    pub last_sent_thread_id: Option<String>,
    /// Active or latest Quick Bar turn `(thread_id, active_run_generation)` inspected directly
    /// from `DesktopService` without switching main Chat's active thread.
    pub active_run: Option<(String, u64)>,
    pub last_prompt: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct QuickBarRunView {
    is_running: bool,
    activity_label: Option<String>,
    answer_text: Option<String>,
    error_text: Option<String>,
    footer: Option<String>,
    cancelled: bool,
}

enum PendingChatInputOwner {
    /// `chat_input` holds `thread_id`'s live draft (`snapshot`), awaiting `ChatSphereSurface::render`.
    LiveDraft { thread_id: String, snapshot: String },
    /// `chat_input` was cleared before Chat ever rendered; do not overwrite any thread draft with `""`.
    ClearedPreFirstRender,
}

struct ShellOverlayWindowState {
    wheel: CommandWheelOverlayState,
    quick_bar: QuickBarOverlayState,
    chrome_manager: TransientWindowManager,
    focus_handle: FocusHandle,
    hud_notice: Option<String>,
    has_explicit_visibility: bool,
    chat_sphere_visited: bool,
    chat_input_subscribed: bool,
    pending_chat_input: Option<PendingChatInputOwner>,
    quick_bar_poll_task: Option<Task<()>>,
    native_hotkey_started: bool,
    pending_quick_bar_input_clear: bool,
    wheel_canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    bound_window_id: Option<WindowId>,
    window_handle: Option<AnyWindowHandle>,
    workspace_entity: Option<WeakEntity<WorkspaceWindow>>,
    _subs: Vec<Subscription>,
}

#[derive(Default)]
struct ShellOverlayGlobal {
    windows: BTreeMap<String, ShellOverlayWindowState>,
    native_hotkey_task: Option<Task<()>>,
}

impl Global for ShellOverlayGlobal {}

impl ShellOverlayGlobal {
    fn ensure_app(window_id: &str, cx: &mut App) {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
            cx.bind_keys([
                KeyBinding::new("tab", WheelTabNext, Some(COMMAND_WHEEL_KEY_CONTEXT)),
                KeyBinding::new("shift-tab", WheelTabPrev, Some(COMMAND_WHEEL_KEY_CONTEXT)),
            ]);
        }
        if !cx.global::<Self>().windows.contains_key(window_id) {
            let fh = cx.focus_handle();
            cx.update_global::<Self, _>(|g, _| {
                g.windows
                    .entry(window_id.to_owned())
                    .or_insert_with(|| ShellOverlayWindowState {
                        wheel: CommandWheelOverlayState::default(),
                        quick_bar: QuickBarOverlayState::default(),
                        chrome_manager: TransientWindowManager::default(),
                        focus_handle: fh,
                        hud_notice: None,
                        has_explicit_visibility: false,
                        chat_sphere_visited: false,
                        chat_input_subscribed: false,
                        pending_chat_input: None,
                        quick_bar_poll_task: None,
                        native_hotkey_started: false,
                        pending_quick_bar_input_clear: false,
                        wheel_canvas_bounds: Rc::new(Cell::new(None)),
                        bound_window_id: None,
                        window_handle: None,
                        workspace_entity: None,
                        _subs: Vec::new(),
                    });
            });
        }
    }

    fn bind_window_close(window_id: &str, window: &mut Window, cx: &mut App) {
        Self::ensure_app(window_id, cx);
        let live_win_id = window.window_handle().window_id();
        let needs_bind = cx
            .global::<Self>()
            .windows
            .get(window_id)
            .is_some_and(|st| st.bound_window_id != Some(live_win_id));
        if !needs_bind {
            return;
        }
        let win_key = window_id.to_owned();
        let close_sub = cx.on_window_closed(move |cx, closed_id| {
            if closed_id == live_win_id && cx.has_global::<Self>() {
                let should_remove = cx
                    .global::<Self>()
                    .windows
                    .get(&win_key)
                    .is_some_and(|st| st.bound_window_id == Some(closed_id));
                if should_remove {
                    cx.update_global::<Self, _>(|g, _| {
                        g.windows.remove(&win_key);
                    });
                }
            }
        });
        cx.update_global::<Self, _>(|g, _| {
            if let Some(st) = g.windows.get_mut(window_id) {
                st.bound_window_id = Some(live_win_id);
                st._subs.push(close_sub);
            }
        });
    }

    fn mutate<R>(
        window_id: &str,
        cx: &mut App,
        f: impl FnOnce(&mut ShellOverlayWindowState) -> R,
    ) -> R {
        Self::ensure_app(window_id, cx);
        cx.update_global::<Self, R>(|g, _| {
            f(g.windows.get_mut(window_id).expect("shell overlay state"))
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedHiddenSpheres {
    #[serde(default)]
    hidden_spheres: BTreeSet<String>,
}

fn read_persisted_hidden_spheres(db_path: &Path) -> Option<BTreeSet<String>> {
    let prefs_path = db_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("settings-prefs.json");
    let raw = std::fs::read_to_string(prefs_path).ok()?;
    serde_json::from_str::<PersistedHiddenSpheres>(&raw)
        .ok()
        .map(|f| f.hidden_spheres)
}

fn quick_bar_route_label(route_id: &str) -> &'static str {
    match route_id {
        "zkapi" => "Anon",
        "near" => "Cloud",
        _ => "Local",
    }
}

/// Top-level overlay hook ready for a 1-line `.children(router::command_wheel::render_overlays(self, window, cx))`
/// or `.children(self.render_shell_overlays(window, cx))` in `WorkspaceWindow::render`.
pub fn render_overlays(
    win: &WorkspaceWindow,
    window: &mut Window,
    cx: &mut Context<WorkspaceWindow>,
) -> Option<AnyElement> {
    if !cfg!(test) && !win.service.is_fixture_mode() {
        win.ensure_native_global_hotkeys_mounted(window, cx);
    }
    let (wheel_visible, qb_visible, pending_clear_input) = cx
        .try_global::<ShellOverlayGlobal>()
        .and_then(|g| g.windows.get(&win.window_id))
        .map(|st| {
            (
                st.wheel.visible,
                st.quick_bar.model.visible,
                st.pending_quick_bar_input_clear
                    .then(|| st.quick_bar.input.clone())
                    .flatten(),
            )
        })?;
    if let Some(inp) = pending_clear_input {
        ShellOverlayGlobal::mutate(&win.window_id, cx, |st| {
            st.pending_quick_bar_input_clear = false;
        });
        inp.update(cx, |s, cx| s.set_value("", window, cx));
    }
    if wheel_visible {
        Some(render_command_wheel_overlay(win, window, cx))
    } else if qb_visible {
        Some(render_quick_bar_overlay(win, window, cx))
    } else {
        None
    }
}

impl WorkspaceWindow {
    /// Renders any active Radial Command Wheel or Quick Bar overlay on top of the workspace.
    pub fn render_shell_overlays(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        render_overlays(self, window, cx)
    }

    /// Returns a snapshot of this window's live Command Wheel overlay state.
    pub fn command_wheel_state(&self, cx: &App) -> CommandWheelOverlayState {
        cx.try_global::<ShellOverlayGlobal>()
            .and_then(|g| g.windows.get(&self.window_id))
            .map(|st| st.wheel.clone())
            .unwrap_or_default()
    }

    /// Returns a snapshot of this window's live Quick Bar overlay state.
    pub fn quick_bar_state(&self, cx: &App) -> QuickBarOverlayState {
        cx.try_global::<ShellOverlayGlobal>()
            .and_then(|g| g.windows.get(&self.window_id))
            .map(|st| st.quick_bar.clone())
            .unwrap_or_default()
    }

    pub fn is_command_wheel_open(&self, cx: &App) -> bool {
        self.command_wheel_state(cx).visible
    }

    pub fn is_quick_bar_open(&self, cx: &App) -> bool {
        self.quick_bar_state(cx).model.visible
    }

    pub fn last_shell_hud_notice(&self, cx: &App) -> Option<String> {
        cx.try_global::<ShellOverlayGlobal>()
            .and_then(|g| g.windows.get(&self.window_id))
            .and_then(|st| st.hud_notice.clone())
    }

    /// Updates per-window sidebar visibility & pinned sphere apps reflected in the Command Wheel.
    pub fn set_command_wheel_sidebar_visibility(
        &mut self,
        hidden_spheres: BTreeSet<String>,
        pinned_sphere_apps: BTreeSet<String>,
        cx: &mut Context<Self>,
    ) {
        let snap = self.build_command_wheel_snapshot(&hidden_spheres, &pinned_sphere_apps, cx);
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.has_explicit_visibility = true;
            st.wheel.hidden_spheres = hidden_spheres;
            st.wheel.pinned_sphere_apps = pinned_sphere_apps;
            st.wheel.snapshot = snap;
        });
        cx.notify();
    }

    /// Returns (creating if needed) the dedicated Quick Bar `InputState` entity.
    pub fn quick_bar_input_entity(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        self.ensure_quick_bar_input(window, cx)
    }

    pub(crate) fn bind_shell_overlay_window_close(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        ShellOverlayGlobal::bind_window_close(&self.window_id, window, cx);
    }

    pub(crate) fn mark_chat_sphere_visited(&self, cx: &mut Context<Self>) {
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.chat_sphere_visited = true;
        });
    }

    pub(crate) fn is_chat_sphere_visited(&self, cx: &App) -> bool {
        cx.try_global::<ShellOverlayGlobal>()
            .and_then(|g| g.windows.get(&self.window_id))
            .is_some_and(|st| st.chat_sphere_visited)
    }

    fn ensure_native_global_hotkeys_mounted(&self, window: &mut Window, cx: &mut Context<Self>) {
        ShellOverlayGlobal::bind_window_close(&self.window_id, window, cx);
        let live_handle = window.window_handle();
        let weak_ent = cx.weak_entity();
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.window_handle = Some(live_handle);
            st.workspace_entity = Some(weak_ent);
        });
        let already_started = cx
            .global::<ShellOverlayGlobal>()
            .windows
            .get(&self.window_id)
            .is_some_and(|st| st.native_hotkey_started);
        if already_started {
            return;
        }
        let db_path = self.service.db_path();
        let rx_opt = crate::spheres::settings::init_native_hotkeys(&self.window_id, &db_path, cx);
        let task = rx_opt.map(|rx| {
            cx.spawn(async move |_weak_self, cx| {
                while let Ok(ev) = rx.recv().await {
                    let action_id = ev.action_id;
                    let keep_going = cx.update(|cx| {
                        if crate::spheres::settings::handle_native_hotkey_while_recording(
                            &action_id, cx,
                        ) {
                            return true;
                        }
                        if action_id == "pop_out_chat"
                            && crate::spheres::chat::popout::dock_focused_popout_if_active(cx)
                        {
                            return true;
                        }
                        if !cx.has_global::<ShellOverlayGlobal>() {
                            return false;
                        }
                        let targets: Vec<(AnyWindowHandle, WeakEntity<WorkspaceWindow>)> = cx
                            .global::<ShellOverlayGlobal>()
                            .windows
                            .values()
                            .filter_map(|st| {
                                Some((st.window_handle?, st.workspace_entity.clone()?))
                            })
                            .collect();
                        if targets.is_empty() {
                            return false;
                        }
                        let chosen = targets
                            .iter()
                            .find(|(h, _)| {
                                cx.update_window(*h, |_, w, _| w.is_window_active())
                                    .unwrap_or(false)
                            })
                            .or_else(|| targets.first())
                            .cloned();
                        let Some((target_handle, target_ent)) = chosen else {
                            return false;
                        };
                        let _ = cx.update_window(target_handle, |_, window, cx| {
                            cx.activate(true);
                            window.activate_window();
                            let _ = target_ent.update(cx, |this, cx| {
                                if !this.session.read(cx).locked {
                                    let _ = this.dispatch_shortcut_action(&action_id, window, cx);
                                }
                            });
                        });
                        true
                    });
                    if !keep_going {
                        break;
                    }
                }
            })
        });
        cx.update_global::<ShellOverlayGlobal, _>(|g, _| {
            if let Some(st) = g.windows.get_mut(&self.window_id) {
                st.native_hotkey_started = true;
            }
            if task.is_some() {
                g.native_hotkey_task = task;
            }
        });
    }

    /// Unconditionally dismisses Command Wheel and purges Quick Bar model/run state when a
    /// background lock event (`SystemSleep`, `SessionLock`, `SnapshotResync`) arrives without a
    /// `&mut Window` handle; the native `InputState` buffer is cleared on the next frame or open.
    pub(crate) fn purge_shell_overlays_on_lock_event(&mut self, cx: &mut Context<Self>) {
        crate::spheres::chat::popout::close_all_popouts_for_lock(cx);
        if !cx.has_global::<ShellOverlayGlobal>() {
            return;
        }
        let _ = self.stop_quick_bar_run_if_active(cx);
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.wheel.visible = false;
            st.wheel.hit = WheelHit::Center;
            st.wheel.locked_sector = None;
            st.wheel.keyboard_driven = false;
            st.quick_bar.model.dismiss_and_purge(&mut st.chrome_manager);
            st.quick_bar.last_status = None;
            st.quick_bar.last_sent_thread_id = None;
            st.quick_bar.active_run = None;
            st.quick_bar.last_prompt = None;
            st.quick_bar_poll_task = None;
            st.pending_quick_bar_input_clear = st.quick_bar.input.is_some();
            st.chrome_manager.hide_all_for_lock();
        });
    }

    /// Unconditionally dismisses Command Wheel and dismisses + purges Quick Bar (including its
    /// native `InputState` buffer and any in-flight Quick Bar run) on lock/quit.
    pub(crate) fn close_shell_overlays_for_lock(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::spheres::chat::popout::close_all_popouts_for_lock(cx);
        if !cx.has_global::<ShellOverlayGlobal>() {
            return;
        }
        let _ = self.stop_quick_bar_run_if_active(cx);
        let qb_input = ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.wheel.visible = false;
            st.wheel.hit = WheelHit::Center;
            st.wheel.locked_sector = None;
            st.wheel.keyboard_driven = false;
            st.quick_bar.model.dismiss_and_purge(&mut st.chrome_manager);
            st.quick_bar.last_status = None;
            st.quick_bar.last_sent_thread_id = None;
            st.quick_bar.active_run = None;
            st.quick_bar.last_prompt = None;
            st.quick_bar_poll_task = None;
            st.pending_quick_bar_input_clear = false;
            st.chrome_manager.hide_all_for_lock();
            st.quick_bar.input.clone()
        });
        if let Some(inp) = qb_input {
            inp.update(cx, |s, cx| s.set_value("", window, cx));
            cx.notify();
        }
    }

    /// Returns true strictly for chords currently bound in `prefs.shortcuts` (`quick_bar`,
    /// `command_wheel`, `pop_out_chat`) so capture-phase handling recognizes user rebindings
    /// without ever intercepting normal typing in focused text inputs.
    pub(crate) fn is_explicit_shell_overlay_chord(keystroke: &Keystroke) -> bool {
        crate::spheres::settings::mirror_matches_any_shortcut(keystroke)
    }

    /// Dispatches a bound global shortcut action (`quick_bar`, `command_wheel`, `pop_out_chat`).
    pub(crate) fn dispatch_shortcut_action(
        &mut self,
        action_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match action_id {
            "command_wheel" => {
                self.dispatch_shell_command(ShellCommand::ToggleCommandWheel, window, cx)
            }
            "quick_bar" => self.dispatch_shell_command(ShellCommand::ToggleQuickBar, window, cx),
            "pop_out_chat" => crate::spheres::chat::popout::execute_popout_command(
                self,
                crate::spheres::chat::popout::PopOutCommand::ToggleActive,
                window,
                cx,
            ),
            _ => false,
        }
    }

    /// Handles global shell shortcuts driven strictly from persisted `prefs.shortcuts`
    /// (`quick_bar`, `command_wheel`, `pop_out_chat`), bypassing capture while Settings is
    /// recording a new chord, plus all overlay keys when an overlay is open.
    pub fn handle_shell_shortcut(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if crate::spheres::settings::is_recording_shortcut(&self.window_id, cx) {
            return false;
        }
        let db_path = self.service.db_path();
        if let Some(action_id) = crate::spheres::settings::match_shortcut_action(
            &self.window_id,
            &db_path,
            keystroke,
            cx,
        ) {
            return self.dispatch_shortcut_action(&action_id, window, cx);
        }

        let key = keystroke.key.to_ascii_lowercase();
        let mods = keystroke.modifiers;

        if self.is_command_wheel_open(cx) {
            return self.handle_command_wheel_keystroke(keystroke, window, cx);
        }
        if self.is_quick_bar_open(cx) {
            if key == "escape" {
                self.dismiss_quick_bar(window, cx);
                return true;
            }
            let primary = mods.platform || mods.control;
            let blocks_bg_shortcut = key == "f1"
                || (primary
                    && mods.alt
                    && !mods.shift
                    && matches!(key.as_str(), "1" | "2" | "3" | "4" | "5" | "6" | "7"))
                || (primary && !mods.alt && !mods.shift && key == ",");
            if blocks_bg_shortcut {
                return true;
            }
        }
        false
    }

    pub(crate) fn toggle_command_wheel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ShellOverlayGlobal::bind_window_close(&self.window_id, window, cx);
        if self.is_command_wheel_open(cx) {
            self.dismiss_command_wheel(window, cx);
            return;
        }
        if self.is_quick_bar_open(cx) {
            self.dismiss_quick_bar(window, cx);
        }
        let (hidden_spheres, pinned_apps) = {
            let db_path = self.service.db_path();
            let (explicit, existing_hidden, existing_pinned) =
                ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
                    (
                        st.has_explicit_visibility,
                        st.wheel.hidden_spheres.clone(),
                        st.wheel.pinned_sphere_apps.clone(),
                    )
                });
            let hidden = if explicit {
                existing_hidden
            } else {
                read_persisted_hidden_spheres(&db_path).unwrap_or(existing_hidden)
            };
            (hidden, existing_pinned)
        };
        let snapshot = self.build_command_wheel_snapshot(&hidden_spheres, &pinned_apps, cx);
        let focus = ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.wheel.hidden_spheres = hidden_spheres;
            st.wheel.snapshot = snapshot;
            st.wheel.hit = WheelHit::Center;
            st.wheel.locked_sector = None;
            st.wheel.keyboard_driven = false;
            st.wheel.visibility_generation = st
                .chrome_manager
                .show(TransientSurfaceKind::CommandWheel, false);
            st.wheel.visible = true;
            st.focus_handle.clone()
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(crate) fn dismiss_command_wheel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_global::<ShellOverlayGlobal>() {
            return;
        }
        let was_open = ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            let open = st.wheel.visible;
            st.wheel.visible = false;
            st.wheel.hit = WheelHit::Center;
            st.wheel.locked_sector = None;
            st.wheel.keyboard_driven = false;
            if open {
                st.chrome_manager.hide(
                    TransientSurfaceKind::CommandWheel,
                    Some(st.wheel.visibility_generation),
                );
            }
            open
        });
        if was_open {
            window.focus(&self.window_focus, cx);
            cx.notify();
        }
    }

    pub(crate) fn toggle_quick_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ShellOverlayGlobal::bind_window_close(&self.window_id, window, cx);
        if self.is_quick_bar_open(cx) {
            self.dismiss_quick_bar(window, cx);
            return;
        }
        if self.is_command_wheel_open(cx) {
            self.dismiss_command_wheel(window, cx);
        }
        let input = self.ensure_quick_bar_input(window, cx);
        let needs_clear = ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            let pending = st.pending_quick_bar_input_clear;
            st.pending_quick_bar_input_clear = false;
            pending
        });
        if needs_clear {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        let (profile_wire, offline) = self.live_posture_wire(cx);
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.quick_bar.last_status = None;
            st.quick_bar
                .model
                .open(&mut st.chrome_manager, profile_wire, offline);
        });
        let focus = input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(crate) fn dismiss_quick_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_global::<ShellOverlayGlobal>() {
            return;
        }
        let _ = self.stop_quick_bar_run_if_active(cx);
        let (was_open, input) = ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            let open = st.quick_bar.model.visible;
            st.quick_bar.model.dismiss_and_purge(&mut st.chrome_manager);
            st.quick_bar.last_status = None;
            st.quick_bar.active_run = None;
            st.quick_bar.last_prompt = None;
            st.quick_bar_poll_task = None;
            (open, st.quick_bar.input.clone())
        });
        if let Some(inp) = input {
            inp.update(cx, |s, cx| s.set_value("", window, cx));
        }
        if was_open {
            window.focus(&self.window_focus, cx);
            cx.notify();
        }
    }

    pub(crate) fn clamp_overlays_for_posture(&mut self, cx: &mut Context<Self>) {
        if !cx.has_global::<ShellOverlayGlobal>() {
            return;
        }
        let (profile_wire, offline) = self.live_posture_wire(cx);
        let (hidden, pinned) = ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.quick_bar.model.clamp_route(profile_wire, offline);
            (
                st.wheel.hidden_spheres.clone(),
                st.wheel.pinned_sphere_apps.clone(),
            )
        });
        let snap = self.build_command_wheel_snapshot(&hidden, &pinned, cx);
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.wheel.snapshot = snap;
        });
    }

    fn ensure_chat_input_draft_sync_sub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ShellOverlayGlobal::bind_window_close(&self.window_id, window, cx);
        let already = ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            if st.chat_input_subscribed {
                true
            } else {
                st.chat_input_subscribed = true;
                false
            }
        });
        if already {
            return;
        }
        let chat_inp = self.chat_input.clone();
        let sub = cx.subscribe_in(&chat_inp, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) && cx.has_global::<ShellOverlayGlobal>() {
                ShellOverlayGlobal::mutate(&this.window_id, cx, |st| {
                    st.pending_chat_input = None;
                });
            }
        });
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st._subs.push(sub);
        });
    }

    fn save_active_chat_draft(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (String, Option<String>, String) {
        self.ensure_chat_input_draft_sync_sub(window, cx);
        let cur_active = self.service.workspace_agent_snapshot().active_thread_id;
        let live_draft = self.chat_input.read(cx).value().to_string();
        let owner_opt =
            ShellOverlayGlobal::mutate(&self.window_id, cx, |st| match &st.pending_chat_input {
                Some(PendingChatInputOwner::LiveDraft {
                    thread_id,
                    snapshot,
                }) if *snapshot == live_draft => Some(thread_id.clone()),
                Some(PendingChatInputOwner::ClearedPreFirstRender) if live_draft.is_empty() => None,
                _ => {
                    st.pending_chat_input = None;
                    (!cur_active.is_empty()).then(|| cur_active.clone())
                }
            });
        if let Some(ref owner_id) = owner_opt
            && !crate::spheres::chat::popout::is_thread_popped_out(owner_id, cx)
        {
            self.service
                .workspace_save_thread_draft(owner_id, &live_draft);
        }
        (cur_active, owner_opt, live_draft)
    }

    fn finalize_external_chat_thread_switch(
        &mut self,
        owner_opt: Option<String>,
        live_draft: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let visited = ShellOverlayGlobal::mutate(&self.window_id, cx, |st| st.chat_sphere_visited);
        if !visited {
            if !self.chat_input.read(cx).value().is_empty() {
                self.chat_input
                    .update(cx, |inp, cx| inp.set_value("", window, cx));
            }
            ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
                st.pending_chat_input = Some(PendingChatInputOwner::ClearedPreFirstRender);
            });
        } else if let Some(owner_id) = owner_opt {
            ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
                st.pending_chat_input = Some(PendingChatInputOwner::LiveDraft {
                    thread_id: owner_id,
                    snapshot: live_draft,
                });
            });
        }
    }

    fn resolve_cloud_model_name(&self, route_id: &str) -> String {
        if let Some(def) = self
            .service
            .workspace_route_catalog()
            .iter()
            .find(|r| r.route_id == route_id)
            && let Some(model) = def.models.first()
        {
            return model.display_name.to_owned();
        }
        match route_id {
            "zkapi" => "Qwen3 235B (zkAPI)".to_owned(),
            _ => "DeepSeek V3.1 (NEAR TEE)".to_owned(),
        }
    }

    /// Creates a fresh isolated thread on `route_id` via `workspace_new_thread` without mutating
    /// the previously active thread's route-lock state, inheriting Work isolation flags, or
    /// hardcoding a local model name.
    fn create_isolated_thread_for_route(
        &self,
        route_id: &str,
        title: &str,
        draft: Option<&str>,
        cx: &App,
    ) -> Option<String> {
        let (profile, offline) = self.live_posture_core(cx);
        if !QuickBarModel::route_allowed(route_id, from_core_profile(profile), offline) {
            return None;
        }
        let created = self
            .service
            .workspace_new_thread(ChatMode::Ask, Some(title.to_owned()));
        let new_id = created.active_thread_id;
        if route_id != "local" {
            let model_name = self.resolve_cloud_model_name(route_id);
            let _ = self
                .service
                .workspace_request_route_change(route_id, &model_name, true);
            let applied = self
                .service
                .workspace_thread_by_id(&new_id)
                .is_some_and(|t| t.selected_route_id == route_id);
            if !applied {
                let _ = self.service.workspace_delete_thread(&new_id);
                return None;
            }
        }
        if let Some(ex) = draft.map(str::trim).filter(|s| !s.is_empty()) {
            let clipped: String = ex.chars().take(1200).collect();
            self.service.workspace_save_thread_draft(&new_id, &clipped);
        }
        Some(new_id)
    }

    pub(crate) fn start_new_local_chat(
        &mut self,
        title: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.dismiss_command_wheel(window, cx);
        self.dismiss_quick_bar(window, cx);
        let (_, owner_id, live_draft) = self.save_active_chat_draft(window, cx);
        let next = self
            .service
            .workspace_new_thread(ChatMode::Ask, title.map(str::to_owned));
        self.finalize_external_chat_thread_switch(owner_id, live_draft, window, cx);
        self.navigate_destination(
            CloakDestination::Chat {
                item_id: Some(next.active_thread_id),
            },
            window,
            cx,
        )
    }

    pub(crate) fn exec_new_local_chat(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.start_new_local_chat(Some("Local Chat"), window, cx)
    }

    pub(crate) fn exec_new_cloud_chat(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.dismiss_command_wheel(window, cx);
        self.dismiss_quick_bar(window, cx);
        let (profile, offline) = self.live_posture_core(cx);
        if offline || !profile.allows_any_cloud() {
            let reason = if offline {
                "Cloud Chat is paused while Offline Session is active. Disable Offline Session in Settings -> General."
            } else {
                "Cloud Chat is off under Local only. Change Security Profile in Settings -> General to enable cloud chats."
            };
            self.record_shell_hud_notice(
                "cloak.chat.cloud_blocked",
                "privacy",
                "Cloud Chat paused",
                reason,
                cx,
            );
            return self.navigate_destination(
                CloakDestination::Settings {
                    sub: SettingsSubRoute::General,
                },
                window,
                cx,
            );
        }
        let (prev_id, owner_id, live_draft) = self.save_active_chat_draft(window, cx);
        let (route_id, title) = match profile {
            SecurityProfile::AnonCloud => ("zkapi", "Anon Cloud Chat"),
            _ => ("near", "Cloud Chat"),
        };
        let Some(new_id) = self.create_isolated_thread_for_route(route_id, title, None, cx) else {
            if !prev_id.is_empty() {
                let _ = self.service.workspace_select_thread(&prev_id);
            }
            return self.navigate_destination(
                CloakDestination::Settings {
                    sub: SettingsSubRoute::General,
                },
                window,
                cx,
            );
        };
        self.finalize_external_chat_thread_switch(owner_id, live_draft, window, cx);
        self.navigate_destination(
            CloakDestination::Chat {
                item_id: Some(new_id),
            },
            window,
            cx,
        )
    }

    pub(crate) fn exec_scrub_clipboard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.dismiss_command_wheel(window, cx);
        let raw_text = cx.read_from_clipboard().and_then(|item| item.text());
        let Some(text) = raw_text.filter(|t| !t.is_empty()) else {
            self.record_shell_hud_notice(
                "cloak.clipboard.scrub",
                "privacy",
                "Clipboard clean",
                "Clipboard is empty — nothing to scrub.",
                cx,
            );
            return true;
        };
        let res = ScrubEngine::scrub_text(&text, false, &[]);
        if res.secret_count > 0 {
            cx.write_to_clipboard(ClipboardItem::new_string(res.scrubbed));
            let msg = format!(
                "Scrubbed {} from clipboard.",
                human_plural(res.secret_count, "secret", "secrets")
            );
            self.record_shell_hud_notice(
                "cloak.clipboard.scrub",
                "privacy",
                "Clipboard scrubbed",
                &msg,
                cx,
            );
        } else {
            self.record_shell_hud_notice(
                "cloak.clipboard.scrub",
                "privacy",
                "Clipboard clean",
                "No secrets detected in clipboard.",
                cx,
            );
        }
        true
    }

    pub(crate) fn record_shell_hud_notice(
        &mut self,
        id: &str,
        category: &str,
        title: &str,
        body: &str,
        cx: &mut Context<Self>,
    ) {
        let note = build_redacted_notification(id, category, title, body, false);
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.hud_notice = Some(body.to_owned());
        });
        self.session.update(cx, |s, cx| {
            s.last_notice = Some(body.to_owned());
            cx.notify();
        });
        self.host_readonly.update(cx, |h, cx| {
            h.last_notification = Some(note);
            cx.notify();
        });
        cx.notify();
    }

    pub fn select_quick_bar_route(&mut self, route_id: &str, cx: &mut Context<Self>) -> bool {
        let (profile, offline) = self.live_posture_core(cx);
        let shell_profile = from_core_profile(profile);
        if !QuickBarModel::route_allowed(route_id, shell_profile, offline) {
            return false;
        }
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.quick_bar.model.selected_route = route_id.to_owned();
        });
        cx.notify();
        true
    }

    fn resolve_quick_bar_submission(
        &self,
        cx: &mut Context<Self>,
    ) -> (
        String,
        &'static str,
        Option<String>,
        Option<Entity<InputState>>,
    ) {
        let (draft, selected_route, last_sent, input_opt) =
            ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
                (
                    st.quick_bar.model.draft.trim().to_owned(),
                    st.quick_bar.model.selected_route.clone(),
                    st.quick_bar.last_sent_thread_id.clone(),
                    st.quick_bar.input.clone(),
                )
            });
        let live_prompt = if !draft.is_empty() {
            draft
        } else {
            input_opt
                .as_ref()
                .map(|inp| inp.read(cx).value().trim().to_owned())
                .unwrap_or_default()
        };
        let (profile, offline) = self.live_posture_core(cx);
        let route_id =
            if QuickBarModel::route_allowed(&selected_route, from_core_profile(profile), offline) {
                match selected_route.as_str() {
                    "zkapi" => "zkapi",
                    "near" => "near",
                    _ => "local",
                }
            } else {
                "local"
            };
        (live_prompt, route_id, last_sent, input_opt)
    }

    fn inspect_quick_bar_run(&self, active_run: Option<&(String, u64)>) -> QuickBarRunView {
        let Some((tid, run_gen)) = active_run else {
            return QuickBarRunView::default();
        };
        let Some(t) = self.service.workspace_thread_by_id(tid) else {
            return QuickBarRunView::default();
        };
        let gen_matches = t.active_run_generation == *run_gen;
        let has_streaming_msg = t.messages.iter().any(|m| m.streaming);
        let is_running = gen_matches && (t.run_state.is_active() || has_streaming_msg);
        let activity_label = if is_running {
            Some(match &t.run_state {
                AgentRunState::Running { activity, .. } if !activity.trim().is_empty() => {
                    activity.clone()
                }
                AgentRunState::Stopping => "Stopping…".to_owned(),
                _ => format!("Asking {}…", quick_bar_route_label(&t.selected_route_id)),
            })
        } else {
            None
        };
        let answer_text = t
            .messages
            .iter()
            .rev()
            .find(|m| m.role == "assistant" && !m.content.trim().is_empty())
            .map(|m| m.content.clone());
        let error_text = if !is_running {
            match &t.run_state {
                AgentRunState::NeedsReview { reason }
                | AgentRunState::Reconciling { reason }
                | AgentRunState::AwaitingApproval { reason } => Some(reason.clone()),
                _ => t
                    .route_change_prompt
                    .clone()
                    .or_else(|| t.persistence_error.clone()),
            }
        } else {
            None
        };
        let cancelled = !is_running
            && t.run_state == AgentRunState::Stopped
            && answer_text.is_none()
            && error_text.is_none();
        let footer = if answer_text.is_some() || is_running {
            let privacy = t
                .turn_receipts
                .last()
                .map(|r| r.privacy_label.as_str())
                .or_else(|| t.locked_route.as_ref().map(|r| r.privacy_label.as_str()));
            let model = t.selected_model.trim();
            match (model.is_empty(), privacy) {
                (false, Some(p)) => Some(format!("{model} · {p}")),
                (false, None) => Some(model.to_owned()),
                (true, Some(p)) => Some(p.to_owned()),
                (true, None) => Some(quick_bar_route_label(&t.selected_route_id).to_owned()),
            }
        } else {
            None
        };
        QuickBarRunView {
            is_running,
            activity_label,
            answer_text,
            error_text,
            footer,
            cancelled,
        }
    }

    fn stop_quick_bar_run_if_active(&mut self, cx: &mut Context<Self>) -> bool {
        let active_run = cx
            .try_global::<ShellOverlayGlobal>()
            .and_then(|g| g.windows.get(&self.window_id))
            .and_then(|st| st.quick_bar.active_run.clone());
        let Some((qb_tid, expected_gen)) = active_run else {
            return false;
        };
        let still_in_flight = self
            .service
            .workspace_thread_by_id(&qb_tid)
            .is_some_and(|t| {
                t.active_run_generation == expected_gen
                    && (t.run_state.is_active() || t.messages.iter().any(|m| m.streaming))
            });
        if !still_in_flight {
            return false;
        }
        self.service
            .workspace_stop_thread_run(&qb_tid, Some(expected_gen))
            .is_ok()
    }

    fn spawn_quick_bar_poll_if_running(
        &mut self,
        qb_tid: String,
        expected_gen: u64,
        cx: &mut Context<Self>,
    ) {
        let task = cx.spawn(async move |weak_self, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let keep_going = weak_self.update(cx, |this, cx| {
                    let open_and_matching = cx
                        .try_global::<ShellOverlayGlobal>()
                        .and_then(|g| g.windows.get(&this.window_id))
                        .is_some_and(|st| {
                            st.quick_bar.model.visible
                                && st.quick_bar.active_run.as_ref()
                                    == Some(&(qb_tid.clone(), expected_gen))
                        });
                    if !open_and_matching {
                        return false;
                    }
                    let still_running = this
                        .inspect_quick_bar_run(Some(&(qb_tid.clone(), expected_gen)))
                        .is_running;
                    cx.notify();
                    still_running
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        });
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.quick_bar_poll_task = Some(task);
        });
    }

    /// Cancels an active Quick Bar run cleanly (generation-checked) without altering main Chat's
    /// active thread or draft.
    pub fn cancel_quick_bar_run(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.stop_quick_bar_run_if_active(cx) {
            return false;
        }
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.quick_bar.active_run = None;
            st.quick_bar_poll_task = None;
            st.quick_bar.last_status = Some("Stopped Quick Bar request.".to_owned());
        });
        self.refresh_all_stores(cx);
        cx.notify();
        true
    }

    fn persist_private_inbox_entry(
        &mut self,
        title: Option<String>,
        body: String,
        clear_input: Option<Entity<InputState>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let success_msg = if clear_input.is_some() {
            "Saved to Private Inbox."
        } else {
            "Answer saved to Private Inbox."
        };
        let db_path = self.service.db_path();
        let data_dir = db_path.parent().unwrap_or_else(|| Path::new("."));
        let mut store = PrivateInboxStore::open(data_dir);
        match store.add_item(
            title,
            body,
            PrivateInboxSource::Note,
            Some("quick-bar".to_owned()),
        ) {
            Ok(_) => {
                if let Some(inp) = clear_input {
                    inp.update(cx, |s, cx| s.set_value("", window, cx));
                    ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
                        st.quick_bar.model.draft.clear();
                    });
                }
                ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
                    st.quick_bar.last_status = Some(success_msg.to_owned());
                });
                self.record_shell_hud_notice(
                    "cloak.quickbar.private_inbox",
                    "inbox",
                    "Saved to Private Inbox",
                    success_msg,
                    cx,
                );
                true
            }
            Err(err) => {
                let msg = format!("Could not save to Private Inbox: {err}");
                ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
                    st.quick_bar.last_status = Some(msg.clone());
                });
                self.record_shell_hud_notice(
                    "cloak.quickbar.private_inbox_error",
                    "inbox",
                    "Private Inbox save failed",
                    &msg,
                    cx,
                );
                false
            }
        }
    }

    /// Captures the Quick Bar composer draft directly into `<data_dir>/private-inbox/items.json`.
    pub fn save_quick_bar_draft_to_private_inbox(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (live_prompt, _, _, input_opt) = self.resolve_quick_bar_submission(cx);
        if live_prompt.is_empty() {
            ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
                st.quick_bar.last_status =
                    Some("Enter a note to save to Private Inbox.".to_owned());
            });
            cx.notify();
            return false;
        }
        let inp = Some(input_opt.unwrap_or_else(|| self.ensure_quick_bar_input(window, cx)));
        self.persist_private_inbox_entry(None, live_prompt, inp, window, cx)
    }

    /// Captures the Quick Bar inline answer (or current composer draft when no answer is shown)
    /// into `<data_dir>/private-inbox/items.json` (`PrivateInboxStore`, `0600`), matching
    /// `0.11.5` `QuickPrompt.swift`.
    pub fn save_quick_bar_to_private_inbox(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (live_prompt, _, _, input_opt) = self.resolve_quick_bar_submission(cx);
        let (active_run, last_prompt) = ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            (
                st.quick_bar.active_run.clone(),
                st.quick_bar.last_prompt.clone(),
            )
        });
        let run_view = self.inspect_quick_bar_run(active_run.as_ref());

        if let Some(answer) = run_view
            .answer_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let q = last_prompt
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| (!live_prompt.is_empty()).then_some(live_prompt.as_str()));
            let title = q
                .map(|prompt| prompt.chars().take(80).collect::<String>())
                .unwrap_or_else(|| "Quick Bar Answer".to_owned());
            let body = match q {
                Some(prompt) => format!("**Prompt:** {prompt}\n\n{answer}"),
                None => answer.to_owned(),
            };
            self.persist_private_inbox_entry(Some(title), body, None, window, cx)
        } else if !live_prompt.is_empty() {
            let inp = Some(input_opt.unwrap_or_else(|| self.ensure_quick_bar_input(window, cx)));
            self.persist_private_inbox_entry(None, live_prompt, inp, window, cx)
        } else {
            ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
                st.quick_bar.last_status =
                    Some("Enter a note or ask a question to save to Private Inbox.".to_owned());
            });
            cx.notify();
            false
        }
    }

    /// Submits the Quick Bar composer on its clamped route inside a dedicated thread without
    /// altering or wiping the main Chat sphere's active thread or draft.
    pub fn submit_quick_bar_send(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (live_prompt, route_id, _, input_opt) = self.resolve_quick_bar_submission(cx);
        if live_prompt.is_empty() {
            return false;
        }
        // Cancel any prior in-flight Quick Bar run before launching a new one.
        let _ = self.stop_quick_bar_run_if_active(cx);
        let (prev_id, _, _) = self.save_active_chat_draft(window, cx);
        let title = format!("Quick Bar · {}", quick_bar_route_label(route_id));
        let Some(new_id) = self.create_isolated_thread_for_route(route_id, &title, None, cx) else {
            if !prev_id.is_empty() {
                let _ = self.service.workspace_select_thread(&prev_id);
            }
            ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
                st.quick_bar.last_status =
                    Some("Route paused by active privacy profile.".to_owned());
            });
            cx.notify();
            return false;
        };
        let submit_outcome = match self
            .service
            .workspace_submit_turn_for_thread_checked(&new_id, &live_prompt)
        {
            Ok(TurnSubmissionOutcome::Dispatched { run_gen, .. }) => {
                let is_in_flight = self
                    .service
                    .workspace_thread_by_id(&new_id)
                    .is_some_and(|t| {
                        t.run_state.is_active() || t.messages.iter().any(|m| m.streaming)
                    });
                Ok((run_gen, is_in_flight))
            }
            Ok(TurnSubmissionOutcome::Queued { .. }) => {
                let run_gen = self
                    .service
                    .workspace_thread_by_id(&new_id)
                    .map_or(0, |t| t.active_run_generation);
                Ok((run_gen, true))
            }
            Ok(TurnSubmissionOutcome::AwaitingDisclosure { .. }) => Err(Some(
                "Review cloud disclosure in Chat before sending.".to_owned(),
            )),
            Ok(TurnSubmissionOutcome::Rejected { reason, .. }) => Err(Some(reason)),
            Err(err) => Err(Some(err.to_string())),
        };
        let (run_gen, is_in_flight) = match submit_outcome {
            Ok(v) => v,
            Err(block_reason) => {
                let _ = self.service.workspace_delete_thread(&new_id);
                if !prev_id.is_empty() {
                    let _ = self.service.workspace_select_thread(&prev_id);
                }
                let status = block_reason
                    .unwrap_or_else(|| "Could not submit Quick Bar message.".to_owned());
                // Preserve user's prompt in both `InputState` and `model.draft`, and never
                // overwrite `last_sent_thread_id` or `active_run` on a rejected send!
                ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
                    st.quick_bar.model.draft = live_prompt;
                    st.quick_bar.model.selected_route = route_id.to_owned();
                    st.quick_bar.last_status = Some(status.clone());
                    st.hud_notice = Some(status);
                });
                self.refresh_all_stores(cx);
                cx.notify();
                return false;
            }
        };
        // Restore main Chat's active thread immediately so main Chat draft stays 100% untouched.
        if !prev_id.is_empty() {
            let _ = self.service.workspace_select_thread(&prev_id);
        }
        if let Some(inp) = input_opt {
            inp.update(cx, |s, cx| s.set_value("", window, cx));
        }
        let status = if is_in_flight {
            format!(
                "Asking {}… — main chat draft preserved.",
                quick_bar_route_label(route_id)
            )
        } else {
            format!(
                "Answered via {} — main chat draft preserved.",
                quick_bar_route_label(route_id)
            )
        };
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.quick_bar.model.draft.clear();
            st.quick_bar.model.selected_route = route_id.to_owned();
            st.quick_bar.last_sent_thread_id = Some(new_id.clone());
            st.quick_bar.active_run = Some((new_id.clone(), run_gen));
            st.quick_bar.last_prompt = Some(live_prompt);
            st.quick_bar.last_status = Some(status.clone());
            st.quick_bar_poll_task = None;
            st.hud_notice = Some(status);
        });
        if is_in_flight {
            self.spawn_quick_bar_poll_if_running(new_id, run_gen, cx);
        }
        self.refresh_all_stores(cx);
        cx.notify();
        true
    }

    /// Opens the Quick Bar's prompt or last sent thread in the main Chat sphere without
    /// clobbering the previous Chat thread's draft.
    pub fn open_quick_bar_in_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (live_prompt, route_id, last_sent, _) = self.resolve_quick_bar_submission(cx);
        let (prev_id, owner_opt, live_draft) = self.save_active_chat_draft(window, cx);
        let mut handoff_active_run = false;
        let target_tid = if !live_prompt.is_empty() {
            let title = format!("Quick Bar · {}", quick_bar_route_label(route_id));
            match self.create_isolated_thread_for_route(route_id, &title, Some(&live_prompt), cx) {
                Some(tid) => Some(tid),
                None => {
                    if !prev_id.is_empty() {
                        let _ = self.service.workspace_select_thread(&prev_id);
                    }
                    handoff_active_run = last_sent.is_some();
                    last_sent
                }
            }
        } else {
            handoff_active_run = last_sent.is_some();
            last_sent
        };
        if handoff_active_run {
            // Promoting the in-flight Quick Bar thread into Chat: detach `active_run` before
            // `dismiss_quick_bar` so the promoted stream keeps running instead of being stopped.
            ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
                st.quick_bar.active_run = None;
                st.quick_bar_poll_task = None;
            });
        }
        if target_tid.is_some() {
            self.finalize_external_chat_thread_switch(owner_opt, live_draft, window, cx);
        }
        self.dismiss_quick_bar(window, cx);
        self.navigate_destination(
            CloakDestination::Chat {
                item_id: target_tid,
            },
            window,
            cx,
        )
    }

    fn ensure_quick_bar_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        ShellOverlayGlobal::bind_window_close(&self.window_id, window, cx);
        if let Some(existing) =
            ShellOverlayGlobal::mutate(&self.window_id, cx, |st| st.quick_bar.input.clone())
        {
            return existing;
        }
        let ent = cx.new(|cx| {
            cloak_ui_kit::capped_input(
                window,
                cx,
                "Ask Cloak anything (Enter to send)...",
                cloak_ui_kit::INPUT_MAX_PROMPT,
            )
        });
        let sub = cx.subscribe_in(
            &ent,
            window,
            |this, state, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let val = state.read(cx).value().to_string();
                    ShellOverlayGlobal::mutate(&this.window_id, cx, |st| {
                        st.quick_bar.model.draft = val;
                    });
                    cx.notify();
                }
                InputEvent::PressEnter { secondary, shift } if !secondary && !shift => {
                    let _ = this.submit_quick_bar_send(window, cx);
                }
                _ => {}
            },
        );
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.quick_bar.input = Some(ent.clone());
            st._subs.push(sub);
        });
        ent
    }

    fn live_posture_core(&self, cx: &App) -> (SecurityProfile, bool) {
        if let Ok(snap) = self.service.snapshot() {
            (snap.security_profile, snap.offline_session_enforced)
        } else {
            let s = self.session.read(cx);
            (s.security_profile, s.offline_session_enforced)
        }
    }

    fn live_posture_wire(&self, cx: &App) -> (&'static str, bool) {
        let (profile, offline) = self.live_posture_core(cx);
        (from_core_profile(profile).as_wire(), offline)
    }

    fn build_command_wheel_snapshot(
        &self,
        hidden_spheres: &BTreeSet<String>,
        pinned_sphere_apps: &BTreeSet<String>,
        cx: &App,
    ) -> RadialCommandWheelSnapshot {
        let (profile, offline) = self.live_posture_core(cx);
        let sess = self.session.read(cx);
        let host = &self.host_readonly.read(cx).host;
        let pending = self.inbox.read(cx).pending_count();
        let local_ready = !self.service.workspace_agent_snapshot().missing_local_model;
        let platform = WheelPlatform::current();
        let ctx = CommandWheelContext {
            profile: from_core_profile(profile),
            offline_session_enforced: offline,
            local_ready,
            connected_apps_count: usize::from(!sess.apps_paused && host.door_port > 0),
            apps_paused: sess.apps_paused,
            pending_proposals_count: pending,
            balance_summary: None,
            platform,
            local_visible: true,
            cloud_visible: true,
            private_visible: true,
            work_visible: true,
            regents_visible: true,
            pinned_sphere_apps: pinned_sphere_apps.clone(),
            darkbloom_available: platform == WheelPlatform::MacOs,
        }
        .with_hidden_spheres(hidden_spheres);
        RadialCommandWheelSnapshot::build(&ctx)
    }

    fn handle_command_wheel_keystroke(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = keystroke.key.to_ascii_lowercase();
        let mods = keystroke.modifiers;
        let no_cmd_mods = !mods.alt && !mods.control && !mods.platform;

        match key.as_str() {
            "escape" => {
                self.dismiss_command_wheel(window, cx);
                return true;
            }
            "backspace" | "delete" => {
                let should_dismiss = ShellOverlayGlobal::mutate(&self.window_id, cx, |st| match st
                    .wheel
                    .hit
                {
                    WheelHit::Ring2(sector, _) => {
                        st.wheel.hit = WheelHit::Ring1(sector);
                        st.wheel.locked_sector = Some(sector);
                        st.wheel.keyboard_driven = true;
                        false
                    }
                    _ if st.wheel.locked_sector.is_some() || st.wheel.hit != WheelHit::Center => {
                        st.wheel.locked_sector = None;
                        st.wheel.hit = WheelHit::Center;
                        st.wheel.keyboard_driven = true;
                        false
                    }
                    _ => true,
                });
                if should_dismiss {
                    self.dismiss_command_wheel(window, cx);
                } else {
                    cx.notify();
                }
                return true;
            }
            "enter" | "return" | "space" | " " if no_cmd_mods => {
                return self.commit_command_wheel_selection(window, cx);
            }
            "tab" if no_cmd_mods => {
                let delta = if mods.shift { -1 } else { 1 };
                self.step_wheel_sector_keyboard(delta, cx);
                return true;
            }
            "right" | "arrowright" if no_cmd_mods => {
                self.step_wheel_sector_keyboard(1, cx);
                return true;
            }
            "left" | "arrowleft" if no_cmd_mods => {
                self.step_wheel_sector_keyboard(-1, cx);
                return true;
            }
            "down" | "arrowdown" if no_cmd_mods => {
                self.step_wheel_ring2_keyboard(1, cx);
                return true;
            }
            "up" | "arrowup" if no_cmd_mods => {
                let had_sector = self.command_wheel_state(cx).active_sector().is_some();
                if had_sector {
                    self.step_wheel_ring2_keyboard(-1, cx);
                } else {
                    self.lock_wheel_sector(WheelSector::Ask, true, cx);
                }
                return true;
            }
            _ => {}
        }

        if no_cmd_mods && key.chars().count() == 1 {
            let ch = key.chars().next().expect("single char");
            if let Some(sector) = WheelSector::from_mnemonic(ch) {
                self.lock_wheel_sector(sector, true, cx);
                return true;
            }
            if let Some(num) = ch.to_digit(10).map(|d| d as usize) {
                let active = self.command_wheel_state(cx).active_sector();
                if let Some(sector) = active {
                    if (1..=5).contains(&num) {
                        return self.activate_wheel_ring2_index(sector, num - 1, window, cx);
                    }
                    return true;
                } else if (1..=WheelSector::ALL.len()).contains(&num) {
                    self.lock_wheel_sector(WheelSector::ALL[num - 1], true, cx);
                    return true;
                }
            }
        }
        // Modal Command Wheel captures remaining keystrokes so background workspace shortcuts
        // (`F1`, `⌘⌥1..7`, `⌘,`) never bleed through while the overlay is open.
        true
    }

    fn lock_wheel_sector(
        &mut self,
        sector: WheelSector,
        keyboard_driven: bool,
        cx: &mut Context<Self>,
    ) {
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.wheel.locked_sector = Some(sector);
            st.wheel.hit = WheelHit::Ring1(sector);
            st.wheel.keyboard_driven = keyboard_driven;
        });
        cx.notify();
    }

    fn step_wheel_sector_keyboard(&mut self, delta: isize, cx: &mut Context<Self>) {
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            let next = match st.wheel.active_sector() {
                Some(cur) => cur.stepped(delta),
                None => {
                    if delta >= 0 {
                        WheelSector::Ask
                    } else {
                        WheelSector::Regents
                    }
                }
            };
            st.wheel.locked_sector = Some(next);
            st.wheel.hit = WheelHit::Ring1(next);
            st.wheel.keyboard_driven = true;
        });
        cx.notify();
    }

    fn step_wheel_ring2_keyboard(&mut self, delta: isize, cx: &mut Context<Self>) {
        ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            let sector = st.wheel.active_sector().unwrap_or(WheelSector::Ask);
            let count = st.wheel.snapshot.slice_count(sector);
            let next_idx = match st.wheel.hit {
                WheelHit::Ring2(cur_s, cur_idx) if cur_s == sector => {
                    let n = count as isize;
                    (((cur_idx as isize + delta) % n + n) % n) as usize
                }
                _ => {
                    if delta >= 0 {
                        0
                    } else {
                        count.saturating_sub(1)
                    }
                }
            };
            st.wheel.locked_sector = Some(sector);
            st.wheel.hit = WheelHit::Ring2(sector, next_idx);
            st.wheel.keyboard_driven = true;
        });
        cx.notify();
    }

    fn activate_wheel_ring2_index(
        &mut self,
        sector: WheelSector,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let maybe_item = ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            st.wheel.snapshot.item(sector, idx).cloned()
        });
        let Some(item) = maybe_item else {
            return true;
        };
        if !item.enabled {
            // Strictly non-activatable: keep wheel open with hub surfacing disabled_reason.
            ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
                st.wheel.locked_sector = Some(sector);
                st.wheel.hit = WheelHit::Ring2(sector, idx);
            });
            cx.notify();
            return true;
        }
        self.dismiss_command_wheel(window, cx);
        let _ = self.dispatch_shell_command(item.command, window, cx);
        true
    }

    fn commit_command_wheel_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let st = self.command_wheel_state(cx);
        match st.hit {
            WheelHit::Ring2(sector, idx) => {
                self.activate_wheel_ring2_index(sector, idx, window, cx)
            }
            WheelHit::Ring1(sector) => self.activate_sector_primary(sector, window, cx),
            WheelHit::Center => {
                if let Some(sector) = st.locked_sector {
                    self.activate_sector_primary(sector, window, cx)
                } else {
                    self.dismiss_command_wheel(window, cx);
                    true
                }
            }
        }
    }

    fn activate_sector_primary(
        &mut self,
        sector: WheelSector,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let st = self.command_wheel_state(cx);
        let primary = st
            .snapshot
            .sector_state(sector)
            .and_then(|meta| st.snapshot.find_item(&meta.primary_action_id))
            .cloned();
        let Some(item) = primary else {
            return true;
        };
        if !item.enabled {
            // Disabled primary action must never execute.
            cx.notify();
            return true;
        }
        self.dismiss_command_wheel(window, cx);
        let _ = self.dispatch_shell_command(item.command, window, cx);
        true
    }

    fn handle_wheel_pointer_move(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let changed = ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            let Some(bounds) = st.wheel_canvas_bounds.get() else {
                return false;
            };
            let (dx, dy) = pointer_to_wheel_offset(position, bounds);
            if dx.hypot(dy) > RadialCommandWheelGeometry::RING2_OUTER_RADIUS + 10.0 {
                return false;
            }
            let active = st.wheel.active_sector();
            let snap = &st.wheel.snapshot;
            let next = RadialCommandWheelGeometry::hit_test_with_counts(dx, dy, active, |s| {
                snap.slice_count(s)
            });
            if next == st.wheel.hit {
                return false;
            }
            st.wheel.hit = next;
            st.wheel.keyboard_driven = false;
            match next {
                WheelHit::Center => st.wheel.locked_sector = None,
                WheelHit::Ring1(sec) => {
                    if st.wheel.locked_sector != Some(sec) {
                        st.wheel.locked_sector = None;
                    }
                }
                WheelHit::Ring2(sec, _) => {
                    if st.wheel.locked_sector.is_some_and(|l| l != sec) {
                        st.wheel.locked_sector = None;
                    }
                }
            }
            true
        });
        if changed {
            cx.notify();
        }
    }

    fn handle_wheel_pointer_up(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let decision = ShellOverlayGlobal::mutate(&self.window_id, cx, |st| {
            let bounds = st.wheel_canvas_bounds.get()?;
            let (dx, dy) = pointer_to_wheel_offset(position, bounds);
            if dx.hypot(dy) > RadialCommandWheelGeometry::RING2_OUTER_RADIUS + 10.0 {
                return Some((None, WheelHit::Center, true));
            }
            let prev_locked = st.wheel.locked_sector;
            let active = st.wheel.active_sector();
            let snap = &st.wheel.snapshot;
            let hit = RadialCommandWheelGeometry::hit_test_with_counts(dx, dy, active, |s| {
                snap.slice_count(s)
            });
            Some((prev_locked, hit, false))
        });
        let Some((prev_locked, hit, outside)) = decision else {
            self.dismiss_command_wheel(window, cx);
            return;
        };
        if outside {
            self.dismiss_command_wheel(window, cx);
            return;
        }
        match hit {
            WheelHit::Center => self.dismiss_command_wheel(window, cx),
            WheelHit::Ring1(sector) => {
                if prev_locked == Some(sector) {
                    let _ = self.activate_sector_primary(sector, window, cx);
                } else {
                    self.lock_wheel_sector(sector, false, cx);
                }
            }
            WheelHit::Ring2(sector, idx) => {
                let _ = self.activate_wheel_ring2_index(sector, idx, window, cx);
            }
        }
    }
}

fn pointer_to_wheel_offset(pos: Point<Pixels>, bounds: Bounds<Pixels>) -> (f64, f64) {
    let w = f64::from(bounds.size.width).max(1.0);
    let h = f64::from(bounds.size.height).max(1.0);
    let cx = f64::from(bounds.origin.x) + w / 2.0;
    let cy = f64::from(bounds.origin.y) + h / 2.0;
    let dx = (f64::from(pos.x) - cx) * (RadialCommandWheelGeometry::PANEL_DIAMETER / w);
    let dy = (f64::from(pos.y) - cy) * (RadialCommandWheelGeometry::PANEL_DIAMETER / h);
    (dx, dy)
}

fn tint_hsla(tint: WheelTint, cx: &App) -> Hsla {
    match tint {
        WheelTint::None => hsla(0., 0., 0., 0.),
        WheelTint::Accent => cx.theme().primary,
        WheelTint::Green => cx.theme().green,
        WheelTint::Amber => cx.theme().warning,
        WheelTint::Purple => cx.theme().magenta,
    }
}

fn polygon_annular_wedge(
    center: Point<Pixels>,
    inner_r: f64,
    outer_r: f64,
    start_deg: f64,
    end_deg: f64,
    gap_deg: f64,
) -> Option<Vec<Point<Pixels>>> {
    let lo = start_deg.min(end_deg) + gap_deg / 2.0;
    let hi = start_deg.max(end_deg) - gap_deg / 2.0;
    if hi <= lo {
        return None;
    }
    let steps = ((hi - lo) / 3.0).ceil().max(4.0) as usize;
    let cx = f64::from(center.x);
    let cy = f64::from(center.y);
    let mut pts = Vec::with_capacity((steps + 1) * 2);
    for i in 0..=steps {
        let deg = lo + (hi - lo) * (i as f64 / steps as f64);
        let (ox, oy) = RadialCommandWheelGeometry::polar_point(outer_r, deg);
        pts.push(point(px((cx + ox) as f32), px((cy + oy) as f32)));
    }
    for i in (0..=steps).rev() {
        let deg = lo + (hi - lo) * (i as f64 / steps as f64);
        let (ix, iy) = RadialCommandWheelGeometry::polar_point(inner_r, deg);
        pts.push(point(px((cx + ix) as f32), px((cy + iy) as f32)));
    }
    Some(pts)
}

fn paint_polygon(window: &mut Window, pts: &[Point<Pixels>], fill: Hsla, stroke: Hsla) {
    let mut fill_b = PathBuilder::fill();
    fill_b.add_polygon(pts, true);
    if let Ok(path) = fill_b.build() {
        window.paint_path(path, fill);
    }
    let mut stroke_b = PathBuilder::stroke(px(1.0));
    stroke_b.add_polygon(pts, true);
    if let Ok(path) = stroke_b.build() {
        window.paint_path(path, stroke);
    }
}

fn paint_wedge(
    window: &mut Window,
    center: Point<Pixels>,
    radii: (f64, f64),
    angles: (f64, f64),
    gap_deg: f64,
    fill: Hsla,
    stroke: Hsla,
) {
    if let Some(pts) = polygon_annular_wedge(center, radii.0, radii.1, angles.0, angles.1, gap_deg)
    {
        paint_polygon(window, &pts, fill, stroke);
    }
}

fn paint_circle(window: &mut Window, center: Point<Pixels>, radius: f64, fill: Hsla, stroke: Hsla) {
    const STEPS: usize = 64;
    let cx = f64::from(center.x);
    let cy = f64::from(center.y);
    let pts: Vec<Point<Pixels>> = (0..STEPS)
        .map(|i| {
            let (ox, oy) =
                RadialCommandWheelGeometry::polar_point(radius, (i as f64 / STEPS as f64) * 360.0);
            point(px((cx + ox) as f32), px((cy + oy) as f32))
        })
        .collect();
    paint_polygon(window, &pts, fill, stroke);
}

fn paint_dial_arc(
    window: &mut Window,
    center: Point<Pixels>,
    radius: f64,
    start_deg: f64,
    end_deg: f64,
    color: Hsla,
) {
    let lo = start_deg.min(end_deg);
    let hi = start_deg.max(end_deg);
    if hi <= lo {
        return;
    }
    let steps = ((hi - lo) / 3.0).ceil().max(6.0) as usize;
    let cx = f64::from(center.x);
    let cy = f64::from(center.y);
    let mut b = PathBuilder::stroke(px(2.5));
    for i in 0..=steps {
        let deg = lo + (hi - lo) * (i as f64 / steps as f64);
        let (ox, oy) = RadialCommandWheelGeometry::polar_point(radius, deg);
        let pt = point(px((cx + ox) as f32), px((cy + oy) as f32));
        if i == 0 {
            b.move_to(pt);
        } else {
            b.line_to(pt);
        }
    }
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

fn render_command_wheel_overlay(
    win: &WorkspaceWindow,
    window: &mut Window,
    cx: &mut Context<WorkspaceWindow>,
) -> AnyElement {
    let (wheel, focus_handle, bounds_cell) = {
        let g = cx.global::<ShellOverlayGlobal>();
        let st = g.windows.get(&win.window_id).expect("wheel overlay state");
        (
            st.wheel.clone(),
            st.focus_handle.clone(),
            Rc::clone(&st.wheel_canvas_bounds),
        )
    };
    let vp = window.viewport_size();
    let max_w = (f64::from(vp.width) - 24.0).max(296.0);
    let max_h = (f64::from(vp.height) - 48.0).max(296.0);
    let side = RadialCommandWheelGeometry::PANEL_DIAMETER
        .min(max_w)
        .min(max_h);
    let scale = side / RadialCommandWheelGeometry::PANEL_DIAMETER;
    let half = side / 2.0;

    let active_sector = wheel.active_sector();
    let hovered_item = wheel.hovered_ring2_item().cloned();
    let (hub_title, hub_subtitle, show_posture_dot) = if let Some(item) = hovered_item.as_ref() {
        (
            item.title.clone(),
            item.disabled_reason
                .clone()
                .or_else(|| item.detail.clone())
                .unwrap_or_default(),
            false,
        )
    } else if let Some(sec) = active_sector {
        let sub = wheel
            .snapshot
            .sector_state(sec)
            .map(|s| s.subtitle.clone())
            .unwrap_or_default();
        (sec.title().to_owned(), sub, false)
    } else {
        (
            wheel.snapshot.hub_title.clone(),
            wheel.snapshot.hub_subtitle.clone(),
            true,
        )
    };

    let surface_fill = cx.theme().secondary;
    let elevated_fill = cx.theme().popover;
    let border_col = cx.theme().border;
    let primary_col = cx.theme().primary;
    let fg_col = cx.theme().foreground;
    let muted_col = cx.theme().muted_foreground;
    let selected_fg = hsla(0., 0., 1., 1.);
    let disabled_fill = cx.theme().background.opacity(0.75);
    let disabled_fg = muted_col.opacity(0.55);

    let paint_wheel = wheel.clone();
    let bounds_for_prepaint = Rc::clone(&bounds_cell);
    let wheel_canvas = canvas(
        move |bounds, _, _| {
            bounds_for_prepaint.set(Some(bounds));
            bounds
        },
        move |bounds, _, window, _| {
            let center = bounds.center();
            let s = f64::from(bounds.size.width).min(f64::from(bounds.size.height))
                / RadialCommandWheelGeometry::PANEL_DIAMETER;
            let act = paint_wheel.active_sector();
            if let Some(sec) = act
                && let Some(items) = paint_wheel.snapshot.sectors.get(&sec)
            {
                let slices = RadialCommandWheelGeometry::ring2_slice_angles(sec, items.len());
                for (idx, (item, angles)) in items.iter().zip(slices).enumerate() {
                    let selected = paint_wheel.hit == WheelHit::Ring2(sec, idx) && item.enabled;
                    let fill = if selected {
                        primary_col
                    } else if !item.enabled {
                        disabled_fill
                    } else {
                        elevated_fill
                    };
                    paint_wedge(
                        window,
                        center,
                        (
                            RadialCommandWheelGeometry::RING2_INNER_RADIUS * s,
                            RadialCommandWheelGeometry::RING2_OUTER_RADIUS * s,
                        ),
                        angles,
                        1.4,
                        fill,
                        border_col,
                    );
                }
            }
            for sec in WheelSector::ALL {
                let is_active = act == Some(sec);
                let hidden = paint_wheel
                    .snapshot
                    .sector_state(sec)
                    .is_some_and(|m| m.is_hidden_in_sidebar);
                let fill = if is_active {
                    primary_col
                } else if hidden {
                    disabled_fill
                } else {
                    surface_fill
                };
                paint_wedge(
                    window,
                    center,
                    (
                        RadialCommandWheelGeometry::RING1_INNER_RADIUS * s,
                        RadialCommandWheelGeometry::RING1_OUTER_RADIUS * s,
                    ),
                    sec.ring1_range_degrees(),
                    1.8,
                    fill,
                    border_col,
                );
            }
            paint_circle(
                window,
                center,
                RadialCommandWheelGeometry::HUB_RADIUS * s,
                elevated_fill,
                border_col,
            );
            if let Some(sec) = act {
                let (st_deg, en_deg) = sec.ring1_range_degrees();
                paint_dial_arc(
                    window,
                    center,
                    (RadialCommandWheelGeometry::HUB_RADIUS - 2.0) * s,
                    st_deg + 6.0,
                    en_deg - 6.0,
                    primary_col,
                );
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full();

    let mut ring2_labels: Vec<AnyElement> = Vec::new();
    if let Some(sec) = active_sector
        && let Some(items) = wheel.snapshot.sectors.get(&sec)
    {
        let slices = RadialCommandWheelGeometry::ring2_slice_angles(sec, items.len());
        let r2_mid = (RadialCommandWheelGeometry::RING2_INNER_RADIUS
            + RadialCommandWheelGeometry::RING2_OUTER_RADIUS)
            / 2.0
            * scale;
        let box_w = (76.0 * scale).max(52.0);
        let box_h = (42.0 * scale).max(28.0);
        let r2_font = px((10.5 * scale).clamp(8.5, 11.0) as f32);
        let r2_num_font = px((9.0 * scale).clamp(7.5, 9.5) as f32);
        for (idx, (item, (st, en))) in items.iter().zip(slices).enumerate() {
            let (ox, oy) = RadialCommandWheelGeometry::polar_point(r2_mid, (st + en) / 2.0);
            let selected = wheel.hit == WheelHit::Ring2(sec, idx) && item.enabled;
            let text_col = if selected {
                selected_fg
            } else if !item.enabled {
                disabled_fg
            } else {
                fg_col
            };
            let title_text = item.title.clone();
            let shortcut_num = wheel.keyboard_driven.then(|| (idx + 1).to_string());
            ring2_labels.push(
                v_flex()
                    .id(ElementId::Name(format!("wheel-item-{}", item.id).into()))
                    .absolute()
                    .left(px((half + ox - box_w / 2.0) as f32))
                    .top(px((half + oy - box_h / 2.0) as f32))
                    .w(px(box_w as f32))
                    .h(px(box_h as f32))
                    .overflow_hidden()
                    .items_center()
                    .justify_center()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .when(item.is_active, |el| {
                                el.child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(
                                    if selected {
                                        selected_fg
                                    } else {
                                        cx.theme().green
                                    },
                                ))
                            })
                            .child(
                                div()
                                    .text_size(r2_font)
                                    .font_semibold()
                                    .text_color(text_col)
                                    .text_center()
                                    .child(title_text),
                            ),
                    )
                    .when_some(shortcut_num, |el, num| {
                        el.child(
                            div()
                                .text_size(r2_num_font)
                                .text_color(if selected {
                                    selected_fg.opacity(0.85)
                                } else {
                                    muted_col
                                })
                                .child(num),
                        )
                    })
                    .test_support()
                    .into_any_element(),
            );
        }
    }

    let r1_mid = (RadialCommandWheelGeometry::RING1_INNER_RADIUS
        + RadialCommandWheelGeometry::RING1_OUTER_RADIUS)
        / 2.0
        * scale;
    let r1_w = (68.0 * scale).max(46.0);
    let r1_h = (36.0 * scale).max(24.0);
    let r1_font = px((11.0 * scale).clamp(8.5, 11.5) as f32);
    let r1_key_font = px((9.0 * scale).clamp(7.5, 9.5) as f32);
    let ring1_labels: Vec<AnyElement> = WheelSector::ALL
        .into_iter()
        .map(|sec| {
            let (ox, oy) = RadialCommandWheelGeometry::polar_point(r1_mid, sec.center_degrees());
            let selected = active_sector == Some(sec);
            let meta = wheel.snapshot.sector_state(sec);
            let hidden = meta.is_some_and(|m| m.is_hidden_in_sidebar);
            let badge_count = meta.map_or(0, |m| m.badge_count);
            let badge_tint = meta.map_or(WheelTint::None, |m| m.badge_tint);
            let text_col = if selected {
                selected_fg
            } else if hidden {
                disabled_fg
            } else {
                fg_col
            };
            let dot_col = if selected {
                selected_fg
            } else {
                tint_hsla(badge_tint, cx)
            };
            v_flex()
                .id(ElementId::Name(
                    format!("wheel-sector-{}", sec.slug()).into(),
                ))
                .absolute()
                .left(px((half + ox - r1_w / 2.0) as f32))
                .top(px((half + oy - r1_h / 2.0) as f32))
                .w(px(r1_w as f32))
                .h(px(r1_h as f32))
                .overflow_hidden()
                .items_center()
                .justify_center()
                .child(
                    h_flex()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .child(
                            div()
                                .text_size(r1_font)
                                .font_semibold()
                                .text_color(text_col)
                                .child(sec.title()),
                        )
                        .when(badge_count > 0, |el| {
                            el.child(
                                div()
                                    .px_1()
                                    .rounded_full()
                                    .bg(dot_col)
                                    .text_size(r1_key_font)
                                    .font_semibold()
                                    .text_color(if selected { primary_col } else { selected_fg })
                                    .child(if badge_count > 9 {
                                        "9+".to_owned()
                                    } else {
                                        badge_count.to_string()
                                    }),
                            )
                        })
                        .when(badge_count == 0 && badge_tint != WheelTint::None, |el| {
                            el.child(div().w(px(5.5)).h(px(5.5)).rounded_full().bg(dot_col))
                        }),
                )
                .when(wheel.keyboard_driven, |el| {
                    el.child(
                        div()
                            .text_size(r1_key_font)
                            .text_color(if selected {
                                selected_fg.opacity(0.8)
                            } else {
                                muted_col
                            })
                            .child(sec.mnemonic().to_ascii_uppercase().to_string()),
                    )
                })
                .test_support()
                .into_any_element()
        })
        .collect();

    let hub_r = RadialCommandWheelGeometry::HUB_RADIUS * scale;
    let hub_title_font = px((12.0 * scale).clamp(9.0, 12.0) as f32);
    let hub_sub_font = px((9.5 * scale).clamp(8.0, 10.0) as f32);
    let hub_dot_col = tint_hsla(wheel.snapshot.hub_tint, cx);
    let hub_el = v_flex()
        .id("wheel-hub")
        .absolute()
        .left(px((half - hub_r) as f32))
        .top(px((half - hub_r) as f32))
        .w(px((hub_r * 2.0) as f32))
        .h(px((hub_r * 2.0) as f32))
        .rounded_full()
        .overflow_hidden()
        .px_2()
        .items_center()
        .justify_center()
        .gap_0p5()
        .child(
            h_flex()
                .items_center()
                .justify_center()
                .gap_1()
                .when(
                    show_posture_dot && wheel.snapshot.hub_tint != WheelTint::None,
                    |el| el.child(div().w(px(6.5)).h(px(6.5)).rounded_full().bg(hub_dot_col)),
                )
                .child(
                    div()
                        .id("wheel-hub-title")
                        .text_size(hub_title_font)
                        .font_semibold()
                        .text_color(fg_col)
                        .text_center()
                        .child(hub_title)
                        .test_support(),
                ),
        )
        .when(!hub_subtitle.is_empty(), |el| {
            el.child(
                div()
                    .id("wheel-hub-subtitle")
                    .text_size(hub_sub_font)
                    .text_color(muted_col)
                    .text_center()
                    .child(hub_subtitle)
                    .test_support(),
            )
        })
        .test_support();

    let stage = div()
        .id("command-wheel-surface")
        .relative()
        .w(px(side as f32))
        .h(px(side as f32))
        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
            this.handle_wheel_pointer_move(ev.position, cx);
        }))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                cx.stop_propagation();
                this.handle_wheel_pointer_up(ev.position, window, cx);
            }),
        )
        .child(wheel_canvas)
        .children(ring2_labels)
        .children(ring1_labels)
        .child(hub_el)
        .test_support();

    let wheel_hotkey = crate::spheres::settings::shortcut_display_for(
        &win.window_id,
        &win.service.db_path(),
        "command_wheel",
        cx,
    );
    v_flex()
        .id("command-wheel-backdrop")
        .key_context(COMMAND_WHEEL_KEY_CONTEXT)
        .absolute()
        .inset_0()
        .size_full()
        .occlude()
        .track_focus(&focus_handle)
        .bg(hsla(0., 0., 0., 0.36))
        .items_center()
        .justify_center()
        .gap_2()
        .on_action(cx.listener(|this, _: &WheelTabNext, _, cx| {
            this.step_wheel_sector_keyboard(1, cx);
        }))
        .on_action(cx.listener(|this, _: &WheelTabPrev, _, cx| {
            this.step_wheel_sector_keyboard(-1, cx);
        }))
        .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
            if this.handle_shell_shortcut(&ev.keystroke, window, cx) {
                cx.stop_propagation();
            }
        }))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.dismiss_command_wheel(window, cx);
            }),
        )
        .child(stage)
        .child(
            div()
                .max_w_full()
                .mx_2()
                .px_2p5()
                .py_1()
                .rounded_full()
                .bg(elevated_fill)
                .border_1()
                .border_color(border_col)
                .text_xs()
                .text_color(muted_col)
                .text_center()
                .child(format!(
                    "{wheel_hotkey} · A/L/C/P/W/R · 1–6 · ↑↓←→ · Backspace · Enter · Esc"
                )),
        )
        .test_support()
        .into_any_element()
}

fn render_quick_bar_overlay(
    win: &WorkspaceWindow,
    _window: &mut Window,
    cx: &mut Context<WorkspaceWindow>,
) -> AnyElement {
    let (qb, focus_handle) = {
        let g = cx.global::<ShellOverlayGlobal>();
        let st = g.windows.get(&win.window_id).expect("quick bar state");
        (st.quick_bar.clone(), st.focus_handle.clone())
    };
    let (profile, offline) = win.live_posture_core(cx);
    let shell_profile = from_core_profile(profile);
    let effective_route =
        if QuickBarModel::route_allowed(&qb.model.selected_route, shell_profile, offline) {
            qb.model.selected_route.clone()
        } else {
            "local".to_owned()
        };
    let (pill_label, pill_tone) = if offline {
        ("Strict Offline", PrivacyBadgeTone::LocalOnly)
    } else {
        match profile {
            SecurityProfile::LocalOnly => ("On this device", PrivacyBadgeTone::LocalOnly),
            SecurityProfile::AnonCloud => ("Anonymous cloud", PrivacyBadgeTone::AnonymousTor),
            SecurityProfile::PrivateCloud => ("Cloud allowed", PrivacyBadgeTone::PrivateCloud),
        }
    };

    let qb_hotkey = crate::spheres::settings::shortcut_display_for(
        &win.window_id,
        &win.service.db_path(),
        "quick_bar",
        cx,
    );
    let route_buttons = [
        ("quick-bar-route-local", "local", "Local"),
        ("quick-bar-route-zkapi", "zkapi", "Anon"),
        ("quick-bar-route-near", "near", "Cloud"),
    ]
    .into_iter()
    .map(|(btn_id, route_id, label)| {
        let allowed = QuickBarModel::route_allowed(route_id, shell_profile, offline);
        let selected = effective_route == route_id;
        let mut btn = Button::new(btn_id)
            .xsmall()
            .disabled(!allowed)
            .label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                let _ = this.select_quick_bar_route(route_id, cx);
            }));
        btn = if selected { btn.primary() } else { btn.ghost() };
        btn
    });

    let input_el: AnyElement = if let Some(ref inp) = qb.input {
        Input::new(inp)
            .id("quick-bar-input")
            .w_full()
            .into_any_element()
    } else {
        div()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child("Quick Bar initializing…")
            .into_any_element()
    };

    let run_view = win.inspect_quick_bar_run(qb.active_run.as_ref());
    let has_inline_panel = run_view.is_running
        || run_view.answer_text.is_some()
        || run_view.error_text.is_some()
        || run_view.cancelled;
    let has_draft_content = !qb.model.draft.trim().is_empty()
        || qb
            .input
            .as_ref()
            .is_some_and(|i| !i.read(cx).value().trim().is_empty());

    let inline_panel: Option<AnyElement> = has_inline_panel.then(|| {
        let copy_text = run_view.answer_text.clone();
        v_flex()
            .id("quick-bar-answer-panel")
            .w_full()
            .p_2p5()
            .gap_1p5()
            .rounded(px(8.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(if run_view.error_text.is_some() {
                cx.theme().warning
            } else {
                cx.theme().border
            })
            .when_some(run_view.activity_label.clone(), |el, activity| {
                el.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .id("quick-bar-activity")
                                .text_xs()
                                .font_semibold()
                                .text_color(cx.theme().primary)
                                .child(activity)
                                .test_support(),
                        )
                        .child(
                            Button::new("quick-bar-stop")
                                .xsmall()
                                .danger()
                                .label("Stop")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let _ = this.cancel_quick_bar_run(cx);
                                })),
                        ),
                )
            })
            .when_some(run_view.error_text.clone(), |el, err| {
                el.child(
                    div()
                        .id("quick-bar-error")
                        .text_xs()
                        .text_color(cx.theme().warning)
                        .child(err)
                        .test_support(),
                )
            })
            .when(run_view.cancelled, |el| {
                el.child(
                    div()
                        .id("quick-bar-cancelled")
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Request stopped.")
                        .test_support(),
                )
            })
            .when_some(run_view.answer_text.clone(), |el, answer| {
                el.child(
                    div()
                        .id("quick-bar-answer-text")
                        .w_full()
                        .max_h(px(200.))
                        .overflow_y_scroll()
                        .text_xs()
                        .text_color(cx.theme().foreground)
                        .child(answer)
                        .test_support(),
                )
            })
            .when(run_view.answer_text.is_some(), |el| {
                el.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(run_view.footer.clone().unwrap_or_default()),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .when_some(copy_text, |row, ans| {
                                    row.child(
                                        Button::new("quick-bar-copy-answer")
                                            .xsmall()
                                            .ghost()
                                            .label("Copy")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    ans.clone(),
                                                ));
                                                ShellOverlayGlobal::mutate(
                                                    &this.window_id,
                                                    cx,
                                                    |st| {
                                                        st.quick_bar.last_status = Some(
                                                            "Copied Quick Bar answer.".to_owned(),
                                                        );
                                                    },
                                                );
                                                cx.notify();
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("quick-bar-save-answer-inbox")
                                        .xsmall()
                                        .ghost()
                                        .label("Save Answer to Inbox")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let _ =
                                                this.save_quick_bar_to_private_inbox(window, cx);
                                        })),
                                ),
                        ),
                )
            })
            .test_support()
            .into_any_element()
    });

    let card = v_flex()
        .id("quick-bar-surface")
        .w_full()
        .max_w(px(540.))
        .mx_3()
        .p_3()
        .gap_2p5()
        .rounded(px(12.))
        .bg(cx.theme().popover)
        .border_1()
        .border_color(cx.theme().border)
        .shadow_lg()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_up(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .flex_wrap()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_sm().font_semibold().child("Quick Bar"))
                        .child(privacy_pill(pill_label, pill_tone, cx)),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_1()
                        .children(route_buttons)
                        .child(
                            Button::new("quick-bar-close")
                                .xsmall()
                                .ghost()
                                .label("Esc")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.dismiss_quick_bar(window, cx);
                                })),
                        ),
                ),
        )
        .child(input_el)
        .children(inline_panel)
        .when_some(qb.last_status, |el, msg| {
            el.child(
                div()
                    .id("quick-bar-status")
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(msg)
                    .test_support(),
            )
        })
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "{qb_hotkey} · Main chat draft stays untouched · Enter to send"
                        )),
                )
                .child(
                    h_flex()
                        .gap_1p5()
                        .child(
                            Button::new("quick-bar-save-inbox")
                                .xsmall()
                                .ghost()
                                .disabled(!has_draft_content)
                                .label("Save to Inbox")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let _ = this.save_quick_bar_draft_to_private_inbox(window, cx);
                                })),
                        )
                        .child(
                            Button::new("quick-bar-open-in-chat")
                                .xsmall()
                                .ghost()
                                .label("Open in Chat")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let _ = this.open_quick_bar_in_chat(window, cx);
                                })),
                        )
                        .child(
                            Button::new("quick-bar-send")
                                .xsmall()
                                .primary()
                                .label("Send")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let _ = this.submit_quick_bar_send(window, cx);
                                })),
                        ),
                ),
        )
        .test_support();

    div()
        .id("quick-bar-backdrop")
        .absolute()
        .inset_0()
        .size_full()
        .occlude()
        .track_focus(&focus_handle)
        .bg(hsla(0., 0., 0., 0.30))
        .flex()
        .items_start()
        .justify_center()
        .pt(px(72.))
        .on_action(
            cx.listener(|this, _: &gpui_kit::base::input::Escape, window, cx| {
                this.dismiss_quick_bar(window, cx);
            }),
        )
        .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
            if this.handle_shell_shortcut(&ev.keystroke, window, cx) {
                cx.stop_propagation();
            }
        }))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.dismiss_quick_bar(window, cx);
            }),
        )
        .child(card)
        .test_support()
        .into_any_element()
}
