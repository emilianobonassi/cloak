//! Sphere navigation router, single typed `CloakDestination` dispatch, keyboard shortcuts,
//! Command Wheel dispatch, tray actions, and single-instance activation signal handling.

pub mod command_wheel;
pub use command_wheel::{CommandWheelOverlayState, QuickBarOverlayState};

use crate::spheres::settings::ExternalConfirmOrigin;
use crate::state::{CloakSphere, HostReadOnlyStore};
use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::{LifecycleEvent, TrayMenuAction, build_redacted_notification};
use cloak_platform::chrome::{
    AppsSubRoute, CloakDestination, CloudSubRoute, LocalSubRoute, PrivateFundsSubRoute,
    RegentsSubRoute, SettingsSubRoute, ShellCommand, ShellSecurityProfile, WorkSubRoute,
};
use cloak_ui_kit::mark_deep_link_consumed;
use gpui_kit::*;
use std::collections::BTreeMap;

pub fn to_core_profile(profile: ShellSecurityProfile) -> SecurityProfile {
    match profile {
        ShellSecurityProfile::LocalOnly => SecurityProfile::LocalOnly,
        ShellSecurityProfile::AnonCloud => SecurityProfile::AnonCloud,
        ShellSecurityProfile::PrivateCloud => SecurityProfile::PrivateCloud,
    }
}

pub fn from_core_profile(profile: SecurityProfile) -> ShellSecurityProfile {
    match profile {
        SecurityProfile::LocalOnly => ShellSecurityProfile::LocalOnly,
        SecurityProfile::AnonCloud => ShellSecurityProfile::AnonCloud,
        SecurityProfile::PrivateCloud => ShellSecurityProfile::PrivateCloud,
    }
}

struct RouterWindowState {
    last_destination: Option<(u64, CloakDestination)>,
    consumed_nav_seq: u64,
    bound_window_id: Option<WindowId>,
    _close_sub: Option<Subscription>,
}

#[derive(Default)]
struct RouterGlobal {
    nav_seq: u64,
    latest: Option<(u64, CloakDestination)>,
    windows: BTreeMap<String, RouterWindowState>,
}

impl Global for RouterGlobal {}

/// Returns the latest monotonically sequenced typed activation `(nav_seq, CloakDestination)`
/// recorded by the router so every sphere can consume typed destinations without string parsing.
pub fn latest_destination(cx: &App) -> Option<(u64, CloakDestination)> {
    cx.try_global::<RouterGlobal>()
        .and_then(|g| g.latest.clone())
}

/// Returns the latest monotonically sequenced typed activation for a specific window.
pub fn latest_destination_for_window(window_id: &str, cx: &App) -> Option<(u64, CloakDestination)> {
    cx.try_global::<RouterGlobal>()
        .and_then(|g| g.windows.get(window_id))
        .and_then(|st| st.last_destination.clone())
}

/// Consumes the latest typed destination for `window_id` at most once per monotonic `nav_seq`
/// when `matches_sphere` returns `true` (preserving side-effect-free reads on
/// `latest_destination_for_window` while allowing repeated identical deep links to re-apply).
pub(crate) fn consume_destination_for_window(
    window_id: &str,
    cx: &mut App,
    matches_sphere: impl FnOnce(&CloakDestination) -> bool,
) -> Option<CloakDestination> {
    let (seq, dest) = latest_destination_for_window(window_id, cx)?;
    let already_consumed = cx
        .try_global::<RouterGlobal>()
        .and_then(|g| g.windows.get(window_id))
        .is_some_and(|st| seq <= st.consumed_nav_seq);
    if already_consumed || !matches_sphere(&dest) {
        return None;
    }
    cx.update_global::<RouterGlobal, _>(|g, _| {
        if let Some(st) = g.windows.get_mut(window_id) {
            st.consumed_nav_seq = st.consumed_nav_seq.max(seq);
        }
    });
    Some(dest)
}

