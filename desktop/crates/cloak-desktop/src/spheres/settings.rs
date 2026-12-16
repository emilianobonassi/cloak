//! Settings sphere renderer (`WP-1D` ownership seam).

use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::{LifecycleEvent, TrayMenuAction};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wallet_clear_sign_core::DisplayLocale;

impl WorkspaceWindow {
    pub(crate) fn render_settings_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        v_flex()
            .id("settings-sphere-surface")
            .size_full()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Global Security Profile"),
            )
            .child(
                h_flex().gap_2().children(
                    [
                        (
                            SecurityProfile::LocalOnly,
                            "settings-prof-local",
                            "Local only",
                        ),
                        (
                            SecurityProfile::AnonCloud,
                            "settings-prof-anon",
                            "Anonymous cloud",
                        ),
                        (
                            SecurityProfile::PrivateCloud,
                            "settings-prof-private",
                            "Private cloud",
                        ),
                    ]
                    .into_iter()
                    .map(|(prof, id, label)| {
                        let mut b = Button::new(id).small().label(label).on_click(cx.listener(
                            move |this, _, _, cx| {
                                let _ = this.service.handle_lifecycle_event(
                                    LifecycleEvent::SecurityProfileChanged(prof),
                                );
                                this.refresh_all_stores(cx);
                                cx.notify();
                            },
                        ));
                        b = if sess.security_profile == prof {
                            b.primary()
                        } else {
                            b.ghost()
                        };
                        b
                    }),
                ),
            )
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Display Locale (Presentation Only)"),
            )
            .child(
                h_flex().gap_2().children(
                    [
                        (DisplayLocale::EnUs, "settings-loc-en", "en-US (25.000001)"),
                        (DisplayLocale::DeDe, "settings-loc-de", "de-DE (25,000001)"),
                        (DisplayLocale::FrFr, "settings-loc-fr", "fr-FR (25,000001)"),
                    ]
                    .into_iter()
                    .map(|(loc, id, label)| {
                        let mut b = Button::new(id).small().label(label).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.session.update(cx, |s, cx| {
                                    s.display_locale = loc;
                                    cx.notify();
                                });
                                cx.notify();
                            },
                        ));
                        b = if sess.display_locale == loc {
                            b.primary()
                        } else {
                            b.ghost()
                        };
                        b
                    }),
                ),
            )
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Lifecycle & Pause Controls"),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("settings-toggle-pause")
                            .small()
                            .label(if sess.apps_paused {
                                "Resume Connected Apps"
                            } else {
                                "Pause Connected Apps"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !this.session.read(cx).apps_paused;
                                let _ = this
                                    .service
                                    .handle_lifecycle_event(LifecycleEvent::DoorPaused(next));
                                this.refresh_all_stores(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("settings-sim-sleep")
                            .small()
                            .danger()
                            .label("Simulate Sleep / Hard Lock")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this
                                    .service
                                    .handle_lifecycle_event(LifecycleEvent::SystemSleep);
                                this.active_review = None;
                                this.refresh_all_stores(cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(self.render_settings_host_and_os_section(cx))
    }

    fn render_settings_host_and_os_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
                            .child("Offline Session, Updates & Tray Actions"),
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
                                .child(format!(
                                    "Notification [{}]: {} — {}",
                                    note.category, note.title, note.body
                                )),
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
