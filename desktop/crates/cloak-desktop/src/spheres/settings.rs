//! Searchable 10-Tab Apple System Settings shell (`WP-1D` / Wave 2B).

mod schema;
mod tabs_primary;
mod tabs_system;

pub(crate) use self::schema::{ExternalConfirmOrigin, SettingsGlobal, mirror_matches_any_shortcut};
use self::schema::{
    PersistedSettings, SettingsInputField, SettingsTab, SettingsUiState, search_settings,
};
use self::tabs_primary::CROSS_SPHERE_SEARCH_TARGETS;
use crate::state::AppSession;
use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_platform::chrome::{CloakDestination, ExternalBrowserConfirmState, SettingsSubRoute};
use cloak_platform::{GlobalHotkeyEvent, GlobalHotkeyScope};
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, agent_details_strip, human_plural, notice_banner, page_header,
    quiet_value, row_divider, settings_group, settings_row, settings_squircle_spec, squircle_icon,
};
use std::path::Path;

pub(crate) fn is_recording_shortcut(window_id: &str, cx: &App) -> bool {
    SettingsGlobal::is_recording_shortcut(window_id, cx)
}

pub(crate) fn reload_persisted_settings_if_healthy(db_path: &Path, cx: &mut App) {
    SettingsGlobal::reload_if_healthy(db_path, cx);
}

pub(crate) fn shortcut_display_for(
    window_id: &str,
    db_path: &Path,
    action_id: &str,
    cx: &mut App,
) -> String {
    SettingsGlobal::shortcut_display_for(window_id, db_path, action_id, cx)
}

pub(crate) fn match_shortcut_action(
    window_id: &str,
    db_path: &Path,
    keystroke: &Keystroke,
    cx: &mut App,
) -> Option<String> {
    SettingsGlobal::match_shortcut_action(window_id, db_path, keystroke, cx)
}

pub(crate) fn init_native_hotkeys(
    window_id: &str,
    db_path: &Path,
    cx: &mut App,
) -> Option<smol::channel::Receiver<GlobalHotkeyEvent>> {
    SettingsGlobal::init_native_hotkeys(window_id, db_path, cx)
}

pub(crate) fn handle_native_hotkey_while_recording(action_id: &str, cx: &mut App) -> bool {
    SettingsGlobal::handle_native_hotkey_while_recording(action_id, cx)
}

pub(crate) fn evict_kv_toggle_state(window_id: &str, cx: &mut App) {
    self::tabs_system::evict_kv_toggle_state(window_id, cx);
}
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    switch::Switch,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

#[derive(Clone, Copy)]
pub(super) enum BtnStyle {
    Default,
    Primary,
    Ghost,
    Danger,
}

pub(super) struct InputSubmitSpec {
    pub narrow: bool,
    pub stack_wide: bool,
    pub title: &'static str,
    pub subtitle: Option<SharedString>,
    pub field: SettingsInputField,
    pub btn_id: &'static str,
    pub btn_label: &'static str,
    pub style: BtnStyle,
}
pub(super) struct BoolPrefRow {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub a11y: &'static str,
    pub get: fn(&PersistedSettings) -> bool,
    pub set: fn(&mut PersistedSettings, bool),
}

#[derive(IntoElement)]
struct SettingsSphereSurface {
    parent: Entity<WorkspaceWindow>,
}

impl RenderOnce for SettingsSphereSurface {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (win_id, db_path) = {
            let ws = self.parent.read(cx);
            (ws.window_id.clone(), ws.service.db_path())
        };
        SettingsGlobal::consume_latest_destination(&win_id, &db_path, cx);
        SettingsGlobal::ensure_mounted(&win_id, &db_path, self.parent.downgrade(), window, cx);
        self.parent
            .update(cx, |this, cx| this.render_settings_body(window, cx))
    }
}

impl WorkspaceWindow {
    pub(crate) fn sync_settings_from_router(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let db = self.service.db_path();
        SettingsGlobal::bind_window_close_eviction(&self.window_id, &db, window, cx);
        if SettingsGlobal::consume_latest_destination(&self.window_id, &db, cx) {
            cx.notify();
        }
    }

    pub(crate) fn on_settings_hard_lock(&self, cx: &mut Context<Self>) {
        SettingsGlobal::on_hard_lock(cx);
        crate::spheres::chat::popout::close_all_popouts_for_lock(cx);
    }

