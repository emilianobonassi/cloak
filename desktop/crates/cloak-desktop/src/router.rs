//! Sphere navigation router, keyboard shortcut dispatch, deep links, tray actions,
//! and single-instance activation signal handling.

use crate::state::{CloakSphere, HostReadOnlyStore, LocalSubTab};
use crate::workspace::WorkspaceWindow;
use cloak_desktop_service::{
    DeepLinkAction, LifecycleEvent, TrayMenuAction, build_redacted_notification,
};
use gpui_kit::*;

impl WorkspaceWindow {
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
        self.active_sphere = target;
        self.help_open = false;
        if target == CloakSphere::Local {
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

    /// Dispatches a `cloak://` or `cloak-dev://` deep link without echoing secrets or writing host files.
    pub fn apply_deep_link(
        &mut self,
        raw_url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.service.handle_deep_link(raw_url) {
            Ok(DeepLinkAction::OpenSphere { sphere, sub_route }) => {
                let target = match sphere.as_str() {
                    "chat" => CloakSphere::Chat,
                    "local" => CloakSphere::Local,
                    "cloud" => CloakSphere::Cloud,
                    "apps" => CloakSphere::Apps,
                    "privateFunds" => CloakSphere::PrivateFunds,
                    "work" => CloakSphere::Work,
                    "regents" => CloakSphere::Regents,
                    "settings" => CloakSphere::Settings,
                    _ => CloakSphere::Chat,
                };
                if target == CloakSphere::Local {
                    let sub = match sub_route.as_deref() {
                        Some("local-models" | "offline" | "models") => LocalSubTab::ModelsAndPacks,
                        Some("projects" | "memory" | "memory-projects") => {
                            LocalSubTab::MemoryAndProjects
                        }
                        _ => LocalSubTab::AiProfile,
                    };
                    self.host_readonly.update(cx, |h, cx| {
                        h.local_sub_tab = sub;
                        cx.notify();
                    });
                }
                let summary = format!(
                    "Deep link routed to {} ({})",
                    target.full_title(),
                    sub_route.as_deref().unwrap_or("default")
                );
                self.host_readonly.update(cx, |h, cx| {
                    h.last_deep_link = Some(summary);
                    cx.notify();
                });
                self.select_sphere(target, window, cx);
                true
            }
            Ok(DeepLinkAction::OAuthCallbackRedacted { provider }) => {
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
                self.select_sphere(CloakSphere::Settings, window, cx);
                true
            }
            Err(err) => {
                self.host_readonly.update(cx, |h, cx| {
                    h.last_deep_link = Some(format!("Rejected deep link: {err}"));
                    cx.notify();
                });
                cx.notify();
                false
            }
        }
    }

    /// Executes a platform-agnostic Tray / Menu action model command.
    pub fn execute_tray_action(
        &mut self,
        action: TrayMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            TrayMenuAction::ShowChat => self.select_sphere(CloakSphere::Chat, window, cx),
            TrayMenuAction::ShowLocal => self.select_sphere(CloakSphere::Local, window, cx),
            TrayMenuAction::ShowCloud => self.select_sphere(CloakSphere::Cloud, window, cx),
            TrayMenuAction::ShowApps => self.select_sphere(CloakSphere::Apps, window, cx),
            TrayMenuAction::ShowPrivateFunds => {
                self.select_sphere(CloakSphere::PrivateFunds, window, cx)
            }
            TrayMenuAction::ShowWork => self.select_sphere(CloakSphere::Work, window, cx),
            TrayMenuAction::ShowRegents => self.select_sphere(CloakSphere::Regents, window, cx),
            TrayMenuAction::ShowSettings => self.select_sphere(CloakSphere::Settings, window, cx),
            TrayMenuAction::TogglePause => {
                let next = !self.session.read(cx).apps_paused;
                let _ = self
                    .service
                    .handle_lifecycle_event(LifecycleEvent::DoorPaused(next));
                self.refresh_all_stores(cx);
                self.refresh_host_readonly_store(cx);
            }
            TrayMenuAction::LockNow => {
                let _ = self
                    .service
                    .handle_lifecycle_event(LifecycleEvent::SessionLock);
                self.close_review(window, cx);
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
                self.select_sphere(CloakSphere::Settings, window, cx);
            }
            TrayMenuAction::Quit => {
                let _ = self
                    .service
                    .handle_lifecycle_event(LifecycleEvent::WindowClosed);
                self.close_review(window, cx);
                self.refresh_all_stores(cx);
                self.refresh_host_readonly_store(cx);
            }
        }
        cx.notify();
    }

    /// Global Cloak sphere shortcuts (`⌘⌥1`..`⌘⌥7` / `Ctrl+Alt+1`..`7`, `⌘,` / `Ctrl+,`).
    pub(crate) fn try_handle_sphere_shortcut(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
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
