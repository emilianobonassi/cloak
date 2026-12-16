//! Main Regents sphere UI shell:
//! - Accessible `Button`-based product rail with distinct colored **13-block Crown logos** for
//!   `All Apps` + all 11 Regents slugs (NEVER displaying `"Today"` in primary headers)
//! - `All Apps` gallery grid with keyboard-accessible buttons, editable session-only drafts,
//!   native `v_virtual_list` (ZERO pagination footers), `cloak_core::regents_work::valid_url`
//!   external link validation bar, Ask Agent footer, and dev-only `/break-ui` toggle.

use super::schema::{
    REGENTS_PRODUCTS, RegentsResultItem, RegentsSlug, regents_crown_logo, regents_online_allowed,
};
use super::state::RegentsWorkbenchView;
use crate::state::AppSession;
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, end_truncate, human_plural, middle_truncate, notice_banner,
    quiet_value, section_header,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    v_flex, v_virtual_list,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

impl Render for RegentsWorkbenchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        self.sync_session_posture(&sess);
        self.ensure_mounted(window, cx);
        self.sync_deep_link(cx);
        let spec = self.active_slug.spec();
        let online = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        let results = self.filtered_results();
        let total = self.total_slug_results();
        let show_break_ui = cfg!(any(debug_assertions, feature = "fixture-pilot"));
        let compact = window.viewport_size().width < px(900.);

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
                    .when(compact, |el| el.p_2p5().gap_2())
                    .when(!compact, |el| el.p_4().gap_3())
                    .overflow_y_scroll()
                    .when(compact, |col| col.child(self.render_compact_slug_bar(cx)))
                    .child(self.render_product_header(&sess, online, show_break_ui, cx))
                    .when(!online, |el| {
                        el.child(notice_banner(
                            NoticeTone::SecurityOrange,
                            "Offline or Local only active — public Regents lookups and web links are paused",
                            Some(
                                "Local SIWA identities, Defend repair records, session drafts, and offline Phone Companion stay available."
                                    .into(),
                            ),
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
                        el.child(notice_banner(
                            NoticeTone::Neutral,
                            "Staged Local Chat prompt (data-only quote; active Chat draft untouched)",
                            Some(end_truncate(&prompt, 120).into()),
                            cx,
                        ))
                    })
                    .when_some(self.pending_external_url.clone(), |el, url| {
                        el.child(self.render_external_browser_confirm(&url, &sess, online, cx))
                    })
                    .when(self.agents_modal_open, |el| {
                        el.child(self.render_agents_modal(&sess, cx))
                    })
                    .map(|el| {
                        if self.active_slug == RegentsSlug::Gallery {
                            el.child(self.render_all_apps_gallery(&sess, cx))
                        } else if self.active_slug == RegentsSlug::Mobile {
                            el.child(self.render_phone_companion_card(&sess, cx))
                                .child(self.render_product_results_section(
                                    results, total, online, compact, cx,
                                ))
                        } else {
                            el.child(self.render_product_controls(online, cx))
                                .when(self.editing_draft, |col| {
                                    col.child(self.render_local_draft_editor(cx))
                                })
                                .child(self.render_product_results_section(
                                    results, total, online, compact, cx,
                                ))
                                .when(self.active_slug == RegentsSlug::Techtree, |col| {
                                    col.child(self.render_regents_account_card(&sess, cx))
                                })
                        }
                    })
                    .when(spec.slug != RegentsSlug::Siwa, |el| {
                        el.child(self.render_ask_agent_footer(cx))
                    }),
            )
    }
}