    pub(crate) fn open_shared_external_browser_confirm(
        &mut self,
        origin: ExternalConfirmOrigin,
        url: &str,
        offline: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<ExternalBrowserConfirmState, String> {
        let db = self.service.db_path();
        SettingsGlobal::bind_window_close_eviction(&self.window_id, &db, window, cx);
        let res = SettingsGlobal::mutate_ui(&self.window_id, &db, cx, |s| {
            s.open_external_link(origin, url, offline)
        });
        cx.notify();
        res
    }

    pub(crate) fn clear_shared_external_browser_confirm(
        &mut self,
        origin: ExternalConfirmOrigin,
        cx: &mut Context<Self>,
    ) {
        let db = self.service.db_path();
        if SettingsGlobal::clear_external_for(&self.window_id, &db, origin, cx) {
            cx.notify();
        }
    }

    pub(crate) fn pending_shared_external_browser(
        &self,
        origin: ExternalConfirmOrigin,
        cx: &App,
    ) -> Option<ExternalBrowserConfirmState> {
        SettingsGlobal::pending_external_for(&self.window_id, origin, cx)
    }

    /// Shared `ExternalBrowserConfirmState` dialog rendered identically across Settings and Help.
    pub(crate) fn render_external_browser_confirm_card(
        &self,
        origin: ExternalConfirmOrigin,
        narrow: bool,
        sess: &AppSession,
        ext: &ExternalBrowserConfirmState,
        on_feedback: impl Fn(&mut Self, Option<String>, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let prefix = origin.prefix();
        // Re-evaluate live Offline Session posture so a stale prompt never opens a browser offline.
        let open_allowed = ext.open_allowed && !sess.offline_session_enforced;
        let detail = if !open_allowed {
            ext.copy_only_reason
                .clone()
                .unwrap_or_else(|| "Offline Session active — copy link only.".into())
        } else {
            ext.url.clone()
        };
        let url_copy = ext.url.clone();
        let url_open = ext.url.clone();
        let fb_copy = on_feedback.clone();
        let fb_open = on_feedback.clone();
        let fb_cancel = on_feedback;

        settings_group(format!("{prefix}-external-browser-confirm"), cx)
            .flex_shrink_0()
            .child(responsive_row(
                narrow,
                true,
                format!("External Link: {}", ext.host),
                Some(detail.into()),
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(self.action_btn(
                        format!("{prefix}-ext-copy"),
                        "Copy Link",
                        BtnStyle::Default,
                        self.session.read(cx).locked || self.is_any_break_ui_active(cx),
                        move |this, _, cx| {
                            if this.is_any_break_ui_active(cx)
                                || !this.service.snapshot().is_ok_and(|s| !s.locked)
                            {
                                return;
                            }
                            cx.write_to_clipboard(ClipboardItem::new_string(url_copy.clone()));
                            this.clear_shared_external_browser_confirm(origin, cx);
                            fb_copy(
                                this,
                                Some(format!("Copied link to clipboard: {url_copy}")),
                                cx,
                            );
                        },
                        cx,
                    ))
                    .when(open_allowed, |row| {
                        row.child(self.action_btn(
                            format!("{prefix}-ext-open"),
                            "Confirm Open",
                            BtnStyle::Primary,
                            self.session.read(cx).locked || self.is_any_break_ui_active(cx),
                            move |this, _, cx| {
                                let live_ok = !this.is_any_break_ui_active(cx)
                                    && this
                                        .service
                                        .snapshot()
                                        .is_ok_and(|s| !s.locked && !s.offline_session_enforced);
                                this.clear_shared_external_browser_confirm(origin, cx);
                                if !live_ok {
                                    fb_open(
                                        this,
                                        Some(
                                            "Blocked: Offline Session activated before opening."
                                                .into(),
                                        ),
                                        cx,
                                    );
                                    return;
                                }
                                if !cfg!(test) && !this.service.is_fixture_mode() {
                                    cx.open_url(&url_open);
                                }
                                fb_open(
                                    this,
                                    Some(format!(
                                        "External browser open confirmed by user: {url_open}"
                                    )),
                                    cx,
                                );
                            },
                            cx,
                        ))
                    })
                    .child(self.action_btn(
                        format!("{prefix}-ext-dismiss"),
                        "Cancel",
                        BtnStyle::Ghost,
                        false,
                        move |this, _, cx| {
                            this.clear_shared_external_browser_confirm(origin, cx);
                            fb_cancel(this, None, cx);
                        },
                        cx,
                    )),
                cx,
            ))
            .into_any_element()
    }

    pub(crate) fn render_settings_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        SettingsSphereSurface {
            parent: cx.entity(),
        }
    }

    fn render_settings_body(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let db_path = self.service.db_path();
        let break_mode = self.break_ui_mode(cx);
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let active_tab = st.active_tab;
        let can_back = !st.d.back_stack.is_empty();
        let can_forward = !st.d.forward_stack.is_empty();
        let search_query = st.draft(SettingsInputField::Search).to_owned();
        let focus_handle = st.focus_handle.clone();
        let narrow_preview = st.d.narrow_preview_320;
        let narrow = narrow_preview || window.viewport_size().width < px(640.);
        let pending_ext =
            st.d.pending_external_browser
                .as_ref()
                .filter(|(orig, _)| *orig == ExternalConfirmOrigin::Settings)
                .map(|(_, ext)| ext.clone());
        let status_banner = st.d.status_banner.clone();
        let save_error = st.d.save_error.clone();
        let inputs = st.inputs.clone();
        let show_tooltips = !sess.locked && prefs.show_agent_tooltips;
        let door = self.service.door_gateway_snapshot();
        let active_port = door.bound_port.unwrap_or(door.configured_port);

        let engine_subtitle = if sess.offline_session_enforced || door.offline_session_enforced {
            "Offline Session".to_owned()
        } else if door.suspended {
            "Suspended · Locked".to_owned()
        } else if door.paused || sess.apps_paused {
            "Apps paused".to_owned()
        } else if door.last_error.is_some() && !door.running {
            "Error · Stopped".to_owned()
        } else if door.running {
            match sess.security_profile {
                SecurityProfile::LocalOnly => format!("Local only · localhost:{active_port}"),
                SecurityProfile::AnonCloud => format!("Tor · localhost:{active_port}"),
                SecurityProfile::PrivateCloud => format!("Running · localhost:{active_port}"),
            }
        } else {
            format!("Stopped · localhost:{active_port}")
        };

        let search_box = self.render_search_box(&search_query, inputs.as_ref(), cx);
        let detail_body = if !search_query.trim().is_empty() {
            self.render_settings_search_results(&search_query, narrow, cx)
        } else {
            match active_tab {
                SettingsTab::General => self.render_tab_general(narrow, cx),
                SettingsTab::RemoteHosts => self.render_tab_remote_hosts(narrow, cx),
                SettingsTab::Interface => self.render_tab_interface(narrow, cx),
                SettingsTab::Themes => self.render_tab_themes(narrow, cx),
                SettingsTab::Shortcuts => {
                    let base = self.render_tab_shortcuts(narrow, cx);
                    self.augment_shortcuts_pane(base, narrow, cx)
                }
                SettingsTab::Notifications => self.render_tab_notifications(narrow, cx),
                SettingsTab::StatusAndProofs => self.render_tab_status_proofs(narrow, cx),
                SettingsTab::Advanced => self.render_tab_advanced(narrow, cx),
                SettingsTab::Developer => self.render_tab_developer(narrow, cx),
                SettingsTab::Feedback => self.render_tab_feedback(narrow, cx),
            }
        };

        let tab_meta = active_tab.meta();
        let detail_inner = v_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap_3()
            .when(break_mode != BreakUiMode::Normal, |el| {
                el.child(
                    h_flex()
                        .w_full()
                        .flex_shrink_0()
                        .px_2p5()
                        .py_1p5()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .rounded(px(8.))
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(cx.theme().primary)
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .child(format!("BreakUI Active: {}", break_mode.label())),
                        )
                        .child(self.action_btn(
                            "break-ui-reset-live",
                            "Return to Live",
                            BtnStyle::Ghost,
                            false,
                            |this, _, cx| {
                                this.set_break_ui_mode(BreakUiMode::Normal, cx);
                            },
                            cx,
                        )),
                )
            })
            .child(page_header(
                if search_query.trim().is_empty() {
                    tab_meta.title
                } else {
                    "Search Settings"
                },
                Some(if search_query.trim().is_empty() {
                    tab_meta.subtitle.into()
                } else {
                    format!("Showing settings matching \"{}\"", search_query.trim()).into()
                }),
                Some(
                    h_flex()
                        .gap_1()
                        .child(self.action_btn(
                            "settings-nav-back",
                            "‹",
                            BtnStyle::Ghost,
                            !can_back,
                            |this, _, cx| this.update_settings_ui(cx, |s| s.step_history(false)),
                            cx,
                        ))
                        .child(self.action_btn(
                            "settings-nav-forward",
                            "›",
                            BtnStyle::Ghost,
                            !can_forward,
                            |this, _, cx| this.update_settings_ui(cx, |s| s.step_history(true)),
                            cx,
                        ))
                        .into_any_element(),
                ),
                cx,
            ))
            .when(show_tooltips, |el| {
                let spec = &tab_meta.agent;
                let summary = spec.markdown_summary();
                el.child(agent_details_strip(
                    spec,
                    cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(summary.clone()));
                        let copied = summary.clone();
                        this.update_settings_ui(cx, |s| {
                            s.d.status_banner = Some(format!("Copied Agent Details:\n{copied}"));
                        });
                    }),
                    cx,
                ))
            })
            .when_some(save_error, |el, err| {
                el.child(self.dismissible_banner(
                    ("settings-save-error", "settings-save-error-dismiss"),
                    (NoticeTone::ErrorRed, "Settings Not Saved", err),
                    |this, cx| this.update_settings_ui(cx, |s| s.d.save_error = None),
                    cx,
                ))
            })
            .when_some(status_banner, |el, msg| {
                el.child(self.dismissible_banner(
                    ("settings-status-banner", "settings-status-dismiss"),
                    (NoticeTone::InfoBlue, "Settings Notice", msg),
                    |this, cx| this.update_settings_ui(cx, |s| s.d.status_banner = None),
                    cx,
                ))
            })
            .when_some(pending_ext, |el, ext| {
                el.child(self.render_external_browser_confirm_card(
                    ExternalConfirmOrigin::Settings,
                    narrow,
                    &sess,
                    &ext,
                    |this, msg, cx| {
                        this.update_settings_ui(cx, |s| s.d.status_banner = msg);
                    },
                    cx,
                ))
            })
            .child(detail_body);

        let detail_pane = v_flex()
            .id("settings-detail-scroll")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when(!narrow, |el| el.h_full())
            .p_4()
            .overflow_y_scroll()
            .child(detail_inner);

        let nav_items = self.render_tab_nav(active_tab, &search_query, narrow, cx);
        let root = div()
            .id("settings-sphere-surface")
            .track_focus(&focus_handle)
            .size_full()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.update_settings_both(cx, |ui, prefs| ui.handle_key_down(ev, prefs)) {
                    cx.stop_propagation();
                }
            }));

        if narrow {
            let mut col = v_flex().h_full().min_w_0();
            col = if narrow_preview {
                col.w(px(320.)).border_r_1().border_color(cx.theme().border)
            } else {
                col.w_full()
            };
            root.child(
                col.child(
                    v_flex()
                        .flex_shrink_0()
                        .p_2()
                        .gap_2()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(search_box)
                        .child(h_flex().gap_1().flex_wrap().children(nav_items)),
                )
                .child(detail_pane),
            )
        } else {
            root.child(
                h_flex()
                    .size_full()
                    .child(
                        v_flex()
                            .id("settings-left-sidebar")
                            .w(px(210.))
                            .h_full()
                            .p_3()
                            .gap_1p5()
                            .overflow_y_scroll()
                            .border_r_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().secondary)
                            .child(search_box)
                            .child(
                                v_flex()
                                    .p_2()
                                    .my_1()
                                    .rounded(px(8.))
                                    .bg(cx.theme().background)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .child(div().text_xs().font_semibold().child("Cloak Engine"))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(engine_subtitle),
                                    ),
                            )
                            .children(nav_items),
                    )
                    .child(detail_pane),
            )
        }
    }

    fn render_search_box(
        &self,
        query: &str,
        inputs: Option<&[Entity<InputState>; 7]>,
        cx: &mut Context<Self>,
    ) -> Div {
        h_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .items_center()
            .child(self.native_input(SettingsInputField::Search, inputs, true, cx))
            .when(!query.is_empty(), |el| {
                el.child(self.action_btn(
                    "settings-search-clear",
                    "×",
                    BtnStyle::Ghost,
                    false,
                    |this, _, cx| {
                        this.update_settings_ui(cx, |s| s.clear_draft(SettingsInputField::Search));
                    },
                    cx,
                ))
            })
    }

    fn render_tab_nav(
        &self,
        active_tab: SettingsTab,
        search_query: &str,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut items = Vec::new();
        for (g_idx, group) in SettingsTab::SIDEBAR_GROUPS.iter().enumerate() {
            if !compact && g_idx > 0 {
                items.push(
                    div()
                        .h(px(1.))
                        .w_full()
                        .my_1()
                        .bg(cx.theme().border)
                        .into_any_element(),
                );
            }
            for &tab in *group {
                let meta = tab.meta();
                let selected = search_query.trim().is_empty() && active_tab == tab;
                let (sq_icon, top_rgb, bottom_rgb) = settings_squircle_spec(meta.id);
                let sq_size = if compact { 16.0 } else { 18.0 };
                let mut btn = Button::new(meta.id)
                    .xsmall()
                    .accessibility_label(meta.title)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update_settings_ui(cx, |s| s.select_tab(tab));
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_start()
                            .gap_2()
                            .child(squircle_icon(sq_icon, top_rgb, bottom_rgb, sq_size))
                            .child(div().min_w_0().truncate().text_xs().child(meta.title)),
                    );
                btn = if selected { btn.primary() } else { btn.ghost() };
                if !compact {
                    btn = btn.w_full();
                }
                items.push(btn.into_any_element());
            }
        }
        items
    }

    fn render_settings_search_results(
        &self,
        query: &str,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let q = query.trim().to_ascii_lowercase();
        let hits = search_settings(query);
        let cross_hits: Vec<_> = if q.is_empty() {
            Vec::new()
        } else {
            CROSS_SPHERE_SEARCH_TARGETS
                .iter()
                .filter(|entry| {
                    entry.title.to_ascii_lowercase().contains(&q)
                        || entry.subtitle.to_ascii_lowercase().contains(&q)
                        || entry.sphere_label.to_ascii_lowercase().contains(&q)
                })
                .collect()
        };
        let total = hits.len() + cross_hits.len();
        if total == 0 {
            return v_flex().id("settings-search-results-empty").w_full().child(
                notice_banner(
                    NoticeTone::Neutral,
                    "No Matching Settings",
                    Some(
                        format!(
                            "No settings matched \"{}\". Try Tor, updates, spend, shortcuts, Swarm, zkAPI, Privacy Pools, or proofs.",
                            query.trim()
                        )
                        .into(),
                    ),
                    cx,
                ),
            );
        }
        let mut rows: Vec<AnyElement> = hits
            .iter()
            .map(|&&(id, title, sub, target, _)| {
                let (sq_icon, top_rgb, bottom_rgb) = settings_squircle_spec(target.meta().id);
                responsive_row(
                    narrow,
                    false,
                    title,
                    Some(sub.into()),
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(squircle_icon(sq_icon, top_rgb, bottom_rgb, 18.0))
                        .child(quiet_value(target.meta().title, cx))
                        .child(self.action_btn(
                            id,
                            "Open ›",
                            BtnStyle::Ghost,
                            false,
                            move |this, _, cx| {
                                this.update_settings_ui(cx, |s| s.select_tab(target));
                            },
                            cx,
                        )),
                    cx,
                )
            })
            .collect();
        for entry in cross_hits {
            let (sq_icon, top_rgb, bottom_rgb) = entry.squircle;
            let dest_fn = entry.destination;
            let btn_id = format!("settings-search-{}", entry.id);
            rows.push(responsive_row(
                narrow,
                false,
                entry.title,
                Some(entry.subtitle.into()),
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(squircle_icon(sq_icon, top_rgb, bottom_rgb, 18.0))
                    .child(quiet_value(entry.sphere_label, cx))
                    .child(self.action_btn(
                        btn_id,
                        "Open ›",
                        BtnStyle::Ghost,
                        false,
                        move |this, window, cx| {
                            this.update_settings_ui(cx, |s| {
                                s.clear_draft(SettingsInputField::Search);
                            });
                            this.navigate_with_return(
                                "Settings",
                                CloakDestination::Settings {
                                    sub: SettingsSubRoute::General,
                                },
                                dest_fn(),
                                window,
                                cx,
                            );
                        },
                        cx,
                    )),
                cx,
            ));
        }
        v_flex()
            .id("settings-search-results")
            .w_full()
            .gap_2()
            .child(quiet_value(human_plural(total, "match", "matches"), cx))
            .child(group_rows("settings-search-results-group", rows, cx))
    }

    fn augment_shortcuts_pane(
        &self,
        base: Stateful<Div>,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let status = SettingsGlobal::hotkey_backend_status(cx);
        let reg_errors = SettingsGlobal::hotkey_registration_errors(cx);
        let status_tone = if status.scope == GlobalHotkeyScope::Global {
            cx.theme().green
        } else {
            cx.theme().warning
        };
        let conflict_summary = (!reg_errors.is_empty()).then(|| {
            reg_errors
                .iter()
                .map(|(act, msg)| format!("{act}: {msg}"))
                .collect::<Vec<_>>()
                .join(" · ")
        });
        base.when_some(conflict_summary, |el, msg| {
            el.child(notice_banner(
                NoticeTone::SecurityOrange,
                "OS Global Hotkey Conflict",
                Some(msg.into()),
                cx,
            ))
        })
        .child(group_rows(
            "settings-group-hotkey-backend",
            [
                row(
                    narrow,
                    "Global Hotkey Delivery",
                    &status.detail,
                    div()
                        .id("settings-hotkey-backend-status")
                        .px_2()
                        .py_0p5()
                        .rounded(px(6.))
                        .bg(cx.theme().background)
                        .border_1()
                        .border_color(status_tone)
                        .text_xs()
                        .font_semibold()
                        .text_color(status_tone)
                        .child(status.status_label)
                        .test_support(),
                    cx,
                ),
                row(
                    narrow,
                    "Reset Global Shortcuts",
                    "Restores Quick Bar, Command Wheel, and Pop-Out Chat to platform defaults.",
                    self.action_btn(
                        "shortcut-reset-defaults",
                        "Reset Defaults",
                        BtnStyle::Ghost,
                        self.session.read(cx).locked
                            || self.service.has_external_readonly_host()
                            || self.is_any_break_ui_active(cx),
                        |this, _, cx| {
                            if this.session.read(cx).locked
                                || this.service.has_external_readonly_host()
                                || this.is_any_break_ui_active(cx)
                            {
                                return;
                            }
                            let db = this.service.db_path();
                            let _ = SettingsGlobal::reset_shortcuts_to_defaults(
                                &this.window_id,
                                &db,
                                cx,
                            );
                            cx.notify();
                        },
                        cx,
                    ),
                    cx,
                ),
            ],
            cx,
        ))
    }

    pub(super) fn update_settings_ui(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut SettingsUiState),
    ) {
        let db = self.service.db_path();
        SettingsGlobal::mutate_ui(&self.window_id, &db, cx, f);
        cx.notify();
    }

    pub(super) fn update_settings_prefs(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut PersistedSettings),
    ) -> bool {
        if self.session.read(cx).locked
            || self.service.has_external_readonly_host()
            || self.is_any_break_ui_active(cx)
            || !self.service.snapshot().is_ok_and(|s| !s.locked)
        {
            return false;
        }
        let db = self.service.db_path();
        let prev_save = SettingsGlobal::ensure(&self.window_id, &db, cx)
            .1
            .save_chat_history;
        let ok = SettingsGlobal::mutate_prefs(&self.window_id, &db, cx, f);
        if ok {
            let new_save = SettingsGlobal::ensure(&self.window_id, &db, cx)
                .1
                .save_chat_history;
            if new_save != prev_save {
                let _ = self.service.workspace_set_default_save_history(new_save);
            }
        }
        cx.notify();
        ok
    }

    pub(super) fn update_settings_both<R>(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut SettingsUiState, &mut PersistedSettings) -> (R, bool),
    ) -> R {
        self.update_settings_both_checked(cx, f).0
    }

    pub(super) fn update_settings_both_checked<R>(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut SettingsUiState, &mut PersistedSettings) -> (R, bool),
    ) -> (R, bool) {
        let db = self.service.db_path();
        let prev_save = SettingsGlobal::ensure(&self.window_id, &db, cx)
            .1
            .save_chat_history;
        let out = SettingsGlobal::mutate_both_checked(&self.window_id, &db, cx, f);
        if out.1 {
            let new_save = SettingsGlobal::ensure(&self.window_id, &db, cx)
                .1
                .save_chat_history;
            if new_save != prev_save {
                let _ = self.service.workspace_set_default_save_history(new_save);
            }
        }
        cx.notify();
        out
    }

    pub(super) fn render_door_toggle_and_restart(
        &self,
        toggle_id: &'static str,
        toggle_label: &'static str,
        toggle_style: BtnStyle,
        restart_id: &'static str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> [AnyElement; 2] {
        use cloak_desktop_service::domains::door_gateway::DoorGatewayConfig;
        [
            self.action_btn(
                toggle_id,
                toggle_label,
                toggle_style,
                disabled,
                |this, _, cx| {
                    if this.is_any_break_ui_active(cx) {
                        return;
                    }
                    let snap = this.service.door_gateway_snapshot();
                    let cfg = if snap.running {
                        DoorGatewayConfig {
                            paused: Some(true),
                            ..DoorGatewayConfig::default()
                        }
                    } else {
                        DoorGatewayConfig {
                            enabled: Some(true),
                            paused: Some(false),
                            port: Some(this.settings_door_port(cx)),
                            ..DoorGatewayConfig::default()
                        }
                    };
                    this.apply_door_config_from_ui(cfg, None, cx);
                },
                cx,
            )
            .into_any_element(),
            self.action_btn(
                restart_id,
                "Restart",
                BtnStyle::Ghost,
                disabled,
                |this, _, cx| {
                    if this.is_any_break_ui_active(cx) {
                        return;
                    }
                    let port = this.settings_door_port(cx);
                    this.apply_door_config_from_ui(
                        DoorGatewayConfig {
                            enabled: Some(true),
                            paused: Some(false),
                            port: Some(port),
                            restart: true,
                            ..DoorGatewayConfig::default()
                        },
                        Some(format!("Restarted CloakDoor on localhost:{port}.")),
                        cx,
                    );
                },
                cx,
            )
            .into_any_element(),
        ]
    }

    pub(super) fn action_btn(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        style: BtnStyle,
        disabled: bool,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Button {
        let b = Button::new(id)
            .xsmall()
            .disabled(disabled)
            .label(label)
            .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)));
        match style {
            BtnStyle::Default => b,
            BtnStyle::Primary => b.primary(),
            BtnStyle::Ghost => b.ghost(),
            BtnStyle::Danger => b.danger(),
        }
    }

    pub(super) fn pref_switch(
        &self,
        id: impl Into<ElementId>,
        checked: bool,
        disabled: bool,
        label: impl Into<SharedString>,
        mutate: impl Fn(&mut PersistedSettings, bool) + 'static,
        cx: &mut Context<Self>,
    ) -> Switch {
        Switch::new(id)
            .checked(checked)
            .disabled(disabled)
            .accessibility_label(label)
            .on_click(cx.listener(move |this, val: &bool, _, cx| {
                let next = *val;
                this.update_settings_prefs(cx, |p| mutate(p, next));
            }))
    }

    pub(super) fn ui_switch(
        &self,
        id: impl Into<ElementId>,
        checked: bool,
        label: impl Into<SharedString>,
        mutate: impl Fn(&mut SettingsUiState, bool) + 'static,
        cx: &mut Context<Self>,
    ) -> Switch {
        Switch::new(id)
            .checked(checked)
            .accessibility_label(label)
            .on_click(cx.listener(move |this, val: &bool, _, cx| {
                let next = *val;
                this.update_settings_ui(cx, |s| mutate(s, next));
            }))
    }

    pub(super) fn toggle_rows(
        &self,
        specs: &[BoolPrefRow],
        prefs: &PersistedSettings,
        narrow: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        specs
            .iter()
            .map(|r| {
                responsive_row(
                    narrow,
                    false,
                    r.title,
                    Some(r.subtitle.into()),
                    self.pref_switch(r.id, (r.get)(prefs), disabled, r.a11y, r.set, cx),
                    cx,
                )
            })
            .collect()
    }

    pub(super) fn dismissible_banner(
        &self,
        ids: (&'static str, &'static str),
        content: (NoticeTone, &'static str, String),
        on_dismiss: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_flex()
            .id(ids.0)
            .w_full()
            .flex_shrink_0()
            .gap_2()
            .items_start()
            .child(div().flex_1().min_w_0().child(notice_banner(
                content.0,
                content.1,
                Some(content.2.into()),
                cx,
            )))
            .child(self.action_btn(
                ids.1,
                "Dismiss",
                BtnStyle::Ghost,
                false,
                move |this, _, cx| on_dismiss(this, cx),
                cx,
            ))
            .into_any_element()
    }

    pub(super) fn input_submit_row(
        &self,
        spec: InputSubmitSpec,
        inputs: Option<&[Entity<InputState>; 7]>,
        on_submit: impl Fn(&mut SettingsUiState, &mut PersistedSettings) -> bool + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        responsive_row(
            spec.narrow,
            spec.stack_wide,
            spec.title,
            spec.subtitle,
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .flex_wrap()
                .child(self.native_input(spec.field, inputs, spec.narrow || spec.stack_wide, cx))
                .child(self.action_btn(
                    spec.btn_id,
                    spec.btn_label,
                    spec.style,
                    false,
                    move |this, _, cx| {
                        this.update_settings_both(cx, |ui, p| ((), on_submit(ui, p)));
                    },
                    cx,
                )),
            cx,
        )
    }

    pub(super) fn native_input(
        &self,
        field: SettingsInputField,
        inputs: Option<&[Entity<InputState>; 7]>,
        expand: bool,
        cx: &App,
    ) -> AnyElement {
        let spec = field.spec();
        let inner: AnyElement = if let Some(arr) = inputs {
            Input::new(&arr[field.idx()])
                .id(spec.id)
                .xsmall()
                .w_full()
                .into_any_element()
        } else {
            quiet_value(spec.placeholder, cx).into_any_element()
        };
        let mut wrap = div().min_w(px(120.)).child(inner);
        wrap = if expand {
            wrap.flex_1().max_w_full()
        } else {
            wrap.w(px(220.)).max_w_full()
        };
        wrap.into_any_element()
    }
}