impl RouterGlobal {
    fn record_destination(
        window_id: &str,
        dest: CloakDestination,
        window: &mut Window,
        cx: &mut App,
    ) -> u64 {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
        }
        let live_win_id = window.window_handle().window_id();
        let needs_bind = cx
            .global::<Self>()
            .windows
            .get(window_id)
            .is_none_or(|st| st.bound_window_id != Some(live_win_id));
        let close_sub = needs_bind.then(|| {
            let win_key = window_id.to_owned();
            cx.on_window_closed(move |cx, closed_id| {
                if closed_id == live_win_id && cx.has_global::<Self>() {
                    let should_remove = cx
                        .global::<Self>()
                        .windows
                        .get(&win_key)
                        .is_some_and(|st| st.bound_window_id == Some(closed_id));
                    if should_remove {
                        cx.update_global::<Self, _>(|g, _| {
                            let removed_seq = g
                                .windows
                                .remove(&win_key)
                                .and_then(|w| w.last_destination.map(|(s, _)| s));
                            if g.windows.is_empty() {
                                g.latest = None;
                            } else if g
                                .latest
                                .as_ref()
                                .is_some_and(|(s, _)| Some(*s) == removed_seq)
                            {
                                g.latest = g
                                    .windows
                                    .values()
                                    .filter_map(|w| w.last_destination.clone())
                                    .max_by_key(|(s, _)| *s);
                            }
                        });
                    }
                }
            })
        });
        cx.update_global::<Self, u64>(|g, _| {
            g.nav_seq = g.nav_seq.saturating_add(1);
            let seq = g.nav_seq;
            g.latest = Some((seq, dest.clone()));
            let entry =
                g.windows
                    .entry(window_id.to_owned())
                    .or_insert_with(|| RouterWindowState {
                        last_destination: None,
                        consumed_nav_seq: 0,
                        bound_window_id: None,
                        _close_sub: None,
                    });
            entry.last_destination = Some((seq, dest));
            if let Some(sub) = close_sub {
                entry.bound_window_id = Some(live_win_id);
                entry._close_sub = Some(sub);
            }
            seq
        })
    }
}

impl WorkspaceWindow {
    pub fn last_routed_destination(&self, cx: &App) -> Option<CloakDestination> {
        latest_destination_for_window(&self.window_id, cx).map(|(_, dest)| dest)
    }

    pub fn latest_routed_destination(&self, cx: &App) -> Option<(u64, CloakDestination)> {
        latest_destination_for_window(&self.window_id, cx)
    }

    pub fn select_sphere(
        &mut self,
        target: CloakSphere,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_sphere == CloakSphere::PrivateFunds
            && target != CloakSphere::PrivateFunds
            && let Ok(ack) = self
                .service
                .handle_lifecycle_event(LifecycleEvent::LeavePrivateFunds)
        {
            self.funds.update(cx, |f, cx| {
                f.deactivated_message = Some(ack.message);
                cx.notify();
            });
            self.active_review = None;
            self.refresh_all_stores(cx);
        }
        if self.help_open {
            self.help_open = false;
            self.clear_shared_external_browser_confirm(ExternalConfirmOrigin::Help, cx);
        }
        self.active_sphere = target;
        if target == CloakSphere::Chat {
            self.mark_chat_sphere_visited(cx);
        } else if target == CloakSphere::Local {
            self.refresh_preferences_store(cx);
            self.sync_candidate_input(window, cx);
        }
        window.focus(&self.window_focus, cx);
        cx.notify();
    }

    pub(crate) fn refresh_host_readonly_store(&mut self, cx: &mut Context<Self>) {
        let host = self.service.readonly_host_snapshot();
        if let Ok(tray) = self.service.tray_status_projection() {
            self.host_readonly.update(cx, |store, cx| {
                store.host = host;
                store.tray = tray;
                cx.notify();
            });
        }
    }

