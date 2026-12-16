//! Searchable 10-Tab Apple System Settings shell (`WP-1D` / Phase 1 exclusive ownership).

mod schema;
mod tabs_primary;
mod tabs_system;

use self::schema::{
    PersistedSettings, SettingsGlobal, SettingsInputField, SettingsTab, search_settings,
};
use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, agent_details_strip, human_plural, middle_truncate, notice_banner,
    page_header, quiet_value, row_divider, settings_group, settings_row,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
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

pub(super) struct EditableChipSpec<'a> {
    pub id: &'static str,
    pub field: SettingsInputField,
    pub value: &'a str,
    pub placeholder: &'static str,
    pub focused: bool,
    pub focus_handle: FocusHandle,
    pub narrow: bool,
}

impl WorkspaceWindow {
    pub(crate) fn render_settings_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let db_path = self.service.db_path();
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let active_tab = st.active_tab;
        let can_back = !st.d.back_stack.is_empty();
        let can_forward = !st.d.forward_stack.is_empty();
        let search_query = st.d.search_query.clone();
        let active_input = st.d.active_input;
        let focus_handle = st.focus_handle.clone();
        let break_mode = st.break_ui_mode;
        let narrow = st.d.narrow_preview_320;
        let pending_ext = st.d.pending_external_browser.clone();
        let status_banner = st.d.status_banner.clone();
        let show_tooltips = prefs.show_agent_tooltips;
        let door_port = prefs.door_port;

        let engine_subtitle = if sess.offline_session_enforced {
            "Offline Session".to_owned()
        } else {
            match sess.security_profile {
                SecurityProfile::LocalOnly => "Local only".to_owned(),
                SecurityProfile::AnonCloud if sess.apps_paused => "Tor · Apps paused".to_owned(),
                SecurityProfile::AnonCloud => "Anonymous cloud · Tor".to_owned(),
                SecurityProfile::PrivateCloud if sess.apps_paused => "Apps paused".to_owned(),
                SecurityProfile::PrivateCloud => format!("Running · localhost:{door_port}"),
            }
        };

        let search_box =
            self.render_search_box(&search_query, active_input, focus_handle.clone(), cx);
        let detail_body = if !search_query.trim().is_empty() {
            self.render_settings_search_results(&search_query, narrow, cx)
        } else {
            match active_tab {
                SettingsTab::General => self.render_tab_general(cx),
                SettingsTab::RemoteHosts => self.render_tab_remote_hosts(cx),
                SettingsTab::Interface => self.render_tab_interface(cx),
                SettingsTab::Themes => self.render_tab_themes(cx),
                SettingsTab::Shortcuts => self.render_tab_shortcuts(cx),
                SettingsTab::Notifications => self.render_tab_notifications(cx),
                SettingsTab::StatusAndProofs => self.render_tab_status_proofs(cx),
                SettingsTab::Advanced => self.render_tab_advanced(cx),
                SettingsTab::Developer => self.render_tab_developer(cx),
                SettingsTab::Feedback => self.render_tab_feedback(cx),
            }
        };

