//! Change D GPUI Kit 1.0 surfaces: read-only Local Models & Offline Packs inventory,
//! bundled provider catalog summary, Regents read-only status, Settings OS/tray/deep-link/update
//! host controls, and global keyboard shortcut routing.

use crate::state::{CloakSphere, LocalSubTab};
use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::{
    DeepLinkAction, LifecycleEvent, TrayMenuAction, build_redacted_notification,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl WorkspaceWindow {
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

    pub fn host_readonly_state(&self, cx: &App) -> crate::state::HostReadOnlyStore {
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
                    "Redacted OAuth callback for {provider} received (read-only mode; no production write)."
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

    /// Local sphere shell with sub-tabs: `AI Profile` (default) and `Models & Packs` (read-only).
    pub(crate) fn render_local_sphere_with_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sub_tab = self.host_readonly.read(cx).local_sub_tab;
        v_flex()
            .id("local-sphere-root")
            .size_full()
            .child(
                h_flex()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child({
                        let mut btn = Button::new("local-tab-ai-profile")
                            .xsmall()
                            .label("AI Profile")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.host_readonly.update(cx, |h, cx| {
                                    h.local_sub_tab = LocalSubTab::AiProfile;
                                    cx.notify();
                                });
                                cx.notify();
                            }));
                        btn = if sub_tab == LocalSubTab::AiProfile {
                            btn.primary()
                        } else {
                            btn.ghost()
                        };
                        btn
                    })
                    .child({
                        let mut btn = Button::new("local-tab-models-packs")
                            .xsmall()
                            .label("Models & Offline Packs")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_host_readonly_store(cx);
                                this.host_readonly.update(cx, |h, cx| {
                                    h.local_sub_tab = LocalSubTab::ModelsAndPacks;
                                    cx.notify();
                                });
                                cx.notify();
                            }));
                        btn = if sub_tab == LocalSubTab::ModelsAndPacks {
                            btn.primary()
                        } else {
                            btn.ghost()
                        };
                        btn
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .map(|el| match sub_tab {
                        LocalSubTab::AiProfile => el.child(self.render_local_ai_profile_sphere(cx)),
                        LocalSubTab::ModelsAndPacks => {
                            el.child(self.render_local_models_and_packs(cx))
                        }
                    }),
            )
    }

    fn render_local_models_and_packs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let host = self.host_readonly.read(cx).host.clone();
        h_flex()
            .id("local-models-packs-surface")
            .size_full()
            .p_3()
            .gap_3()
            .child(
                v_flex()
                    .id("local-models-catalog-col")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_2()
                    .overflow_y_scroll()
                    .child(div().text_sm().font_semibold().child(format!(
                        "Local Models Catalog ({} curated · read-only scan)",
                        host.local_models.len()
                    )))
                    .children(host.local_models.into_iter().map(|m| {
                        let status = if m.installed {
                            "Installed"
                        } else if m.has_partials {
                            "Partial download"
                        } else {
                            "Available"
                        };
                        v_flex()
                            .p_2()
                            .gap_0p5()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(div().text_xs().font_semibold().child(m.display_name))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{} · {} · {}.{} GiB RAM · {}",
                                        m.role_title,
                                        m.engine,
                                        m.memory_gib_tenths / 10,
                                        m.memory_gib_tenths % 10,
                                        status
                                    )),
                            )
                    })),
            )
            .child(
                v_flex()
                    .id("local-offline-packs-col")
                    .w(px(320.))
                    .h_full()
                    .gap_2()
                    .overflow_y_scroll()
                    .child(div().text_sm().font_semibold().child(format!(
                        "Offline Packs ({} bundles)",
                        host.offline_packs.len()
                    )))
                    .children(host.offline_packs.into_iter().map(|pack| {
                        v_flex()
                            .p_2()
                            .gap_0p5()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(div().text_xs().font_semibold().child(pack.name))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{}/{} files installed · Level {} · {}",
                                        pack.installed_files,
                                        pack.total_files,
                                        pack.active_level,
                                        if pack.searchable {
                                            "Searchable in Local"
                                        } else {
                                            "Reference bundle"
                                        }
                                    )),
                            )
                    })),
            )
    }

    pub(crate) fn render_cloud_catalog_summary(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let host = self.host_readonly.read(cx).host.clone();
        v_flex()
            .id("cloud-catalog-summary")
            .p_3()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .child(div().text_xs().font_semibold().child(format!(
                "Bundled Signed Provider Catalog (rev {} · {} providers · {} models)",
                host.catalog_revision, host.provider_count, host.catalog_model_count
            )))
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .children(host.providers.into_iter().take(12).map(|p| {
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .text_xs()
                            .text_color(if p.allowed_in_active_profile {
                                cx.theme().foreground
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(format!(
                                "{} ({}){}",
                                p.display_name,
                                p.model_count,
                                if p.allowed_in_active_profile {
                                    ""
                                } else {
                                    " · blocked"
                                }
                            ))
                    })),
            )
    }

    pub(crate) fn render_regents_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let host = self.host_readonly.read(cx).host.clone();
        let allowed = !sess.offline_session_enforced
            && sess.security_profile == SecurityProfile::PrivateCloud;
        v_flex()
            .id("regents-sphere-surface")
            .size_full()
            .p_4()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Regents Account & Workspace (Read-Only Projection)"),
            )
            .child(
                v_flex()
                    .p_3()
                    .gap_1()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(div().text_xs().font_semibold().child(if allowed {
                        "Cloud profile active — ready for authenticated workspace sync"
                    } else {
                        "Offline / Local boundary active — Regents cloud sync paused"
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "Door port: 127.0.0.1:{} · Apps paused: {} · Read-only enforced: {}",
                                host.door_port, sess.apps_paused, host.read_only_enforced
                            )),
                    ),
            )
    }

    pub(crate) fn render_settings_host_and_os_section(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let store = self.host_readonly.read(cx).clone();
        v_flex()
            .id("settings-host-os-section")
            .gap_3()
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child("Offline Session, Updates & Tray Actions (Change D)"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "Update policy: {} (allowed={}, tor_required={})",
                                store.host.update_channel.status_summary,
                                store.host.update_channel.check_allowed,
                                store.host.update_channel.requires_tor
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("settings-toggle-offline")
                                    .xsmall()
                                    .label(if sess.offline_session_enforced {
                                        "Disable Offline Session"
                                    } else {
                                        "Enforce Offline Session"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let next = !this.session.read(cx).offline_session_enforced;
                                        let _ = this.service.handle_lifecycle_event(
                                            LifecycleEvent::OfflineEnforced(next),
                                        );
                                        this.refresh_all_stores(cx);
                                        this.refresh_host_readonly_store(cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("tray-action-toggle-pause")
                                    .xsmall()
                                    .ghost()
                                    .label("Tray: Toggle Pause")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.execute_tray_action(
                                            TrayMenuAction::TogglePause,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("tray-action-check-updates")
                                    .xsmall()
                                    .ghost()
                                    .label("Tray: Check Updates")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.execute_tray_action(
                                            TrayMenuAction::CheckUpdates,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("deeplink-open-models")
                                    .xsmall()
                                    .ghost()
                                    .label("Deep link: cloak://local-models")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.apply_deep_link("cloak://local-models", window, cx);
                                    })),
                            ),
                    )
                    .when_some(store.last_deep_link.clone(), |el, dl| {
                        el.child(div().id("settings-last-deeplink").text_xs().child(dl))
                    })
                    .when_some(store.last_notification.clone(), |el, note| {
                        el.child(
                            div()
                                .id("settings-last-notification")
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("Notification [{}]: {} — {}", note.category, note.title, note.body)),
                        )
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "Tray status: {} · Pending inbox: {} · Models installed: {} · Packs: {}",
                                store.tray.profile_label,
                                store.tray.pending_inbox_count,
                                store.tray.installed_model_count,
                                store.tray.installed_pack_count
                            )),
                    ),
            )
    }
}
