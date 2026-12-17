//! Main Regents sphere UI shell:
//! - Accessible `Button`-based product rail with distinct colored **13-block Crown logos** for
//!   `All Apps` + all 10 Regents slugs (`"today"` redirects cleanly to `"gallery"`)
//! - `All Apps` gallery grid, editable session-only drafts, native `v_virtual_list`,
//!   `cloak_core::regents_work::valid_url` external link validation bar, and Ask Agent footer.

use super::schema::{REGENTS_PRODUCTS, RegentsResultItem, RegentsSlug, regents_online_allowed};
use super::state::RegentsWorkbenchView;
use crate::state::{AppSession, gallery};
use cloak_ui_kit::{
    BreakUiMode, Btn, LucideIcon, NoticeTone, act_btn, banner, btn, btn_pair, card_box,
    choice_strip, col, compact_scroll_tabs, dev_preview_banner, empty_state_card, end_truncate,
    human_plural, middle_truncate, notice_banner, pick, quiet_value, regents_crown_mark,
    regents_crown_tile, row_wrap, section_heading_sm, section_heading_xs, section_sub,
    selectable_vlist_row, sidebar_rail, toggle_btn, virtual_list_frame, wrap_bar,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, button::Button, h_flex, input::Input, v_flex,
    v_virtual_list,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

impl Render for RegentsWorkbenchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        self.sync_session_posture(&sess, cx);
        self.ensure_mounted(window, cx);
        let break_mode = self.break_ui_mode(cx);
        let spec = self.active_slug.spec();
        let online = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        let results = self.filtered_results(break_mode);
        let total = self.total_slug_results();
        let compact = window.viewport_size().width < px(900.);
        let rem_scale = (f32::from(window.rem_size()) / 16.0).max(1.0);

        h_flex()
            .id("regents-workbench-shell")
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .when(!compact, |row| row.child(self.render_product_rail(cx)))
            .child(
                v_flex()
                    .id("regents-main-pane")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(compact, |el| el.p_2().gap_2())
                    .when(!compact, |el| el.p_4().gap_3())
                    .overflow_y_scroll()
                    .when(compact, |c| c.child(self.render_compact_slug_bar(cx)))
                    .child(self.render_product_header(&sess, online, cx))
                    .when(break_mode != BreakUiMode::Normal, |el| {
                        el.child(dev_preview_banner(
                            break_mode,
                            "Showing synthetic preview results — switch to Live for real workspace state.",
                            cx,
                        ))
                    })
                    .when(!online, |el| {
                        el.child(banner(
                            NoticeTone::SecurityOrange,
                            "Offline or Local only active — public Regents lookups and web links are paused",
                            "Local SIWA identities, Defend repair records, session drafts, and offline Phone Companion stay available.",
                            cx,
                        ))
                    })
                    .when_some(self.error_notice.clone(), |el, err| {
                        el.child(notice_banner(NoticeTone::ErrorRed, err, None, cx))
                    })
                    .when_some(self.status_notice.clone(), |el, note| {
                        el.child(notice_banner(NoticeTone::InfoBlue, note, None, cx))
                    })
                    .when_some(self.staged_ask_prompt.clone(), |el, prompt| {
                        el.child(banner(
                            NoticeTone::Neutral,
                            "Staged Local Chat prompt (data-only quote; active Chat draft untouched)",
                            end_truncate(&prompt, 120),
                            cx,
                        ))
                    })
                    .when_some(self.pending_external_url.clone(), |el, url| {
                        el.child(self.render_external_browser_confirm(&url, &sess, online, cx))
                    })
                    .when(self.agents_modal_open, |el| {
                        el.child(self.render_agents_modal(&sess, cx))
                    })
                    .map(|el| match self.active_slug {
                        RegentsSlug::Gallery => el.child(self.render_all_apps_gallery(&sess, cx)),
                        RegentsSlug::Mobile => el
                            .child(self.render_phone_companion_card(&sess, cx))
                            .child(self.render_product_results_section(
                                results, total, online, compact, rem_scale, cx,
                            )),
                        _ => el
                            .child(self.render_product_controls(online, cx))
                            .when(self.editing_draft, |c| {
                                c.child(self.render_local_draft_editor(cx))
                            })
                            .child(self.render_product_results_section(
                                results, total, online, compact, rem_scale, cx,
                            ))
                            .when(self.active_slug == RegentsSlug::Techtree, |c| {
                                c.child(self.render_regents_account_card(&sess, cx))
                            }),
                    })
                    .when(spec.slug != RegentsSlug::Siwa, |el| {
                        el.child(self.render_ask_agent_footer(cx))
                    }),
            )
    }
}