pub(super) fn settings_pane(id: &'static str) -> Stateful<Div> {
    v_flex().id(id).w_full().min_w_0().flex_shrink_0().gap_4()
}

pub(super) fn text_note_row(id: &'static str, text: String, muted: bool, cx: &App) -> AnyElement {
    let col = if muted {
        cx.theme().muted_foreground
    } else {
        cx.theme().foreground
    };
    div()
        .id(id)
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .px_3()
        .py_2()
        .text_xs()
        .text_color(col)
        .child(text)
        .into_any_element()
}

pub(super) fn md_preview_row(id: &'static str, md: String) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .p_3()
        .child(gpui_kit::component::text::TextView::markdown(id, md).selectable(true))
        .into_any_element()
}

pub(super) fn kv_rows(
    narrow: bool,
    items: &[(&'static str, Option<&'static str>, &'static str)],
    cx: &App,
) -> Vec<AnyElement> {
    items
        .iter()
        .map(|&(t, sub, val)| {
            responsive_row(
                narrow,
                false,
                t,
                sub.map(Into::into),
                quiet_value(val, cx),
                cx,
            )
        })
        .collect()
}

pub(super) fn virtual_two_line_row(
    id: (&'static str, usize),
    height: f32,
    title: String,
    subtitle: String,
    trailing: impl IntoElement,
    cx: &App,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .w_full()
        .min_w_0()
        .h(px(height))
        .overflow_hidden()
        .px_3()
        .py_1()
        .gap_2()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_semibold()
                        .child(title),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(subtitle),
                ),
        )
        .child(div().flex_shrink_0().child(trailing))
}

/// Renders an Apple System Settings row horizontally on desktop, or cleanly stacked
/// when inside a 320px narrow pane or carrying wide multi-button/input controls.
pub(super) fn responsive_row(
    narrow: bool,
    stack_wide: bool,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    trailing: impl IntoElement,
    cx: &App,
) -> AnyElement {
    if !narrow && !stack_wide {
        return settings_row(title, subtitle, trailing, cx).into_any_element();
    }
    v_flex()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2p5()
        .gap_2()
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().font_medium().child(title.into()))
                .when_some(subtitle, |el, sub| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(sub),
                    )
                }),
        )
        .child(h_flex().w_full().min_w_0().flex_wrap().child(trailing))
        .into_any_element()
}