    pub fn host_readonly_state(&self, cx: &App) -> HostReadOnlyStore {
        self.host_readonly.read(cx).clone()
    }

    /// Consumes any pending single-instance activation signal, focuses this window, and routes it.
    pub fn poll_activation_signal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(sig) = self
            .instance_lock
            .as_ref()
            .and_then(|lock| lock.take_activation_signal())
        else {
            return false;
        };
        window.activate_window();
        if let Some(url) = sig.requested_url.as_deref() {
            let _ = self.apply_deep_link(url, window, cx);
        } else if let Some(sphere) = sig.requested_sphere.as_deref() {
            let _ = self.apply_deep_link(&format!("cloak://{sphere}"), window, cx);
        }
        true
    }

    /// Dispatches a `cloak://` or `cloak-dev://` deep link via typed `ShellCommand` /
    /// `CloakDestination` without echoing secrets, writing host files, or allowing untrusted URLs
    /// to mutate security posture / lifecycle state.
    pub fn apply_deep_link(
        &mut self,
        raw_url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let parsed = match ShellCommand::parse_cloak_url(raw_url) {
            Ok(cmd) => cmd,
            Err(err) => {
                self.host_readonly.update(cx, |h, cx| {
                    h.last_deep_link = Some(format!("Rejected deep link: {err}"));
                    cx.notify();
                });
                cx.notify();
                return false;
            }
        };
        if !parsed.is_allowed_from_deep_link() {
            self.host_readonly.update(cx, |h, cx| {
                h.last_deep_link =
                    Some("Rejected deep link: Privileged shell command blocked from URL.".into());
                cx.notify();
            });
            cx.notify();
            return false;
        }
        let mut dest = match parsed {
            ShellCommand::Navigate(d) => d,
            cmd => {
                let _ = self.service.handle_deep_link(raw_url);
                self.host_readonly.update(cx, |h, cx| {
                    h.last_deep_link = Some(format!("Deep link executed shell command ({cmd:?})"));
                    cx.notify();
                });
                return self.dispatch_shell_command(cmd, window, cx);
            }
        };
        if let CloakDestination::Work { item_id, .. } | CloakDestination::Regents { item_id, .. } =
            &mut dest
            && item_id.is_none()
        {
            *item_id = extract_safe_query_item_id(raw_url);
        }
        if matches!(dest, CloakDestination::OAuthCallbackRedacted { .. }) {
            // Capture in-memory PKCE parameters + redacted audit record in `DesktopService`.
            if let Err(err) = self.service.handle_deep_link(raw_url) {
                self.host_readonly.update(cx, |h, cx| {
                    h.last_deep_link = Some(format!("Rejected deep link: {err}"));
                    cx.notify();
                });
                cx.notify();
                return false;
            }
        } else {
            // Best-effort redacted audit log in `DesktopService` for standard host routes.
            let _ = self.service.handle_deep_link(raw_url);
        }
        self.navigate_destination(dest, window, cx)
    }

    /// Routes any typed `CloakDestination` cleanly across all 8 spheres, nested sub-views,
    /// Work `item_id` preservation, all 10 Settings tabs, and Offline Help pages/anchors.
    pub fn navigate_destination(
        &mut self,
        dest: CloakDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.dismiss_command_wheel(window, cx);
        self.dismiss_quick_bar(window, cx);
        match &dest {
            CloakDestination::Chat { item_id } => {
                if let Some(tid) = item_id.as_deref() {
                    let _ = self.service.workspace_select_thread(tid);
                    self.refresh_all_stores(cx);
                }
                let sub = item_id.as_deref().unwrap_or("default");
                self.record_deep_link_summary(CloakSphere::Chat, sub, cx);
                RouterGlobal::record_destination(&self.window_id, dest, window, cx);
                self.select_sphere(CloakSphere::Chat, window, cx);
                true
            }
            CloakDestination::Local { sub } => {
                let slug = sub.canonical_slug();
                self.record_deep_link_summary(CloakSphere::Local, slug, cx);
                RouterGlobal::record_destination(&self.window_id, dest, window, cx);
                self.sync_local_from_router(cx);
                self.select_sphere(CloakSphere::Local, window, cx);
                true
            }
            CloakDestination::Cloud { sub } => {
                self.record_deep_link_summary(CloakSphere::Cloud, sub.canonical_slug(), cx);
                RouterGlobal::record_destination(&self.window_id, dest, window, cx);
                self.sync_cloud_from_router(cx);
                self.select_sphere(CloakSphere::Cloud, window, cx);
                true
            }
            CloakDestination::Apps { sub } => {
                self.record_deep_link_summary(CloakSphere::Apps, sub.canonical_slug(), cx);
                RouterGlobal::record_destination(&self.window_id, dest, window, cx);
                self.sync_apps_from_router(cx);
                self.select_sphere(CloakSphere::Apps, window, cx);
                true
            }
            CloakDestination::PrivateFunds { sub } => {
                let slug = sub.canonical_slug();
                self.funds.update(cx, |f, cx| {
                    f.selected_rail = slug.to_owned();
                    cx.notify();
                });
                self.record_deep_link_summary(CloakSphere::PrivateFunds, slug, cx);
                RouterGlobal::record_destination(&self.window_id, dest, window, cx);
                self.sync_private_funds_from_router(window, cx);
                self.select_sphere(CloakSphere::PrivateFunds, window, cx);
                true
            }
            CloakDestination::Work { sub, item_id } => {
                let slug = sub.canonical_slug();
                let summary_sub = match item_id.as_deref() {
                    Some(id) => format!("{slug}/{id}"),
                    None => slug.to_owned(),
                };
                self.record_deep_link_summary(CloakSphere::Work, &summary_sub, cx);
                if let Some(id) = item_id.as_deref() {
                    let notice = format!("Opened Local Work ({slug}) item {id}.");
                    self.session.update(cx, |s, cx| {
                        s.last_notice = Some(notice);
                        cx.notify();
                    });
                }
                RouterGlobal::record_destination(&self.window_id, dest, window, cx);
                self.sync_work_from_router(cx);
                self.select_sphere(CloakSphere::Work, window, cx);
                true
            }
            CloakDestination::Regents { sub, item_id } => {
                let slug = sub.canonical_slug();
                let summary_sub = match item_id.as_deref() {
                    Some(id) => format!("{slug}/{id}"),
                    None => slug.to_owned(),
                };
                self.record_consumed_deep_link_summary(CloakSphere::Regents, &summary_sub, cx);
                if let Some(id) = item_id.as_deref() {
                    let notice = format!("Opened Regents ({slug}) item {id}.");
                    self.session.update(cx, |s, cx| {
                        s.last_notice = Some(notice);
                        cx.notify();
                    });
                }
                RouterGlobal::record_destination(&self.window_id, dest, window, cx);
                self.sync_regents_from_router(cx);
                self.select_sphere(CloakSphere::Regents, window, cx);
                true
            }
            CloakDestination::Settings { sub } => {
                let sub_copy = *sub;
                self.record_deep_link_summary(CloakSphere::Settings, sub_copy.canonical_slug(), cx);
                RouterGlobal::record_destination(&self.window_id, dest, window, cx);
                self.sync_settings_from_router(window, cx);
                self.select_sphere(CloakSphere::Settings, window, cx);
                true
            }
            CloakDestination::Help { page_key, anchor } => {
                let resolved_key = match page_key.as_deref() {
                    Some(raw) => match self.help_catalog.resolve_page_key(raw) {
                        Some(meta) => Some(meta.key.clone()),
                        None => {
                            self.host_readonly.update(cx, |h, cx| {
                                h.last_deep_link = Some(format!(
                                    "Rejected deep link: Offline guide topic not found ({raw})."
                                ));
                                cx.notify();
                            });
                            cx.notify();
                            return false;
                        }
                    },
                    None => None,
                };
                let label = resolved_key.as_deref().unwrap_or("default").to_owned();
                let anchor_copy = anchor.clone();
                let normalized_dest = CloakDestination::Help {
                    page_key: resolved_key.clone(),
                    anchor: anchor_copy.clone(),
                };
                self.host_readonly.update(cx, |h, cx| {
                    h.last_deep_link = Some(format!("Deep link routed to Help ({label})"));
                    cx.notify();
                });
                RouterGlobal::record_destination(&self.window_id, normalized_dest, window, cx);
                self.open_help_guide_at(resolved_key.as_deref(), anchor_copy, window, cx);
                true
            }
            CloakDestination::OAuthCallbackRedacted { provider } => {
                let note = format!(
                    "Redacted OAuth callback for {provider} received (in-memory PKCE handoff ready)."
                );
                self.host_readonly.update(cx, |h, cx| {
                    h.last_deep_link = Some(note.clone());
                    h.last_notification = Some(build_redacted_notification(
                        "cloak.oauth.redacted",
                        "oauth",
                        "OAuth callback verified",
                        &note,
                        false,
                    ));
                    cx.notify();
                });
                RouterGlobal::record_destination(&self.window_id, dest, window, cx);
                self.select_sphere(CloakSphere::Settings, window, cx);
                true
            }
        }
    }

    /// Dispatches any typed [`ShellCommand`] from the Radial Command Wheel, Quick Bar, shortcuts,
    /// Settings Developer preview, or deep links cleanly without conflating commands and routes.
    pub fn dispatch_shell_command(
        &mut self,
        cmd: ShellCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.bind_shell_overlay_window_close(window, cx);
        match cmd {
            ShellCommand::Navigate(dest) => self.navigate_destination(dest, window, cx),
            ShellCommand::ToggleCommandWheel => {
                self.toggle_command_wheel(window, cx);
                true
            }
            ShellCommand::ToggleQuickBar => {
                self.toggle_quick_bar(window, cx);
                true
            }
            ShellCommand::NewLocalChat => self.exec_new_local_chat(window, cx),
            ShellCommand::NewCloudChat => self.exec_new_cloud_chat(window, cx),
            ShellCommand::SetSecurityProfile(profile) => {
                self.dismiss_command_wheel(window, cx);
                let offline = self
                    .service
                    .snapshot()
                    .map(|s| s.offline_session_enforced)
                    .unwrap_or_else(|_| self.session.read(cx).offline_session_enforced);
                if offline && profile != ShellSecurityProfile::LocalOnly {
                    self.record_shell_hud_notice(
                        "cloak.profile.offline_blocked",
                        "privacy",
                        "Offline Session active",
                        "Offline Session is active — disable Offline Session in Settings -> General before enabling cloud profiles.",
                        cx,
                    );
                    return false;
                }
                let core_profile = to_core_profile(profile);
                if let Err(err) = self
                    .service
                    .handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(core_profile))
                {
                    self.record_shell_hud_notice(
                        "cloak.profile.error",
                        "privacy",
                        "Security Profile unchanged",
                        &format!("Could not update Security Profile: {err}"),
                        cx,
                    );
                    return false;
                }
                // `SecurityProfileChanged` hard-locks the session; unconditionally purge all
                // transient shell overlays (including Quick Bar's sensitive input buffer).
                self.close_shell_overlays_for_lock(window, cx);
                self.close_review(window, cx);
                self.on_settings_hard_lock(cx);
                self.refresh_all_stores(cx);
                self.refresh_host_readonly_store(cx);
                self.clamp_overlays_for_posture(cx);
                let label = match profile {
                    ShellSecurityProfile::LocalOnly => "Local only",
                    ShellSecurityProfile::AnonCloud => "Anon only",
                    ShellSecurityProfile::PrivateCloud => "All modes",
                };
                self.record_shell_hud_notice(
                    "cloak.profile.changed",
                    "privacy",
                    "Security Profile updated",
                    &format!("Security Profile set to {label}."),
                    cx,
                );
                true
            }
            ShellCommand::TogglePauseApps => {
                self.dismiss_command_wheel(window, cx);
                self.execute_tray_action(TrayMenuAction::TogglePause, window, cx);
                true
            }
            ShellCommand::ScrubClipboard => self.exec_scrub_clipboard(window, cx),
            ShellCommand::LockNow => {
                self.close_shell_overlays_for_lock(window, cx);
                self.execute_tray_action(TrayMenuAction::LockNow, window, cx);
                true
            }
            ShellCommand::CheckUpdates => {
                self.dismiss_command_wheel(window, cx);
                self.dismiss_quick_bar(window, cx);
                self.execute_tray_action(TrayMenuAction::CheckUpdates, window, cx);
                true
            }
            ShellCommand::Quit => {
                self.close_shell_overlays_for_lock(window, cx);
                self.execute_tray_action(TrayMenuAction::Quit, window, cx);
                true
            }
        }
    }

    /// Dispatches a 6-sector Radial Command Wheel action ID via typed [`ShellCommand`].
    pub fn dispatch_wheel_action(
        &mut self,
        action_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match ShellCommand::from_wheel_action(action_id) {
            Some(cmd) => self.dispatch_shell_command(cmd, window, cx),
            None => false,
        }
    }

    fn record_deep_link_summary(&mut self, sphere: CloakSphere, sub: &str, cx: &mut Context<Self>) {
        let summary = format!("Deep link routed to {} ({sub})", sphere.full_title());
        self.host_readonly.update(cx, |h, cx| {
            h.last_deep_link = Some(summary);
            cx.notify();
        });
    }

    fn record_consumed_deep_link_summary(
        &mut self,
        sphere: CloakSphere,
        sub: &str,
        cx: &mut Context<Self>,
    ) {
        let summary = mark_deep_link_consumed(&format!(
            "Deep link routed to {} ({sub})",
            sphere.full_title()
        ));
        self.host_readonly.update(cx, |h, cx| {
            h.last_deep_link = Some(summary);
            cx.notify();
        });
    }

    /// Executes a platform-agnostic Tray / Menu action model command.
    pub fn execute_tray_action(
        &mut self,
        action: TrayMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(dest) = tray_nav_destination(action) {
            let _ = self.navigate_destination(dest, window, cx);
            cx.notify();
            return;
        }
        match action {
            TrayMenuAction::TogglePause => {
                let current_paused = self
                    .service
                    .snapshot()
                    .map(|s| s.apps_paused)
                    .unwrap_or_else(|_| self.session.read(cx).apps_paused);
                let next = !current_paused;
                let _ = self
                    .service
                    .handle_lifecycle_event(LifecycleEvent::DoorPaused(next));
                self.refresh_all_stores(cx);
                self.refresh_host_readonly_store(cx);
                self.clamp_overlays_for_posture(cx);
                self.record_shell_hud_notice(
                    "cloak.door.pause_toggled",
                    "apps",
                    if next { "Apps paused" } else { "Apps resumed" },
                    if next {
                        "Connected apps paused."
                    } else {
                        "Connected apps resumed."
                    },
                    cx,
                );
            }
            TrayMenuAction::LockNow => {
                let _ = self
                    .service
                    .handle_lifecycle_event(LifecycleEvent::SessionLock);
                self.close_shell_overlays_for_lock(window, cx);
                self.close_review(window, cx);
                self.on_settings_hard_lock(cx);
                self.refresh_all_stores(cx);
                self.refresh_host_readonly_store(cx);
            }
            TrayMenuAction::CheckUpdates => {
                let upd = self.service.readonly_host_snapshot().update_channel;
                let note = build_redacted_notification(
                    "cloak.updates.check",
                    "updates",
                    if upd.check_allowed {
                        "Signed update check ready"
                    } else {
                        "Update check blocked by privacy profile"
                    },
                    &upd.status_summary,
                    false,
                );
                self.host_readonly.update(cx, |h, cx| {
                    h.last_notification = Some(note);
                    cx.notify();
                });
                let _ = self.navigate_destination(
                    CloakDestination::Settings {
                        sub: SettingsSubRoute::General,
                    },
                    window,
                    cx,
                );
            }
            TrayMenuAction::Quit => {
                let _ = self
                    .service
                    .handle_lifecycle_event(LifecycleEvent::WindowClosed);
                self.close_shell_overlays_for_lock(window, cx);
                self.close_review(window, cx);
                self.on_settings_hard_lock(cx);
                self.refresh_all_stores(cx);
                self.refresh_host_readonly_store(cx);
            }
            _ => {}
        }
        cx.notify();
    }

    /// Global Cloak shortcuts (Command Wheel / Quick Bar / sphere `⌘⌥1`..`⌘⌥7` / `⌘,`).
    pub(crate) fn try_handle_sphere_shortcut(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.handle_shell_shortcut(&ev.keystroke, window, cx) {
            return true;
        }
        let mods = ev.keystroke.modifiers;
        let primary = mods.platform || mods.control;
        if primary && mods.alt && !mods.shift {
            let target = match ev.keystroke.key.as_str() {
                "1" => Some(CloakSphere::Chat),
                "2" => Some(CloakSphere::Local),
                "3" => Some(CloakSphere::Cloud),
                "4" => Some(CloakSphere::Apps),
                "5" => Some(CloakSphere::PrivateFunds),
                "6" => Some(CloakSphere::Work),
                "7" => Some(CloakSphere::Regents),
                _ => None,
            };
            if let Some(sphere) = target {
                self.select_sphere(sphere, window, cx);
                return true;
            }
        }
        if primary && !mods.alt && !mods.shift && ev.keystroke.key == "," {
            self.select_sphere(CloakSphere::Settings, window, cx);
            return true;
        }
        false
    }
}

