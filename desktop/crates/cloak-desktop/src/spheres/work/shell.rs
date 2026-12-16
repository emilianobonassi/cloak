//! Single reusable schema-driven `WorkWorkbenchShell` rendering all 12 Local Work tabs,
//! Action-Graph readiness strip, inline live search/filter, native `v_virtual_list` (ZERO
//! `"Show N more"` / pagination footers!), `ApprovalBindingV3` proposal drawer, and dev-only
//! `/break-ui` stress toggle.

use super::schema::{
    ActionBlocker, BlockerSeverity, ReadinessActionKind, WORK_TAB_SPECS, WorkCategory, WorkItemRow,
    WorkProposalDrawer, platform_honesty_notice,
};
use super::state::WorkWorkbenchView;
use crate::state::AppSession;
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, end_truncate, human_plural, middle_truncate, notice_banner,
    page_header, quiet_value, row_divider, settings_group, settings_row,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::Input,
    v_flex, v_virtual_list,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

impl Render for WorkWorkbenchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        self.sync_session_posture(&sess);
        self.ensure_mounted(window, cx);
        self.sync_deep_link(cx);
        let spec = self.active_tab.spec();
        let caps = self.service.platform_capabilities();
        let blockers = self.active_blockers(&sess);
        let filtered = self.filtered_rows();
        let total_rows = self.total_tab_row_count();
        let honesty_banner = platform_honesty_notice(self.active_tab, caps);
        let show_break_ui = cfg!(any(debug_assertions, feature = "fixture-pilot"));
        let compact = window.viewport_size().width < px(960.);

        let main_pane = v_flex()
            .id("work-main-pane")
            .flex_1()
            .min_w_0()
            .h_full()
            .when(compact, |el| el.p_2p5().gap_2())
            .when(!compact, |el| el.p_4().gap_3())
            .overflow_y_scroll()
            .when(compact, |col| col.child(self.render_compact_tab_bar(cx)))
            .child(page_header(
                spec.label,
                Some(spec.subtitle.into()),
                Some(
                    h_flex()
                        .min_w_0()
                        .max_w_full()
                        .gap_1p5()
                        .items_center()
                        .flex_wrap()
                        .child(
                            Button::new("work-refresh-btn")
                                .xsmall()
                                .ghost()
                                .label(if self.refresh_busy {
                                    "Refreshing..."
                                } else {
                                    "Refresh"
                                })
                                .disabled(
                                    self.refresh_busy
                                        || (spec.requires_private_cloud_online
                                            && !self.is_network_allowed(&sess)),
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.trigger_refresh(cx))),
                        )
                        .when(show_break_ui, |row| row.child(self.render_break_ui_bar(cx)))
                        .into_any_element(),
                ),
                cx,
            ))
            .when_some(honesty_banner, |el, (title, body)| {
                el.child(notice_banner(
                    NoticeTone::Neutral,
                    title,
                    Some(body.into()),
                    cx,
                ))
            })
            .when_some(blockers.first().cloned(), |el, primary| {
                let remaining = blockers.len().saturating_sub(1);
                el.child(self.render_action_graph_strip(&primary, remaining, &sess, cx))
            })
            .when_some(self.error_notice.clone(), |el, err| {
                el.child(notice_banner(NoticeTone::ErrorRed, err, None, cx))
            })
            .when_some(self.status_notice.clone(), |el, msg| {
                el.child(notice_banner(NoticeTone::InfoBlue, msg, None, cx))
            })
            .child(self.render_filter_bar(filtered.len(), total_rows, cx))
            .child(if compact {
                v_flex()
                    .id("work-split-body-stacked")
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .child(
                        div()
                            .w_full()
                            .h(px(280.))
                            .min_w_0()
                            .child(self.render_virtualized_list(filtered, compact, cx)),
                    )
                    .when_some(self.proposal_drawer.clone(), |col, drawer| {
                        col.child(self.render_proposal_drawer(&drawer, &sess, cx))
                    })
                    .when_some(self.selected_row(), |col, row| {
                        col.child(self.render_selected_row_detail(&row, cx))
                    })
                    .child(self.render_domain_panel(&sess, cx))
                    .into_any_element()
            } else {
                h_flex()
                    .id("work-split-body")
                    .flex_1()
                    .min_h(px(320.))
                    .min_w_0()
                    .gap_3()
                    .overflow_hidden()
                    .child(self.render_virtualized_list(filtered, compact, cx))
                    .child(
                        v_flex()
                            .id("work-detail-column")
                            .w(px(320.))
                            .min_w(px(240.))
                            .h_full()
                            .gap_3()
                            .overflow_y_scroll()
                            .when_some(self.proposal_drawer.clone(), |col, drawer| {
                                col.child(self.render_proposal_drawer(&drawer, &sess, cx))
                            })
                            .when_some(self.selected_row(), |col, row| {
                                col.child(self.render_selected_row_detail(&row, cx))
                            })
                            .child(self.render_domain_panel(&sess, cx)),
                    )
                    .into_any_element()
            })
            .child(quiet_value(
                format!(
                    "MCP domain: {} · Tools: {}",
                    spec.mcp_domain,
                    if spec.mcp_tools.is_empty() {
                        "overview read-only".to_owned()
                    } else {
                        spec.mcp_tools.join(", ")
                    }
                ),
                cx,
            ));

        h_flex()
            .id("work-workbench-shell")
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .when(!compact, |row| row.child(self.render_tab_rail(cx)))
            .child(main_pane)
    }
}