impl RegentsWorkbenchView {
    fn render_compact_slug_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let items: Vec<(RegentsSlug, &'static str)> = REGENTS_PRODUCTS
            .iter()
            .map(|s| (s.slug, s.display_title))
            .collect();
        let weak = cx.weak_entity();
        compact_scroll_tabs(
            "regents-compact-slugs",
            "regents-cslug",
            &items,
            self.active_slug,
            move |slug, w, cx| {
                let _ = weak.update(cx, |this, cx| this.select_slug(slug, w, cx));
            },
        )
    }

    fn render_product_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        sidebar_rail("regents-product-rail", 196.0, cx)
            .p_2p5()
            .child(
                h_flex()
                    .px_2()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .child(regents_crown_tile(0x0A84FF, 22.0))
                    .child(div().text_sm().font_semibold().child("Regents")),
            )
            .children(REGENTS_PRODUCTS.iter().map(|spec| {
                let target = spec.slug;
                let b =
                    Button::new(format!("regents-slug-{}", spec.slug_str))
                        .xsmall()
                        .w_full()
                        .justify_start()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_slug(target, window, cx)
                        }))
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .child(regents_crown_mark(16.0, rgb(spec.accent_hex).into()))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .font_medium()
                                        .child(spec.display_title),
                                ),
                        );
                v_flex()
                    .w_full()
                    .gap_0p5()
                    .when_some(spec.sidebar_group, |c, grp| {
                        c.child(
                            div()
                                .px_2()
                                .pt_2()
                                .pb_0p5()
                                .text_xs()
                                .font_semibold()
                                .text_color(cx.theme().muted_foreground)
                                .child(grp),
                        )
                    })
                    .child(cloak_ui_kit::sidebar_button(
                        b,
                        self.active_slug == target,
                        cx,
                    ))
            }))
    }

    fn render_product_header(
        &self,
        sess: &AppSession,
        online: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let spec = self.active_slug.spec();
        let web_url = spec.web_url;
        h_flex()
            .id("regents-product-header")
            .w_full()
            .min_w_0()
            .gap_3()
            .items_start()
            .justify_between()
            .flex_wrap()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2p5()
                    .items_center()
                    .child(regents_crown_tile(spec.accent_hex, 34.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().text_lg().font_semibold().child(spec.display_title))
                            .child(quiet_value(spec.detail, cx)),
                    ),
            )
            .child(
                row_wrap()
                    .min_w_0()
                    .max_w_full()
                    .child(btn(
                        "regents-open-agents-modal",
                        "Regents Agents…",
                        Btn::Primary,
                        sess.locked && !self.agents_modal_open,
                        cx.listener(|this, _, window, cx| {
                            if this.agents_modal_open {
                                this.close_agents_modal(window, cx);
                            } else {
                                this.agents_modal_open = true;
                            }
                            cx.notify();
                        }),
                    ))
                    .child(btn(
                        "regents-open-web",
                        format!("Open {} ↗", spec.display_title),
                        Btn::Ghost,
                        !online || sess.locked,
                        cx.listener(move |this, _, _, cx| {
                            this.pending_external_url = Some(web_url.to_owned());
                            cx.notify();
                        }),
                    )),
            )
    }

    fn render_external_browser_confirm(
        &self,
        url: &str,
        sess: &AppSession,
        online: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let url_owned = url.to_owned();
        wrap_bar()
            .id("regents-external-url-confirm")
            .px_3()
            .py_2()
            .gap_3()
            .justify_between()
            .rounded(px(10.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(rgb(NoticeTone::SecurityOrange.border_hex(cx.theme().is_dark())))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(section_heading_xs("Confirm External Browser Link"))
                    .child(quiet_value(middle_truncate(url, 64), cx)),
            )
            .child(btn_pair(
                act_btn(
                    "regents-ext-cancel",
                    "Cancel",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.pending_external_url = None;
                        cx.notify();
                    }),
                ),
                btn(
                    "regents-ext-confirm",
                    "Validate Link",
                    Btn::Primary,
                    !online || sess.locked,
                    cx.listener(move |this, _, _, cx| {
                        this.pending_external_url = None;
                        let Ok(snap) = this.service.snapshot() else {
                            return;
                        };
                        let live_ok = !snap.locked
                            && regents_online_allowed(
                                snap.security_profile,
                                snap.offline_session_enforced,
                            );
                        if !live_ok {
                            this.error_notice = Some(
                                "External links are blocked while locked, offline, or in Local only mode."
                                    .into(),
                            );
                        } else if cloak_core::regents_work::valid_url(&url_owned) {
                            this.status_notice = Some(format!(
                                "Validated official Regents URL ({}).",
                                middle_truncate(&url_owned, 48)
                            ));
                            this.error_notice = None;
                        } else {
                            this.error_notice = Some(format!(
                                "Blocked unapproved external destination: {}",
                                middle_truncate(&url_owned, 52)
                            ));
                        }
                        cx.notify();
                    }),
                ),
            ))
    }

    fn render_all_apps_gallery(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pins = self
            .workspace
            .read_with(cx, |ws, cx| ws.command_wheel_state(cx).pinned_sphere_apps)
            .unwrap_or_default();
        let online = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        v_flex()
            .id("regents-all-apps-gallery")
            .w_full()
            .min_w_0()
            .gap_4()
            .when(!self.drafts.is_empty(), |c| {
                c.child(section_sub(
                    "Drafts · This session only",
                    "Saved only in memory until copied or opened in Local Chat.",
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .flex_wrap()
                        .children(self.drafts.values().map(|d| {
                            let target = d.slug;
                            act_btn(
                                format!("regents-resume-draft-{}", d.slug.slug()),
                                format!(
                                    "{}: {}",
                                    d.slug.spec().display_title,
                                    end_truncate(&d.title, 28)
                                ),
                                Btn::Ghost,
                                cx.listener(move |this, _, window, cx| {
                                    this.select_slug(target, window, cx);
                                    this.open_draft_editor(window, cx);
                                }),
                            )
                        })),
                )
            })
            .child(
                h_flex().w_full().gap_2p5().flex_wrap().children(
                    REGENTS_PRODUCTS
                        .iter()
                        .filter(|p| p.slug != RegentsSlug::Gallery)
                        .map(|spec| {
                            let target = spec.slug;
                            let (card, actions) = gallery::card(
                                card_box(format!("regents-card-box-{}", spec.slug_str), cx),
                                self.workspace.clone(),
                                (&pins, format!("regents.{}", spec.slug_str)),
                                spec.display_title,
                                (format!("regents-card-{}", spec.slug_str), "Open"),
                                cx,
                                move |this, w, cx| this.select_slug(target, w, cx),
                            );
                            let web_url = spec.web_url;
                            let website = gallery::icon(
                                format!("regents-website-{}", spec.slug_str),
                                format!("Review {} website", spec.display_title),
                                LucideIcon::ArrowUpRight,
                            )
                            .disabled(!online || sess.locked)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.pending_external_url = Some(web_url.to_owned());
                                    cx.notify();
                                },
                            ));
                            card.w(px(236.))
                                .min_w(px(180.))
                                .flex_grow(1.0)
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap_2p5()
                                        .items_center()
                                        .child(regents_crown_tile(spec.accent_hex, 30.0))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_semibold()
                                                        .child(spec.display_title),
                                                )
                                                .child(quiet_value(
                                                    pick(
                                                        spec.local_only_capable,
                                                        "Available offline",
                                                        "Public lookup",
                                                    ),
                                                    cx,
                                                )),
                                        ),
                                )
                                .child(quiet_value(end_truncate(spec.detail, 88), cx))
                                .child(actions.mt_auto().justify_end().child(website))
                        }),
                ),
            )
            .child(self.render_regents_account_card(sess, cx))
            .child(self.render_phone_companion_card(sess, cx))
    }

    fn render_product_controls(&self, online: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let spec = self.active_slug.spec();
        let can_run = spec.local_only_capable || online;
        let (primary_label, draft_slug) = (spec.primary_action_label, spec.slug);
        let weak = cx.weak_entity();
        const LANES: &[(&str, &str)] = &[
            ("All lanes", "All lanes"),
            ("Skills", "Skills"),
            ("Models", "Models"),
            ("Environments", "Environments"),
            ("Evals", "Evals"),
        ];
        wrap_bar()
            .id("regents-product-controls")
            .child(btn(
                format!("regents-op-{}", spec.primary_op),
                primary_label,
                Btn::Primary,
                self.busy_label.is_some() || !can_run,
                cx.listener(move |this, _, _, cx| this.run_lookup(primary_label, cx)),
            ))
            .when_some(spec.alt_op, |el, (_, alt_label)| {
                el.child(btn(
                    "regents-alt-lookup",
                    alt_label,
                    Btn::Ghost,
                    self.busy_label.is_some() || !can_run,
                    cx.listener(move |this, _, _, cx| this.run_lookup(alt_label, cx)),
                ))
            })
            .when(self.active_slug == RegentsSlug::Techtree, |el| {
                el.child(choice_strip(
                    "tt-lane",
                    LANES,
                    self.techtree_lane,
                    move |lane, _, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.techtree_lane = lane;
                            this.reset_scroll();
                            cx.notify();
                        });
                    },
                ))
            })
            .when_some(spec.draft_label, |el, label| {
                el.child(act_btn(
                    "regents-toggle-draft",
                    pick(self.drafts.contains_key(&draft_slug), "Review draft", label),
                    Btn::Ghost,
                    cx.listener(|this, _, window, cx| {
                        if this.editing_draft {
                            this.editing_draft = false;
                            cx.notify();
                        } else {
                            this.open_draft_editor(window, cx);
                        }
                    }),
                ))
            })
            .when_some(self.busy_label.clone(), |el, busy| {
                el.child(quiet_value(busy, cx)).child(act_btn(
                    "regents-cancel-lookup",
                    "Cancel",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.invalidate_in_flight();
                        this.status_notice = Some("Lookup cancelled.".into());
                        cx.notify();
                    }),
                ))
            })
    }

    fn render_local_draft_editor(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let slug = self.active_slug;
        card_box("regents-local-draft-card", cx)
            .child(section_heading_xs("Local Draft · This session only"))
            .child(quiet_value(
                "Nothing has been sent. Opening a website leaves your draft safely on this device.",
                cx,
            ))
            .when_some(self.draft_title_input.as_ref(), |el, inp| {
                el.child(Input::new(inp).id("regents-draft-title-input").w_full())
            })
            .when_some(self.draft_body_input.as_ref(), |el, inp| {
                el.child(Input::new(inp).id("regents-draft-body-input").w_full())
            })
            .child(
                row_wrap()
                    .gap_2()
                    .child(act_btn(
                        "regents-draft-done",
                        "Save Draft",
                        Btn::Primary,
                        cx.listener(|this, _, _, cx| {
                            this.editing_draft = false;
                            this.status_notice = Some("Draft saved for this session only.".into());
                            cx.notify();
                        }),
                    ))
                    .child(act_btn(
                        "regents-draft-copy",
                        "Copy Reviewed Text",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| this.copy_active_draft(cx)),
                    ))
                    .child(act_btn(
                        "regents-draft-discard",
                        "Discard",
                        Btn::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            this.drafts.remove(&slug);
                            this.editing_draft = false;
                            cx.notify();
                        }),
                    )),
            )
    }

    fn render_product_results_section(
        &self,
        results: Vec<RegentsResultItem>,
        total: usize,
        online: bool,
        compact: bool,
        rem_scale: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let count_label = if results.len() == total {
            human_plural(total, "result", "results")
        } else {
            format!(
                "{} of {}",
                results.len(),
                human_plural(total, "result", "results")
            )
        };
        col()
            .id("regents-results-section")
            .when_some(self.selected_result(), |el, sel| {
                let (drill_op, sel_url) = (sel.drill_op.clone(), sel.url.clone());
                el.child(
                    card_box("regents-selected-result-card", cx)
                        .gap_1p5()
                        .child(section_heading_sm(sel.title))
                        .when(!sel.detail.is_empty(), |card| {
                            card.child(quiet_value(sel.detail, cx))
                        })
                        .child(
                            row_wrap()
                                .gap_2()
                                .when_some(drill_op, |row, op| {
                                    row.child(btn(
                                        format!("regents-drill-{op}"),
                                        format!("Inspect ({op})"),
                                        Btn::Ghost,
                                        !online,
                                        cx.listener(|this, _, _, cx| {
                                            this.run_lookup("Inspect details", cx)
                                        }),
                                    ))
                                })
                                .when(!sel_url.is_empty(), |row| {
                                    row.child(btn(
                                        "regents-selected-open-url",
                                        "Open source ↗",
                                        Btn::Ghost,
                                        !online,
                                        cx.listener(move |this, _, _, cx| {
                                            this.pending_external_url = Some(sel_url.clone());
                                            cx.notify();
                                        }),
                                    ))
                                }),
                        ),
                )
            })
            .child(
                wrap_bar()
                    .when_some(self.search_input.as_ref(), |el, inp| {
                        el.child(
                            Input::new(inp)
                                .id("regents-inline-search")
                                .flex_1()
                                .min_w(px(140.))
                                .max_w(px(280.)),
                        )
                    })
                    .child(
                        div()
                            .ml_auto()
                            .flex_shrink_0()
                            .child(quiet_value(count_label, cx)),
                    ),
            )
            .map(|c| {
                if results.is_empty() {
                    let has_filter = !self.filter_query.trim().is_empty()
                        || (self.active_slug == RegentsSlug::Techtree
                            && self.techtree_lane != "All lanes");
                    return c.child(empty_state_card(
                        "regents-empty-results",
                        pick(
                            has_filter,
                            "No matching results",
                            "No live results loaded yet",
                        ),
                        pick(
                            has_filter,
                            "Clear your search filter or lane filter to see all loaded records.",
                            "Run a read-only lookup when Cloud is allowed, or create local session drafts offline.",
                        ),
                        None,
                        cx,
                    ));
                }
                let row_h = 84.0 * rem_scale;
                let item_sizes = Rc::new(vec![size(px(0.), px(row_h)); results.len()]);
                let list_h = (results.len().min(6) as f32 * row_h).max(168.0 * rem_scale);
                let results_rc = Rc::new(results);
                let sel_id = self.selected_result_id.clone();
                let (title_cap, detail_cap) = if compact { (32, 38) } else { (76, 88) };
                let vlist = v_virtual_list(
                    cx.entity(),
                    format!("regents-vlist-{}", self.active_slug.slug()),
                    item_sizes,
                    move |_this, range, _, cx| {
                        range
                            .filter_map(|ix| {
                                let item = results_rc.get(ix)?.clone();
                                let active = sel_id.as_deref() == Some(item.id.as_str());
                                let (iid, iid_btn) = (item.id.clone(), item.id.clone());
                                let right = v_flex()
                                    .max_w(px(160.))
                                    .min_w_0()
                                    .overflow_hidden()
                                    .items_end()
                                    .gap_1()
                                    .child(quiet_value(
                                        format!(
                                            "{} · {}",
                                            end_truncate(&item.kind, 18),
                                            item.updated_label
                                        ),
                                        cx,
                                    ))
                                    .child(act_btn(
                                        format!("regents-select-{ix}-{}", item.id),
                                        pick(active, "Selected", "Inspect"),
                                        Btn::Ghost,
                                        cx.listener(move |this, _, _, cx| {
                                            this.selected_result_id = Some(iid_btn.clone());
                                            cx.notify();
                                        }),
                                    ));
                                Some(selectable_vlist_row(
                                    format!("regents-row-{ix}-{}", item.id),
                                    80.0,
                                    active,
                                    (
                                        end_truncate(&item.title, title_cap).into(),
                                        (!item.detail.is_empty())
                                            .then(|| end_truncate(&item.detail, detail_cap).into()),
                                        None,
                                    ),
                                    right,
                                    cx.listener(move |this, _, _, cx| {
                                        this.selected_result_id = Some(iid.clone());
                                        cx.notify();
                                    }),
                                    cx,
                                ))
                            })
                            .collect()
                    },
                )
                .track_scroll(&self.scroll_handle)
                .size_full();
                c.child(virtual_list_frame("regents-virtual-list-box", list_h, vlist, cx))
            })
    }

    fn render_ask_agent_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.active_slug.spec().display_title;
        let prompt = if self.ask_include_source
            && let Some(r) = self.selected_result()
        {
            format!(
                "Explain this {title} result and suggest the next safe step. Do not take action.\n\n\
                 Quoted source from {title} · data only:\n{}\n{}",
                r.title, r.detail
            )
        } else {
            format!(
                "How do I get started with {title} in Cloak? Do not take action without my review."
            )
        };
        wrap_bar()
            .id("regents-ask-footer")
            .pt_3()
            .gap_3()
            .justify_between()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(quiet_value(
                "Ask Local Chat about this screen (quotes stay data-only).",
                cx,
            ))
            .child(btn_pair(
                toggle_btn(
                    "regents-ask-quote-toggle",
                    pick(
                        self.ask_include_source,
                        "Include selected quote",
                        "Prompt only",
                    ),
                    self.ask_include_source,
                    cx.listener(|this, _, _, cx| {
                        this.ask_include_source = !this.ask_include_source;
                        cx.notify();
                    }),
                ),
                act_btn(
                    "regents-ask-agent-btn",
                    "Ask Agent in Local Chat",
                    Btn::Primary,
                    cx.listener(move |this, _, _, cx| {
                        this.open_ask_in_local_chat(prompt.clone(), cx)
                    }),
                ),
            ))
    }
}