fn extract_safe_query_item_id(raw_url: &str) -> Option<String> {
    let before_frag = raw_url.split('#').next().unwrap_or(raw_url);
    let (_, query) = before_frag.split_once('?')?;
    for pair in query.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        if matches!(k.trim().to_ascii_lowercase().as_str(), "task" | "item") {
            let clean: String = v
                .trim()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                .take(64)
                .collect();
            if !clean.is_empty() {
                return Some(clean);
            }
        }
    }
    None
}

fn tray_nav_destination(action: TrayMenuAction) -> Option<CloakDestination> {
    match action {
        TrayMenuAction::ShowChat => Some(CloakDestination::Chat { item_id: None }),
        TrayMenuAction::ShowLocal => Some(CloakDestination::Local {
            sub: LocalSubRoute::Models,
        }),
        TrayMenuAction::ShowCloud => Some(CloakDestination::Cloud {
            sub: CloudSubRoute::Overview,
        }),
        TrayMenuAction::ShowApps => Some(CloakDestination::Apps {
            sub: AppsSubRoute::AppsAndRules,
        }),
        TrayMenuAction::ShowPrivateFunds => Some(CloakDestination::PrivateFunds {
            sub: PrivateFundsSubRoute::Overview,
        }),
        TrayMenuAction::ShowWork => Some(CloakDestination::work(WorkSubRoute::Overview)),
        TrayMenuAction::ShowRegents => Some(CloakDestination::regents(RegentsSubRoute::Gallery)),
        TrayMenuAction::ShowSettings => Some(CloakDestination::Settings {
            sub: SettingsSubRoute::General,
        }),
        _ => None,
    }
}