impl RegentsWorkbenchView {
    fn render_compact_slug_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("regents-compact-slugs")
            .w_full()
            .min_w_0()
            .gap_1()
            .flex_wrap()
            .children(REGENTS_PRODUCTS.iter().map(|spec| {
                let target = spec.slug;
                let mut btn = Button::new(format!("regents-cslug-{}", spec.slug_str))
                    .xsmall()
                    .label(spec.display_title)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_slug(target, window, cx);
                    }));
                btn = if self.active_slug == target {
                    btn.primary()
                } else {
                    btn.ghost()
                };
                btn
            }))
    }

    fn render_product_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("regents-product-rail")
            .w(px(196.))
            .flex_shrink_0()
            .h_full()
            .p_2p5()
            .gap_1()
            .border_r_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .overflow_y_scroll()
            .child(
                h_flex()
                    .px_2()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .child(regents_crown_logo(0x0A84FF, 22.0, true))
                    .child(div().text_sm().font_semibold().child("Regents")),
            )
            .children(REGENTS_PRODUCTS.iter().map(|spec| {
                let active = self.active_slug == spec.slug;
                let target = spec.slug;
                let mut col = v_flex().w_full().gap_0p5();
                if let Some(group) = spec.sidebar_group {
                    col = col.child(
                        div()
                            .px_2()
                            .pt_2()
                            .pb_0p5()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(group),
                    );
                }
                let mut btn = Button::new(format!("regents-slug-{}", spec.slug_str))
                    .xsmall()
                    .w_full()
                    .justify_start()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_slug(target, window, cx);
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(regents_crown_logo(spec.accent_hex, 18.0, false))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .font_medium()
                                    .child(spec.display_title),
                            ),
                    );
                btn = if active { btn.primary() } else { btn.ghost() };
                col.child(btn)
            }))
    }

    fn render_product_header(
        &self,
        sess: &AppSession,
        online: bool,
        show_break_ui: bool,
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
                    .child(regents_crown_logo(spec.accent_hex, 34.0, true))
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
                h_flex()
                    .min_w_0()
                    .max_w_full()
                    .gap_1p5()
                    .items_center()
                    .flex_wrap()
                    .child(
                        Button::new("regents-open-agents-modal")
                            .xsmall()
                            .primary()
                            .label("Regents Agents…")
                            .disabled(sess.locked && !self.agents_modal_open)
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.agents_modal_open {
                                    this.close_agents_modal(window, cx);
                                } else {
                                    this.agents_modal_open = true;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("regents-open-web")
                            .xsmall()
                            .ghost()
                            .label(format!("Open {} ↗", spec.display_title))
                            .disabled(!online || sess.locked)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pending_external_url = Some(web_url.to_owned());
                                cx.notify();
                            })),
                    )
                    .when(show_break_ui, |row| row.child(self.render_break_ui_bar(cx))),
            )
    }

    fn render_break_ui_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("regents-break-ui-toggle")
            .max_w_full()
            .flex_wrap()
            .gap_0p5()
            .p_0p5()
            .rounded(px(8.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().border)
            .children(BreakUiMode::ALL.iter().copied().map(|mode| {
                let mut btn = Button::new(format!("regents-{}", mode.id()))
                    .xsmall()
                    .label(mode.label())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_break_ui_mode(mode, cx)));
                btn = if self.break_ui_mode == mode {
                    btn.primary()
                } else {
                    btn.ghost()
                };
                btn
            }))
    }

    fn render_external_browser_confirm(
        &self,
        url: &str,
        sess: &AppSession,
        online: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let url_owned = url.to_owned();
        h_flex()
            .id("regents-external-url-confirm")
            .w_full()
            .min_w_0()
            .px_3()
            .py_2()
            .gap_3()
            .items_center()
            .justify_between()
            .flex_wrap()
            .rounded(px(10.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(rgb(NoticeTone::SecurityOrange.border_hex(cx.theme().is_dark())))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(div().text_xs().font_semibold().child("Confirm External Browser Link"))
                    .child(quiet_value(middle_truncate(url, 64), cx)),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .child(
                        Button::new("regents-ext-cancel")
                            .xsmall()
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pending_external_url = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("regents-ext-confirm")
                            .xsmall()
                            .primary()
                            .label("Validate Link")
                            .disabled(!online || sess.locked)
                            .on_click(cx.listener(move |this, _, _, cx| {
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
                                        "Validated Regents destination ({}; OS browser handoff wires in Wave 2).",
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
                            })),
                    ),
            )
    }

    fn render_all_apps_gallery(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .id("regents-all-apps-gallery")
            .w_full()
            .min_w_0()
            .gap_4()
            .when(!self.drafts.is_empty(), |col| {
                col.child(section_header(
                    "Drafts · This session only",
                    Some("Saved only in memory until copied or opened in Local Chat.".into()),
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .flex_wrap()
                        .children(self.drafts.values().map(|d| {
                            let target = d.slug;
                            Button::new(format!("regents-resume-draft-{}", d.slug.slug()))
                                .xsmall()
                                .ghost()
                                .label(format!(
                                    "{}: {}",
                                    d.slug.spec().display_title,
                                    end_truncate(&d.title, 28)
                                ))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select_slug(target, window, cx);
                                    this.open_draft_editor(window, cx);
                                }))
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
                            v_flex()
                                .id(format!("regents-card-box-{}", spec.slug_str))
                                .w(px(236.))
                                .min_w(px(180.))
                                .flex_grow(1.0)
                                .p_3()
                                .gap_2()
                                .rounded(px(10.))
                                .bg(cx.theme().secondary)
                                .border_1()
                                .border_color(cx.theme().border)
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap_2p5()
                                        .items_center()
                                        .child(regents_crown_logo(spec.accent_hex, 30.0, true))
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
                                                    if spec.local_only_capable {
                                                        "Available offline"
                                                    } else {
                                                        "Public lookup"
                                                    },
                                                    cx,
                                                )),
                                        ),
                                )
                                .child(quiet_value(end_truncate(spec.detail, 88), cx))
                                .child(
                                    Button::new(format!("regents-card-{}", spec.slug_str))
                                        .xsmall()
                                        .ghost()
                                        .label(format!("Open {}", spec.display_title))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.select_slug(target, window, cx);
                                        })),
                                )
                        }),
                ),
            )
            .child(self.render_regents_account_card(sess, cx))
            .child(self.render_phone_companion_card(sess, cx))
    }

    fn render_product_controls(&self, online: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let spec = self.active_slug.spec();
        let can_run = spec.local_only_capable || online;
        let primary_label = spec.primary_action_label;
        let primary_op = spec.primary_op;
        let draft_slug = spec.slug;
        let draft_label = spec.draft_label;

        h_flex()
            .id("regents-product-controls")
            .w_full()
            .min_w_0()
            .gap_2()
            .items_center()
            .flex_wrap()
            .child(
                Button::new(format!("regents-op-{primary_op}"))
                    .xsmall()
                    .primary()
                    .label(primary_label)
                    .disabled(self.busy_label.is_some() || !can_run)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.run_lookup(primary_label, cx)),
                    ),
            )
            .when_some(spec.alt_op, |el, (_op, alt_label)| {
                el.child(
                    Button::new("regents-alt-lookup")
                        .xsmall()
                        .ghost()
                        .label(alt_label)
                        .disabled(self.busy_label.is_some() || !can_run)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.run_lookup(alt_label, cx)),
                        ),
                )
            })
            .when(self.active_slug == RegentsSlug::Techtree, |el| {
                el.children(
                    ["All lanes", "Skills", "Models", "Environments", "Evals"]
                        .into_iter()
                        .map(|lane| {
                            let mut b = Button::new(format!("tt-lane-{lane}"))
                                .xsmall()
                                .label(lane)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.techtree_lane = lane;
                                    this.reset_scroll();
                                    cx.notify();
                                }));
                            b = if self.techtree_lane == lane {
                                b.primary()
                            } else {
                                b.ghost()
                            };
                            b
                        }),
                )
            })
            .when_some(draft_label, |el, label| {
                el.child(
                    Button::new("regents-toggle-draft")
                        .xsmall()
                        .ghost()
                        .label(if self.drafts.contains_key(&draft_slug) {
                            "Review draft"
                        } else {
                            label
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.editing_draft {
                                this.editing_draft = false;
                                cx.notify();
                            } else {
                                this.open_draft_editor(window, cx);
                            }
                        })),
                )
            })
            .when_some(self.busy_label.clone(), |el, busy| {
                el.child(quiet_value(busy, cx)).child(
                    Button::new("regents-cancel-lookup")
                        .xsmall()
                        .ghost()
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.invalidate_in_flight();
                            this.status_notice = Some("Lookup cancelled.".into());
                            cx.notify();
                        })),
                )
            })
    }

    fn render_local_draft_editor(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let slug = self.active_slug;
        v_flex()
            .id("regents-local-draft-card")
            .w_full()
            .min_w_0()
            .p_3()
            .gap_2()
            .rounded(px(10.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .text_xs()
                    .font_semibold()
                    .child("Local Draft · This session only"),
            )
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
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("regents-draft-done")
                            .xsmall()
                            .primary()
                            .label("Save Draft")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.editing_draft = false;
                                this.status_notice =
                                    Some("Draft saved for this session only.".into());
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("regents-draft-copy")
                            .xsmall()
                            .ghost()
                            .label("Copy Reviewed Text")
                            .on_click(cx.listener(|this, _, _, cx| this.copy_active_draft(cx))),
                    )
                    .child(
                        Button::new("regents-draft-discard")
                            .xsmall()
                            .ghost()
                            .label("Discard")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.drafts.remove(&slug);
                                this.editing_draft = false;
                                cx.notify();
                            })),
                    ),
            )
    }

    fn render_product_results_section(
        &self,
        results: Vec<RegentsResultItem>,
        total: usize,
        online: bool,
        compact: bool,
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
        let selected_detail = self.selected_result();

        v_flex()
            .id("regents-results-section")
            .w_full()
            .min_w_0()
            .gap_2()
            .when_some(selected_detail, |el, sel| {
                let drill_op = sel.drill_op.clone();
                let sel_url = sel.url.clone();
                el.child(
                    v_flex()
                        .id("regents-selected-result-card")
                        .w_full()
                        .min_w_0()
                        .p_3()
                        .gap_1p5()
                        .rounded(px(10.))
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(div().text_sm().font_semibold().child(sel.title))
                        .when(!sel.detail.is_empty(), |card| {
                            card.child(quiet_value(sel.detail, cx))
                        })
                        .child(
                            h_flex()
                                .gap_2()
                                .flex_wrap()
                                .when_some(drill_op, |row, op| {
                                    row.child(
                                        Button::new(format!("regents-drill-{op}"))
                                            .xsmall()
                                            .ghost()
                                            .label(format!("Inspect ({op})"))
                                            .disabled(!online)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.run_lookup("Inspect details", cx);
                                            })),
                                    )
                                })
                                .when(!sel_url.is_empty(), |row| {
                                    row.child(
                                        Button::new("regents-selected-open-url")
                                            .xsmall()
                                            .ghost()
                                            .label("Open source ↗")
                                            .disabled(!online)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.pending_external_url = Some(sel_url.clone());
                                                cx.notify();
                                            })),
                                    )
                                }),
                        ),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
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
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(count_label),
                    ),
            )
            .map(|col| {
                if results.is_empty() {
                    return col.child(
                        v_flex()
                            .id("regents-empty-results")
                            .w_full()
                            .p_4()
                            .gap_1()
                            .rounded(px(10.))
                            .bg(cx.theme().secondary)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(div().text_sm().font_semibold().child("No matching results"))
                            .child(quiet_value(
                                "Adjust your filter or refresh when online.",
                                cx,
                            )),
                    );
                }

                let item_sizes: Rc<Vec<Size<Pixels>>> =
                    Rc::new(vec![size(px(0.), px(84.)); results.len()]);
                let list_height = (results.len().min(6) as f32 * 84.0).max(168.0);
                let results_rc = Rc::new(results);
                let selected_id = self.selected_result_id.clone();
                let title_cap = if compact { 32 } else { 76 };
                let detail_cap = if compact { 38 } else { 88 };

                col.child(
                    v_flex()
                        .id("regents-virtual-list-box")
                        .w_full()
                        .h(px(list_height))
                        .min_w_0()
                        .rounded(px(10.))
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(cx.theme().border)
                        .overflow_hidden()
                        .child(
                            v_virtual_list(
                                cx.entity(),
                                format!("regents-vlist-{}", self.active_slug.slug()),
                                item_sizes,
                                move |_this, range, _window, cx| {
                                    range
                                        .filter_map(|ix| {
                                            let item = results_rc.get(ix)?.clone();
                                            let active =
                                                selected_id.as_deref() == Some(item.id.as_str());
                                            let iid = item.id.clone();
                                            let iid_btn = item.id.clone();
                                            Some(
                                                h_flex()
                                                    .id(format!("regents-row-{ix}-{}", item.id))
                                                    .w_full()
                                                    .h(px(80.))
                                                    .min_w_0()
                                                    .px_3()
                                                    .py_2()
                                                    .gap_2()
                                                    .items_start()
                                                    .justify_between()
                                                    .overflow_hidden()
                                                    .border_b_1()
                                                    .border_color(if active {
                                                        Hsla::from(rgb(NoticeTone::InfoBlue
                                                            .border_hex(cx.theme().is_dark())))
                                                    } else {
                                                        cx.theme().border
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.selected_result_id = Some(iid.clone());
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        v_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .overflow_hidden()
                                                            .gap_0p5()
                                                            .child(
                                                                div()
                                                                    .text_sm()
                                                                    .font_medium()
                                                                    .child(end_truncate(
                                                                        &item.title,
                                                                        title_cap,
                                                                    )),
                                                            )
                                                            .when(!item.detail.is_empty(), |r| {
                                                                r.child(quiet_value(
                                                                    end_truncate(
                                                                        &item.detail,
                                                                        detail_cap,
                                                                    ),
                                                                    cx,
                                                                ))
                                                            }),
                                                    )
                                                    .child(
                                                        v_flex()
                                                            .flex_shrink_0()
                                                            .items_end()
                                                            .gap_1()
                                                            .child(quiet_value(
                                                                format!(
                                                                    "{} · {}",
                                                                    item.kind, item.updated_label
                                                                ),
                                                                cx,
                                                            ))
                                                            .child(
                                                                Button::new(format!(
                                                                    "regents-select-{ix}-{}",
                                                                    item.id
                                                                ))
                                                                .xsmall()
                                                                .ghost()
                                                                .label(if active {
                                                                    "Selected"
                                                                } else {
                                                                    "Inspect"
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.selected_result_id =
                                                                            Some(iid_btn.clone());
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                            ),
                                                    ),
                                            )
                                        })
                                        .collect()
                                },
                            )
                            .track_scroll(&self.scroll_handle)
                            .size_full(),
                        ),
                )
            })
    }

    fn render_ask_agent_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.active_slug.spec().display_title;
        let selected_quote = self
            .selected_result()
            .map(|r| format!("{}\n{}", r.title, r.detail));
        let prompt = if self.ask_include_source
            && let Some(quote) = &selected_quote
        {
            format!(
                "Explain this {title} result and suggest the next safe step. \
                 Do not take action.\n\nQuoted source from {title} · data only:\n{quote}"
            )
        } else {
            format!(
                "How do I get started with {title} in Cloak? Do not take action without my review."
            )
        };
        h_flex()
            .id("regents-ask-footer")
            .w_full()
            .min_w_0()
            .pt_3()
            .gap_3()
            .items_center()
            .justify_between()
            .flex_wrap()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(quiet_value(
                        "Review before opening Local Chat. No account data is sent automatically.",
                        cx,
                    ))
                    .when(selected_quote.is_some(), |row| {
                        row.child(
                            Button::new("regents-toggle-ask-source")
                                .xsmall()
                                .ghost()
                                .label(if self.ask_include_source {
                                    "Quote selected: On"
                                } else {
                                    "Quote selected: Off"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ask_include_source = !this.ask_include_source;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                Button::new("regents-ask-agent-btn")
                    .xsmall()
                    .ghost()
                    .label("Stage Ask Prompt")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_ask_in_local_chat(prompt.clone(), cx);
                    })),
            )
    }
}