impl WorkWorkbenchView {
    fn render_compact_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("work-compact-tabs")
            .w_full()
            .min_w_0()
            .gap_1()
            .flex_wrap()
            .children(WORK_TAB_SPECS.iter().map(|spec| {
                let tab = spec.id;
                let mut btn = Button::new(format!("work-ctab-{}", spec.slug))
                    .xsmall()
                    .label(spec.label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_tab(tab, window, cx);
                    }));
                btn = if self.active_tab == tab {
                    btn.primary()
                } else {
                    btn.ghost()
                };
                btn
            }))
    }

    fn render_tab_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("work-tab-rail")
            .w(px(184.))
            .flex_shrink_0()
            .h_full()
            .p_2p5()
            .gap_1()
            .border_r_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .overflow_y_scroll()
            .children(WorkCategory::ALL.iter().copied().map(|cat| {
                let tabs: Vec<_> = WORK_TAB_SPECS
                    .iter()
                    .filter(|s| s.category == cat)
                    .collect();
                v_flex()
                    .w_full()
                    .gap_0p5()
                    .pb_2()
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(cat.label()),
                    )
                    .children(tabs.into_iter().map(|spec| {
                        let tab = spec.id;
                        let pending = self.pending_reconcile_count(tab);
                        let label = if pending > 0 {
                            format!("{} ({pending})", spec.label)
                        } else {
                            spec.label.to_owned()
                        };
                        let mut btn = Button::new(format!("work-tab-{}", spec.slug))
                            .xsmall()
                            .w_full()
                            .label(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_tab(tab, window, cx);
                            }));
                        btn = if self.active_tab == tab {
                            btn.primary()
                        } else {
                            btn.ghost()
                        };
                        btn
                    }))
            }))
    }

    fn render_break_ui_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("work-break-ui-toggle")
            .max_w_full()
            .flex_wrap()
            .gap_0p5()
            .p_0p5()
            .rounded(px(8.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().border)
            .children(BreakUiMode::ALL.iter().copied().map(|mode| {
                let mut btn = Button::new(format!("work-{}", mode.id()))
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

    fn render_action_graph_strip(
        &self,
        blocker: &ActionBlocker,
        remaining: usize,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let prefix = match blocker.severity {
            BlockerSeverity::Blocking => "Action needed",
            BlockerSeverity::Advisory => "Readiness",
        };
        let title = if remaining > 0 {
            format!("{prefix} · {} (+{} more)", blocker.title, remaining)
        } else {
            format!("{prefix} · {}", blocker.title)
        };
        let cta_kind = blocker.cta_kind;
        let cta_disabled = match cta_kind {
            ReadinessActionKind::ClearCollision | ReadinessActionKind::ReconcileAll => sess.locked,
            _ => false,
        };
        h_flex()
            .id("work-action-graph-strip")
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
            .border_color(rgb(blocker.tone.border_hex(cx.theme().is_dark())))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(div().text_xs().font_semibold().child(title))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(blocker.detail.clone()),
                    ),
            )
            .when_some(blocker.cta_label, |el, label| {
                el.child(
                    Button::new(format!("work-readiness-cta-{}", blocker.code))
                        .xsmall()
                        .primary()
                        .label(label)
                        .disabled(cta_disabled)
                        .on_click(cx.listener(move |this, _, window, cx| match cta_kind {
                            ReadinessActionKind::OpenSettings => {
                                this.open_global_settings(window, cx);
                            }
                            ReadinessActionKind::ReconcileAll => {
                                this.batch_reconcile_active_tab(cx);
                            }
                            ReadinessActionKind::ClearCollision => {
                                if !this.session.read(cx).locked {
                                    this.visa_active_tempo_tasks.clear();
                                    this.status_notice =
                                        Some("Cleared Tempo (4217) collision lock.".into());
                                    cx.notify();
                                }
                            }
                            ReadinessActionKind::ReviewProposal => {
                                if this.proposal_drawer.is_none()
                                    && let Some(row) = this.selected_row()
                                {
                                    this.open_proposal_for_row(&row, cx);
                                } else {
                                    this.status_notice = Some(
                                        "ApprovalBindingV3 proposal drawer is ready for review."
                                            .into(),
                                    );
                                    cx.notify();
                                }
                            }
                            ReadinessActionKind::None => {}
                        })),
                )
            })
    }

    fn render_filter_bar(
        &self,
        shown: usize,
        total: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let spec = self.active_tab.spec();
        let count_text = if shown == total {
            human_plural(total, spec.item_nouns.0, spec.item_nouns.1)
        } else {
            format!(
                "{shown} of {}",
                human_plural(total, spec.item_nouns.0, spec.item_nouns.1)
            )
        };

        h_flex()
            .id("work-filter-bar")
            .w_full()
            .min_w_0()
            .gap_2()
            .items_center()
            .flex_wrap()
            .when_some(self.search_input.as_ref(), |el, input| {
                el.child(
                    Input::new(input)
                        .id("work-inline-search")
                        .flex_1()
                        .min_w(px(140.))
                        .max_w(px(280.)),
                )
            })
            .children(spec.facets.iter().map(|&facet| {
                let facet_owned = facet.to_owned();
                let mut btn = Button::new(format!("work-facet-{}-{facet}", spec.slug))
                    .xsmall()
                    .label(facet)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_facet = facet_owned.clone();
                        this.reset_scroll();
                        cx.notify();
                    }));
                btn = if self.active_facet == facet {
                    btn.primary()
                } else {
                    btn.ghost()
                };
                btn
            }))
            .child(
                div()
                    .ml_auto()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(count_text),
            )
    }

    /// Native virtualized scroll list via `v_virtual_list` (ZERO pagination footers).
    fn render_virtualized_list(
        &self,
        rows: Vec<WorkItemRow>,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if rows.is_empty() {
            let has_filter = !self.filter_query.trim().is_empty() || self.active_facet != "All";
            let hint = self.active_tab.spec().filter_hint;
            return v_flex()
                .id("work-empty-list")
                .flex_1()
                .min_w_0()
                .h_full()
                .p_4()
                .gap_2()
                .rounded(px(10.))
                .bg(cx.theme().secondary)
                .border_1()
                .border_color(cx.theme().border)
                .child(div().text_sm().font_semibold().child(if has_filter {
                    "No matching records"
                } else {
                    "No items yet"
                }))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(if has_filter {
                            format!("Try clearing filters ({hint})")
                        } else {
                            "Switch BreakUI mode or refresh when online to load records.".into()
                        }),
                )
                .when(has_filter, |el| {
                    el.child(
                        Button::new("work-clear-filters")
                            .xsmall()
                            .ghost()
                            .label("Clear filters")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.filter_query.clear();
                                this.active_facet = "All".into();
                                this.reset_scroll();
                                if let Some(inp) = &this.search_input {
                                    inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                                }
                                cx.notify();
                            })),
                    )
                })
                .into_any_element();
        }

        let item_sizes: Rc<Vec<Size<Pixels>>> = Rc::new(vec![size(px(0.), px(88.)); rows.len()]);
        let rows_rc = Rc::new(rows);
        let selected_id = self.selected_item_id.clone();
        let title_cap = if compact { 32 } else { 72 };
        let sub_cap = if compact { 38 } else { 84 };
        let id_cap = if compact { 18 } else { 32 };

        v_flex()
            .id("work-virtual-list-shell")
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded(px(10.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().border)
            .overflow_hidden()
            .child(
                v_virtual_list(
                    cx.entity(),
                    format!("work-vlist-{}", self.active_tab.slug()),
                    item_sizes,
                    move |_this, range, _window, cx| {
                        range
                            .filter_map(|ix| {
                                let row = rows_rc.get(ix)?.clone();
                                let is_selected = selected_id.as_deref() == Some(row.id.as_str());
                                let row_id = row.id.clone();
                                let row_id_btn = row.id.clone();
                                let row_for_review = row.clone();
                                let value_text = row.formatted_value();
                                let border_col: Hsla = if is_selected {
                                    rgb(NoticeTone::InfoBlue.border_hex(cx.theme().is_dark()))
                                        .into()
                                } else {
                                    cx.theme().border
                                };
                                Some(
                                    h_flex()
                                        .id(format!("work-row-{ix}-{}", row.id))
                                        .w_full()
                                        .h(px(84.))
                                        .min_w_0()
                                        .px_3()
                                        .py_2()
                                        .gap_2()
                                        .items_start()
                                        .justify_between()
                                        .overflow_hidden()
                                        .border_b_1()
                                        .border_color(border_col)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.selected_item_id = Some(row_id.clone());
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
                                                        .text_color(cx.theme().foreground)
                                                        .child(end_truncate(&row.title, title_cap)),
                                                )
                                                .when(!row.subtitle.is_empty(), |col| {
                                                    col.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child(end_truncate(&row.subtitle, sub_cap)),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(format!(
                                                            "{} · {}",
                                                            middle_truncate(&row.identifier, id_cap),
                                                            row.status_label
                                                        )),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_shrink_0()
                                                .items_end()
                                                .gap_1()
                                                .when_some(value_text, |col, val| {
                                                    col.child(
                                                        div()
                                                            .text_xs()
                                                            .font_semibold()
                                                            .text_color(cx.theme().foreground)
                                                            .child(val),
                                                    )
                                                })
                                                .child(
                                                    h_flex()
                                                        .gap_1()
                                                        .child(
                                                            Button::new(format!(
                                                                "work-select-{ix}-{}",
                                                                row.id
                                                            ))
                                                            .xsmall()
                                                            .ghost()
                                                            .label(if is_selected { "Selected" } else { "Inspect" })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.selected_item_id =
                                                                        Some(row_id_btn.clone());
                                                                    cx.notify();
                                                                },
                                                            )),
                                                        )
                                                        .when(row.proposal_operation_id.is_some(), |r| {
                                                            r.child(
                                                                Button::new(format!(
                                                                    "work-review-{ix}-{}",
                                                                    row_for_review.id
                                                                ))
                                                                .xsmall()
                                                                .ghost()
                                                                .label("Review…")
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.selected_item_id =
                                                                            Some(row_for_review.id.clone());
                                                                        this.open_proposal_for_row(
                                                                            &row_for_review,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                ),
                                        ),
                                )
                            })
                            .collect()
                    },
                )
                .track_scroll(&self.scroll_handle)
                .size_full(),
            )
            .into_any_element()
    }

    fn render_selected_row_detail(
        &self,
        row: &WorkItemRow,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let row_for_draft = row.clone();
        let row_for_review = row.clone();
        settings_group("work-selected-detail", cx)
            .child(settings_row(
                row.title.clone(),
                Some(row.identifier.clone().into()),
                quiet_value(row.status_label.clone(), cx),
                cx,
            ))
            .children(row.detail_notes.iter().flat_map(|(k, v)| {
                [
                    row_divider(cx).into_any_element(),
                    settings_row(k.clone(), None, quiet_value(end_truncate(v, 48), cx), cx)
                        .into_any_element(),
                ]
            }))
            .child(row_divider(cx))
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .flex_wrap()
                    .when(row.supports_isolated_draft, |el| {
                        el.child(
                            Button::new("detail-isolated-draft")
                                .xsmall()
                                .primary()
                                .label("Stage Isolated Draft")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.launch_isolated_taskmarket_draft(&row_for_draft, cx);
                                })),
                        )
                    })
                    .when(row.proposal_operation_id.is_some(), |el| {
                        el.child(
                            Button::new("detail-open-proposal")
                                .xsmall()
                                .ghost()
                                .label("Open ApprovalBindingV3 Review")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_proposal_for_row(&row_for_review, cx);
                                })),
                        )
                    }),
            )
    }

    fn render_proposal_drawer(
        &self,
        drawer: &WorkProposalDrawer,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let block_reason = self.proposal_block_reason(drawer, sess);
        let can_approve = block_reason.is_none();

        v_flex()
            .id("work-proposal-drawer")
            .w_full()
            .min_w_0()
            .p_3()
            .gap_2()
            .rounded(px(10.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(rgb(NoticeTone::InfoBlue.border_hex(cx.theme().is_dark())))
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(div().text_xs().font_semibold().child(drawer.title.clone()))
                    .child(
                        Button::new("work-proposal-close")
                            .xsmall()
                            .ghost()
                            .label("Close")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.proposal_drawer = None;
                                cx.notify();
                            })),
                    ),
            )
            .when_some(drawer.stale_reason.clone(), |el, reason| {
                el.child(notice_banner(NoticeTone::SecurityOrange, reason, None, cx))
            })
            .when_some(drawer.outcome_status.clone(), |el, outcome| {
                el.child(notice_banner(NoticeTone::InfoBlue, outcome, None, cx))
            })
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .child(quiet_value(
                        format!(
                            "Proposal {} · {}",
                            middle_truncate(&drawer.proposal_id, 28),
                            end_truncate(&drawer.summary, 64)
                        ),
                        cx,
                    ))
                    .child(quiet_value(
                        format!(
                            "Operation: {} · Epoch {} · Gen {} · Rev {}",
                            drawer.operation_id,
                            drawer.bound_policy_epoch,
                            drawer.bound_service_generation,
                            drawer.bound_revision
                        ),
                        cx,
                    ))
                    .child(quiet_value(
                        format!(
                            "Effect: {}",
                            middle_truncate(&drawer.effect_digest_sha256, 36)
                        ),
                        cx,
                    ))
                    .child(quiet_value(
                        format!("Posture: {}", middle_truncate(&drawer.posture_hash, 36)),
                        cx,
                    )),
            )
            .children(drawer.clear_sign_lines.iter().map(|(k, v)| {
                h_flex()
                    .w_full()
                    .min_w_0()
                    .justify_between()
                    .gap_2()
                    .child(quiet_value(k.clone(), cx))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child(end_truncate(v, 44)),
                    )
            }))
            .child(
                Checkbox::new("work-proposal-ack")
                    .checked(drawer.ack_checked)
                    .label(drawer.required_ack_text.clone())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        if let Some(d) = this.proposal_drawer.as_mut() {
                            d.ack_checked = *checked;
                            cx.notify();
                        }
                    })),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("work-proposal-decline")
                            .xsmall()
                            .ghost()
                            .label("Decline")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.proposal_drawer = None;
                                this.status_notice =
                                    Some("Proposal declined safely with zero effect.".into());
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("work-proposal-approve")
                            .xsmall()
                            .primary()
                            .label("Stage Preview (V3)")
                            .disabled(!can_approve)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.approve_staged_proposal(cx);
                            })),
                    ),
            )
    }
}