pub(super) fn group_rows(
    id: impl Into<ElementId>,
    rows: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> Stateful<Div> {
    let mut g = settings_group(id, cx).flex_shrink_0();
    for (idx, row) in rows.into_iter().enumerate() {
        if idx > 0 {
            g = g.child(row_divider(cx));
        }
        g = g.child(row);
    }
    g
}

pub(super) fn row(
    narrow: bool,
    title: impl Into<SharedString>,
    sub: &str,
    trailing: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let subtitle = (!sub.is_empty()).then(|| sub.to_owned().into());
    responsive_row(narrow, false, title, subtitle, trailing, cx)
}

pub(super) fn wide_row(
    narrow: bool,
    title: impl Into<SharedString>,
    sub: &str,
    trailing: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let subtitle = (!sub.is_empty()).then(|| sub.to_owned().into());
    responsive_row(narrow, true, title, subtitle, trailing, cx)
}

pub(super) fn seg_btns<T: Copy + PartialEq + 'static>(
    items: impl IntoIterator<Item = (T, String, &'static str)>,
    active: T,
    cx: &mut Context<WorkspaceWindow>,
    on_pick: impl Fn(&mut WorkspaceWindow, T, &mut Window, &mut Context<WorkspaceWindow>)
    + Copy
    + 'static,
) -> Div {
    h_flex()
        .gap_1()
        .flex_wrap()
        .children(items.into_iter().map(move |(val, id, label)| {
            let btn = Button::new(id)
                .xsmall()
                .label(label)
                .on_click(cx.listener(move |this, _, window, cx| on_pick(this, val, window, cx)));
            if active == val {
                btn.primary()
            } else {
                btn.ghost()
            }
        }))
}

pub(super) fn enum_seg_btns<T: Copy + PartialEq + 'static>(
    all: &[T],
    id_prefix: &'static str,
    label_of: fn(T) -> &'static str,
    active: T,
    cx: &mut Context<WorkspaceWindow>,
    on_pick: impl Fn(&mut WorkspaceWindow, T, &mut Window, &mut Context<WorkspaceWindow>)
    + Copy
    + 'static,
) -> Div {
    seg_btns(
        all.iter()
            .copied()
            .map(|v| (v, format!("{id_prefix}{}", label_of(v)), label_of(v))),
        active,
        cx,
        on_pick,
    )
}