        let tab_meta = active_tab.meta();
        let detail_pane = v_flex()
            .id("settings-detail-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .when(break_mode != BreakUiMode::Normal, |el| {
                el.child(
                    h_flex()
                        .w_full()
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
                                let db = this.service.db_path();
                                SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                                    s.set_break_ui_mode(BreakUiMode::Normal);
                                });
                                cx.notify();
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
                            |this, _, cx| {
                                let db = this.service.db_path();
                                SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                                    s.go_back()
                                });
                                cx.notify();
                            },
                            cx,
                        ))
                        .child(self.action_btn(
                            "settings-nav-forward",
                            "›",
                            BtnStyle::Ghost,
                            !can_forward,
                            |this, _, cx| {
                                let db = this.service.db_path();
                                SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                                    s.go_forward()
                                });
                                cx.notify();
                            },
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
                        let db = this.service.db_path();
                        let copied = summary.clone();
                        SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                            s.d.status_banner = Some(format!("Copied Agent Details:\n{copied}"));
                        });
                        cx.notify();
                    }),
                    cx,
                ))
            })
            .when_some(status_banner, |el, msg| {
                el.child(notice_banner(
                    NoticeTone::InfoBlue,
                    "Settings Notice",
                    Some(msg.into()),
                    cx,
                ))
            })
            .when_some(
                (!sess.locked).then_some(pending_ext).flatten(),
                |el, ext| {
                    // Re-evaluate live Offline Session posture so a stale banner never bypasses Offline.
                    let open_allowed = ext.open_allowed && !sess.offline_session_enforced;
                    let detail = if !open_allowed {
                        ext.copy_only_reason
                            .clone()
                            .unwrap_or_else(|| "Offline Session active — copy link only.".into())
                    } else {
                        ext.url.clone()
                    };
                    let url_copy = ext.url.clone();
                    el.child(
                        settings_group("settings-external-browser-confirm", cx).child(
                            responsive_row(
                                narrow,
                                true,
                                format!("External Link: {}", ext.host),
                                Some(detail.into()),
                                h_flex()
                                    .gap_1()
                                    .flex_wrap()
                                    .child(self.action_btn(
                                        "ext-browser-copy",
                                        "Copy Link",
                                        BtnStyle::Default,
                                        false,
                                        move |this, _, cx| {
                                            let db = this.service.db_path();
                                            let u = url_copy.clone();
                                            SettingsGlobal::mutate_ui(
                                                &this.window_id,
                                                &db,
                                                cx,
                                                |s| {
                                                    s.d.status_banner =
                                                        Some(format!("Link ready to paste: {u}"));
                                                    s.d.pending_external_browser = None;
                                                },
                                            );
                                            cx.notify();
                                        },
                                        cx,
                                    ))
                                    .when(open_allowed, |row| {
                                        row.child(self.action_btn(
                                            "ext-browser-open",
                                            "Confirm Open",
                                            BtnStyle::Primary,
                                            false,
                                            |this, _, cx| {
                                                let db = this.service.db_path();
                                                SettingsGlobal::mutate_ui(
                                                    &this.window_id,
                                                    &db,
                                                    cx,
                                                    |s| {
                                                        s.d.status_banner = Some(
                                                "External browser open confirmed by user.".into(),
                                            );
                                                        s.d.pending_external_browser = None;
                                                    },
                                                );
                                                cx.notify();
                                            },
                                            cx,
                                        ))
                                    })
                                    .child(self.action_btn(
                                        "ext-browser-dismiss",
                                        "Cancel",
                                        BtnStyle::Ghost,
                                        false,
                                        |this, _, cx| {
                                            let db = this.service.db_path();
                                            SettingsGlobal::mutate_ui(
                                                &this.window_id,
                                                &db,
                                                cx,
                                                |s| {
                                                    s.d.pending_external_browser = None;
                                                },
                                            );
                                            cx.notify();
                                        },
                                        cx,
                                    )),
                                cx,
                            ),
                        ),
                    )
                },
            )
            .child(detail_body);

        let nav_items = self.render_tab_nav(active_tab, &search_query, narrow, cx);
        let root = div()
            .id("settings-sphere-surface")
            .track_focus(&focus_handle)
            .size_full()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                let db = this.service.db_path();
                if SettingsGlobal::mutate_both(&this.window_id, &db, cx, |ui, prefs| {
                    ui.handle_key_down(ev, prefs)
                }) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }));

        if narrow {
            root.child(
                v_flex()
                    .w(px(320.))
                    .h_full()
                    .border_r_1()
                    .border_color(cx.theme().border)
                    .child(
                        v_flex()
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
        active_input: Option<SettingsInputField>,
        focus_handle: FocusHandle,
        cx: &mut Context<Self>,
    ) -> Div {
        let focused = active_input == Some(SettingsInputField::Search);
        let label = if query.is_empty() {
            if focused {
                "Search Settings…▏".to_owned()
            } else {
                "Search Settings".to_owned()
            }
        } else if focused {
            format!("{query}▏")
        } else {
            query.to_owned()
        };
        let search_btn = Button::new("settings-search-input")
            .xsmall()
            .flex_1()
            .min_w_0()
            .label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                let db = this.service.db_path();
                SettingsGlobal::mutate_both(&this.window_id, &db, cx, |ui, prefs| {
                    ui.focus_field(SettingsInputField::Search, prefs);
                    ((), false)
                });
                window.focus(&focus_handle, cx);
                cx.notify();
            }));
        let search_btn = if focused {
            search_btn.outline()
        } else {
            search_btn.ghost()
        };
        h_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .rounded(px(8.))
                    .bg(cx.theme().background)
                    .border_1()
                    .border_color(if focused {
                        cx.theme().primary
                    } else {
                        cx.theme().border
                    })
                    .child(search_btn),
            )
            .when(!query.is_empty(), |el| {
                el.child(self.action_btn(
                    "settings-search-clear",
                    "×",
                    BtnStyle::Ghost,
                    false,
                    |this, _, cx| {
                        let db = this.service.db_path();
                        SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                            s.d.search_query.clear();
                        });
                        cx.notify();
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
                let mut btn = self.action_btn(
                    meta.id,
                    meta.title,
                    if selected {
                        BtnStyle::Primary
                    } else {
                        BtnStyle::Ghost
                    },
                    false,
                    move |this, _, cx| {
                        let db = this.service.db_path();
                        SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| s.select_tab(tab));
                        cx.notify();
                    },
                    cx,
                );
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
        let hits = search_settings(query);
        if hits.is_empty() {
            return v_flex().id("settings-search-results-empty").w_full().child(notice_banner(
                NoticeTone::Neutral,
                "No Matching Settings",
                Some(
                    format!(
                        "No settings matched \"{}\". Try Tor, updates, spend, shortcuts, migration, or proofs.",
                        query.trim()
                    )
                    .into(),
                ),
                cx,
            ));
        }
        let rows: Vec<AnyElement> = hits
            .iter()
            .map(|&&(id, title, sub, target, _)| {
                responsive_row(
                    narrow,
                    false,
                    title,
                    Some(sub.into()),
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(quiet_value(target.meta().title, cx))
                        .child(self.action_btn(
                            id,
                            "Open ›",
                            BtnStyle::Ghost,
                            false,
                            move |this, _, cx| {
                                let db = this.service.db_path();
                                SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                                    s.select_tab(target);
                                });
                                cx.notify();
                            },
                            cx,
                        )),
                    cx,
                )
            })
            .collect();
        v_flex()
            .id("settings-search-results")
            .w_full()
            .gap_2()
            .child(quiet_value(
                human_plural(hits.len(), "match", "matches"),
                cx,
            ))
            .child(group_rows("settings-search-results-group", rows, cx))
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
                let db = this.service.db_path();
                SettingsGlobal::mutate_prefs(&this.window_id, &db, cx, |p| mutate(p, next));
                cx.notify();
            }))
    }

    pub(super) fn editable_chip(&self, spec: EditableChipSpec<'_>, cx: &mut Context<Self>) -> Div {
        let cap = if spec.narrow { 22 } else { 36 };
        let display = if spec.value.is_empty() {
            spec.placeholder.to_owned()
        } else {
            middle_truncate(spec.value, cap)
        };
        let label = if spec.focused {
            format!("{display}▏")
        } else {
            display
        };
        let field = spec.field;
        let focus_handle = spec.focus_handle;
        let btn = Button::new(spec.id)
            .xsmall()
            .w_full()
            .label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                let db = this.service.db_path();
                SettingsGlobal::mutate_both(&this.window_id, &db, cx, |ui, prefs| {
                    ui.focus_field(field, prefs);
                    ((), false)
                });
                window.focus(&focus_handle, cx);
                cx.notify();
            }));
        let btn = if spec.focused {
            btn.outline()
        } else {
            btn.ghost()
        };
        let el = div()
            .rounded(px(6.))
            .bg(cx.theme().background)
            .border_1()
            .border_color(if spec.focused {
                cx.theme().primary
            } else {
                cx.theme().border
            })
            .child(btn);
        if spec.narrow {
            el.min_w(px(120.)).flex_1().max_w_full()
        } else {
            el.min_w(px(140.)).max_w(px(260.))
        }
    }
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
    let mut g = settings_group(id, cx);
    for (idx, row) in rows.into_iter().enumerate() {
        if idx > 0 {
            g = g.child(row_divider(cx));
        }
        g = g.child(row);
    }
    g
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
