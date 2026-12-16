//! Single reusable schema-driven `WorkWorkbenchShell` rendering all 12 Local Work tabs,
//! compact single-line horizontal tab strip on narrow/short (`520x640`) viewports so row 0
//! stays above the fold, Action-Graph readiness strip, inline live search/filter, native
//! `v_virtual_list` (ZERO pagination footers), and `ApprovalBindingV3` proposal drawer.

use super::schema::{
    ActionBlocker, BlockerSeverity, ReadinessActionKind, WORK_TAB_SPECS, WorkCategory, WorkItemRow,
    WorkProposalDrawer, WorkTabId, platform_honesty_notice,
};
use super::state::{TaskDetailIntent, WorkWorkbenchView};
use crate::state::AppSession;
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, act_btn, adaptive_row, break_ui_toolbar, btn, choice_btn,
    compact_scroll_tabs, dev_preview_banner, empty_state_card, end_truncate, grouped_rows,
    human_plural, kv_row, middle_truncate, modal_frame, notice_banner, page_header, pick,
    quiet_value, selectable_vlist_row, sidebar_rail, virtual_list_frame, vlist_flex_frame,
    wrap_bar,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, checkbox::Checkbox, h_flex, input::Input, v_flex, v_virtual_list,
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
        let blockers = self.active_blockers(&sess);
        let filtered = self.filtered_rows();
        let total_rows = self.total_tab_row_count();
        let honesty_banner =
            platform_honesty_notice(self.active_tab, self.service.platform_capabilities());
        let show_break_ui = cfg!(any(debug_assertions, feature = "fixture-pilot"));
        let vp = window.viewport_size();
        let (compact, short) = (vp.width < px(960.), vp.height < px(700.));

        let header_actions = h_flex()
            .id("work-header-actions")
            .min_w_0()
            .max_w_full()
            .gap_1()
            .items_center()
            .when(compact, |r| r.overflow_x_scroll())
            .when(!compact, |r| r.flex_wrap())
            .child(div().flex_shrink_0().child(btn(
                "work-refresh-btn",
                pick(self.refresh_busy, "Refreshing...", "Refresh"),
                Btn::Ghost,
                self.refresh_busy
                    || (spec.requires_private_cloud_online && !self.is_network_allowed(&sess)),
                cx.listener(|this, _, _, cx| this.trigger_refresh(cx)),
            )))
            .when(show_break_ui, |row| {
                row.child(div().flex_shrink_0().child(break_ui_toolbar(
                    "work",
                    self.break_ui_mode,
                    cx.listener(|this, mode: &BreakUiMode, _, cx| {
                        this.set_break_ui_mode(*mode, cx)
                    }),
                    cx,
                )))
            })
            .into_any_element();

        let main_pane = v_flex()
            .id("work-main-pane")
            .flex_1()
            .min_w_0()
            .h_full()
            .when(compact, |el| el.p_2().gap_1p5())
            .when(!compact, |el| el.p_4().gap_3())
            .overflow_y_scroll()
            .when(compact, |col| col.child(self.render_compact_tab_bar(cx)))
            .child(page_header(
                spec.label,
                (!short).then(|| spec.subtitle.into()),
                Some(header_actions),
                cx,
            ))
            .when(self.break_ui_mode != BreakUiMode::Normal, |el| {
                el.child(if short {
                    notice_banner(
                        NoticeTone::InfoBlue,
                        format!("BreakUI Preview ({})", self.break_ui_mode.label()),
                        None,
                        cx,
                    )
                } else {
                    dev_preview_banner(
                        self.break_ui_mode,
                        "Showing synthetic preview rows — switch to Live for real workspace state.",
                        cx,
                    )
                })
            })
            .when_some(honesty_banner, |el, (title, body)| {
                el.child(notice_banner(
                    NoticeTone::Neutral,
                    title,
                    (!short).then(|| body.into()),
                    cx,
                ))
            })
            .when_some(blockers.first().cloned(), |el, primary| {
                el.child(self.render_action_graph_strip(
                    &primary,
                    blockers.len().saturating_sub(1),
                    short,
                    &sess,
                    cx,
                ))
            })
            .when_some(self.error_notice.clone(), |el, err| {
                el.child(notice_banner(NoticeTone::ErrorRed, err, None, cx))
            })
            .when_some(self.status_notice.clone(), |el, msg| {
                el.child(notice_banner(NoticeTone::InfoBlue, msg, None, cx))
            })
            .child(self.render_filter_bar(filtered.len(), total_rows, compact, &sess, cx))
            .child(if compact {
                v_flex()
                    .id("work-split-body-stacked")
                    .w_full()
                    .min_w_0()
                    .gap_2p5()
                    .child(self.render_virtualized_list(filtered, compact, 260.0, cx))
                    .when_some(self.proposal_drawer.clone(), |c, d| {
                        c.child(self.render_proposal_drawer(&d, &sess, cx))
                    })
                    .when_some(self.selected_row(), |c, r| {
                        c.child(self.render_selected_row_detail(&r, cx))
                    })
                    .child(self.render_domain_panel(&sess, cx))
                    .into_any_element()
            } else if filtered.is_empty() {
                v_flex()
                    .id("work-split-body")
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .when_some(self.proposal_drawer.clone(), |c, d| {
                        c.child(self.render_proposal_drawer(&d, &sess, cx))
                    })
                    .when_some(self.selected_row(), |c, r| {
                        c.child(self.render_selected_row_detail(&r, cx))
                    })
                    .when(self.active_tab == WorkTabId::Taskmarket, |c| {
                        c.child(self.render_virtualized_list(Vec::new(), compact, 0.0, cx))
                    })
                    .child(self.render_domain_panel(&sess, cx))
                    .when(self.active_tab != WorkTabId::Taskmarket, |c| {
                        c.child(self.render_virtualized_list(Vec::new(), compact, 0.0, cx))
                    })
                    .into_any_element()
            } else {
                h_flex()
                    .id("work-split-body")
                    .flex_1()
                    .min_h(px(320.))
                    .min_w_0()
                    .gap_3()
                    .overflow_hidden()
                    .child(self.render_virtualized_list(filtered, compact, 0.0, cx))
                    .child(
                        v_flex()
                            .id("work-detail-column")
                            .flex_1()
                            .min_w(px(340.))
                            .max_w(px(520.))
                            .h_full()
                            .gap_3()
                            .overflow_y_scroll()
                            .when_some(self.proposal_drawer.clone(), |c, d| {
                                c.child(self.render_proposal_drawer(&d, &sess, cx))
                            })
                            .when_some(self.selected_row(), |c, r| {
                                c.child(self.render_selected_row_detail(&r, cx))
                            })
                            .child(self.render_domain_panel(&sess, cx)),
                    )
                    .into_any_element()
            })
            .child(quiet_value(
                format!(
                    "MCP domain: {} · Tools: {}",
                    spec.mcp_domain,
                    if spec.mcp_tools_csv.is_empty() {
                        "overview read-only"
                    } else {
                        spec.mcp_tools_csv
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
        let items: Vec<(WorkTabId, &'static str)> =
            WORK_TAB_SPECS.iter().map(|s| (s.id, s.label)).collect();
        let weak = cx.weak_entity();
        compact_scroll_tabs(
            "work-compact-tabs",
            "work-ctab",
            &items,
            self.active_tab,
            move |tab, w, cx| {
                let _ = weak.update(cx, |this, cx| this.select_tab(tab, w, cx));
            },
        )
    }

    fn render_tab_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        sidebar_rail("work-tab-rail", 184.0, cx).p_2p5().children(
            WorkCategory::ALL.iter().copied().map(|cat| {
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
                    .children(
                        WORK_TAB_SPECS
                            .iter()
                            .filter(|s| s.category == cat)
                            .map(|spec| {
                                let (tab, pending) =
                                    (spec.id, self.pending_reconcile_count(spec.id));
                                let label = if pending > 0 {
                                    format!("{} ({pending})", spec.label)
                                } else {
                                    spec.label.into()
                                };
                                choice_btn(
                                    format!("work-tab-{}", spec.slug),
                                    label,
                                    self.active_tab == tab,
                                    cx.listener(move |this, _, window, cx| {
                                        this.select_tab(tab, window, cx)
                                    }),
                                )
                                .w_full()
                            }),
                    )
            }),
        )
    }

    fn render_action_graph_strip(
        &self,
        blocker: &ActionBlocker,
        remaining: usize,
        short: bool,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let prefix = pick(
            blocker.severity == BlockerSeverity::Blocking,
            "Action needed",
            "Readiness",
        );
        let title = if remaining > 0 {
            format!("{prefix} · {} (+{remaining} more)", blocker.title)
        } else {
            format!("{prefix} · {}", blocker.title)
        };
        let cta_kind = blocker.cta_kind;
        let cta_disabled = matches!(
            cta_kind,
            ReadinessActionKind::ClearCollision | ReadinessActionKind::ReconcileAll
        ) && sess.locked;

        wrap_bar()
            .id("work-action-graph-strip")
            .px_3()
            .py_1p5()
            .justify_between()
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
                    .when(!short, |c| c.child(quiet_value(blocker.detail.clone(), cx))),
            )
            .when_some(blocker.cta_label, |el, label| {
                el.child(btn(
                    format!("work-readiness-cta-{}", blocker.code),
                    label,
                    Btn::Primary,
                    cta_disabled,
                    cx.listener(move |this, _, window, cx| match cta_kind {
                        ReadinessActionKind::OpenSettings => this.open_global_settings(window, cx),
                        ReadinessActionKind::ReconcileAll => this.batch_reconcile_active_tab(cx),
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
                                    "ApprovalBindingV3 proposal drawer is ready for review.".into(),
                                );
                                cx.notify();
                            }
                        }
                        ReadinessActionKind::None => {}
                    }),
                ))
            })
    }

    fn render_filter_bar(
        &self,
        shown: usize,
        total: usize,
        compact: bool,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let spec = self.active_tab.spec();
        let is_tm = self.active_tab == WorkTabId::Taskmarket;
        let online = self.is_network_allowed(sess);
        let count_text = if shown == total {
            human_plural(total, spec.item_nouns.0, spec.item_nouns.1)
        } else {
            format!(
                "{shown} of {}",
                human_plural(total, spec.item_nouns.0, spec.item_nouns.1)
            )
        };
        let facets = h_flex()
            .id("work-facet-strip")
            .min_w_0()
            .gap_1()
            .when(compact, |row| row.w_full().overflow_x_scroll())
            .when(!compact, |row| row.flex_wrap())
            .children(spec.facets_pipe.split('|').map(|facet| {
                let f_owned = facet.to_owned();
                div().flex_shrink_0().child(choice_btn(
                    format!("work-facet-{}-{facet}", spec.slug),
                    facet,
                    self.active_facet == facet,
                    cx.listener(move |this, _, _, cx| {
                        this.active_facet = f_owned.clone();
                        this.reset_scroll();
                        cx.notify();
                    }),
                ))
            }));
        wrap_bar()
            .id("work-filter-bar")
            .gap_1p5()
            .when_some(self.search_input.as_ref(), |el, input| {
                el.child(
                    Input::new(input)
                        .id("work-inline-search")
                        .flex_1()
                        .min_w(px(100.))
                        .max_w(px(260.)),
                )
            })
            .when(is_tm, |row| {
                row.child(btn(
                    "tm-search-submit-btn",
                    pick(self.refresh_busy, "Loading…", "Search"),
                    Btn::Primary,
                    self.refresh_busy || !online || sess.locked,
                    cx.listener(|this, _, _, cx| this.submit_taskmarket_search(cx)),
                ))
                .child(choice_btn(
                    "tm-link-tor-toggle",
                    pick(self.taskmarket_via_tor, "Tor: On", "Tor: Direct"),
                    self.taskmarket_via_tor,
                    cx.listener(|this, _, _, cx| {
                        this.taskmarket_via_tor = !this.taskmarket_via_tor;
                        cx.notify();
                    }),
                ))
            })
            .child(facets)
            .child(div().flex_shrink_0().child(quiet_value(count_text, cx)))
    }

    fn render_virtualized_list(
        &self,
        rows: Vec<WorkItemRow>,
        compact: bool,
        fixed_height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if rows.is_empty() {
            let has_filter = !self.filter_query.trim().is_empty() || self.active_facet != "All";
            let spec = self.active_tab.spec();
            let body = if has_filter {
                format!("Try clearing filters ({}).", spec.filter_hint)
            } else if self.active_tab == WorkTabId::Taskmarket {
                "No live tasks loaded yet. Search or paste taskmarket.dev/tasks/<id> above, or click Refresh when Cloud is allowed."
                    .into()
            } else {
                format!(
                    "No live {} loaded for this profile yet. Connect when Cloud is allowed or inspect local status in the detail panel.",
                    spec.item_nouns.1
                )
            };
            let action = has_filter.then(|| {
                act_btn(
                    "work-clear-filters",
                    "Clear filters",
                    Btn::Ghost,
                    cx.listener(|this, _, window, cx| {
                        this.filter_query.clear();
                        this.submitted_query.clear();
                        if this.active_tab == WorkTabId::Antseed {
                            this.antseed_nav_mut().network_query.clear();
                        }
                        this.active_facet = "All".into();
                        this.reset_scroll();
                        if let Some(inp) = &this.search_input {
                            inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                        }
                        cx.notify();
                    }),
                )
                .into_any_element()
            });
            return empty_state_card(
                "work-empty-list",
                pick(has_filter, "No matching records", "No live records yet"),
                body,
                action,
                cx,
            )
            .flex_1()
            .into_any_element();
        }

        let item_sizes = Rc::new(vec![size(px(0.), px(88.)); rows.len()]);
        let rows_rc = Rc::new(rows);
        let selected_id = self.selected_item_id.clone();
        let (title_cap, sub_cap, id_cap) = if compact { (32, 38, 18) } else { (72, 84, 32) };

        let vlist = v_virtual_list(
            cx.entity(),
            format!("work-vlist-{}", self.active_tab.slug()),
            item_sizes,
            move |_this, range, _window, cx| {
                range
                    .filter_map(|ix| {
                        let row = rows_rc.get(ix)?.clone();
                        let is_sel = selected_id.as_deref() == Some(row.id.as_str());
                        let (row_sel, row_btn, row_rev) = (row.clone(), row.clone(), row.clone());
                        let right = v_flex()
                            .items_end()
                            .gap_1()
                            .when_some(row.formatted_value(), |c, val| {
                                c.child(div().text_xs().font_semibold().child(val))
                            })
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(act_btn(
                                        format!("work-select-{ix}-{}", row.id),
                                        pick(is_sel, "Selected", "Inspect"),
                                        Btn::Ghost,
                                        cx.listener(move |this, _, window, cx| {
                                            this.open_taskmarket_row(
                                                row_btn.clone(),
                                                TaskDetailIntent::Inspect,
                                                window,
                                                cx,
                                            );
                                        }),
                                    ))
                                    .when(row.proposal_operation_id.is_some(), |r| {
                                        r.child(act_btn(
                                            format!("work-review-{ix}-{}", row_rev.id),
                                            "Review…",
                                            Btn::Ghost,
                                            cx.listener(move |this, _, _, cx| {
                                                this.select_row_id(row_rev.id.clone(), cx);
                                                this.open_proposal_for_row(&row_rev, cx);
                                            }),
                                        ))
                                    }),
                            );
                        Some(selectable_vlist_row(
                            format!("work-row-{ix}-{}", row.id),
                            84.0,
                            is_sel,
                            (
                                end_truncate(&row.title, title_cap).into(),
                                (!row.subtitle.is_empty())
                                    .then(|| end_truncate(&row.subtitle, sub_cap).into()),
                                Some(
                                    format!(
                                        "{} · {}",
                                        middle_truncate(&row.identifier, id_cap),
                                        row.status_label
                                    )
                                    .into(),
                                ),
                            ),
                            right,
                            cx.listener(move |this, _, window, cx| {
                                this.open_taskmarket_row(
                                    row_sel.clone(),
                                    TaskDetailIntent::Inspect,
                                    window,
                                    cx,
                                );
                            }),
                            cx,
                        ))
                    })
                    .collect()
            },
        )
        .track_scroll(&self.scroll_handle)
        .size_full();

        if fixed_height > 0.0 {
            virtual_list_frame("work-virtual-list-shell", fixed_height, vlist, cx)
                .into_any_element()
        } else {
            vlist_flex_frame("work-virtual-list-shell", 240.0, vlist, cx)
                .h_full()
                .into_any_element()
        }
    }

    fn render_selected_row_detail(
        &self,
        row: &WorkItemRow,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (row_draft, row_rev) = (row.clone(), row.clone());
        let has_retry_for_row = self
            .pending_detail_retry
            .as_ref()
            .is_some_and(|r| r.row.id == row.id);
        let mut items = vec![
            kv_row(
                row.title.clone(),
                Some(row.identifier.clone().into()),
                row.status_label.clone(),
                cx,
            ),
            wrap_bar()
                .px_3()
                .py_2()
                .when(
                    row.supports_isolated_draft && !row.flagged_untrusted,
                    |el| {
                        el.child(act_btn(
                            "detail-isolated-draft",
                            "Open Isolated Local Chat",
                            Btn::Primary,
                            cx.listener(move |this, _, window, cx| {
                                this.launch_isolated_taskmarket_draft(&row_draft, window, cx)
                            }),
                        ))
                    },
                )
                .when(has_retry_for_row, |el| {
                    el.child(act_btn(
                        "detail-tm-retry-btn",
                        "Retry",
                        Btn::Primary,
                        cx.listener(|this, _, window, cx| {
                            this.retry_pending_taskmarket_detail(window, cx)
                        }),
                    ))
                })
                .when(row.proposal_operation_id.is_some(), |el| {
                    el.child(act_btn(
                        "detail-open-proposal",
                        "Open ApprovalBindingV3 Review",
                        Btn::Ghost,
                        cx.listener(move |this, _, _, cx| this.open_proposal_for_row(&row_rev, cx)),
                    ))
                })
                .into_any_element(),
        ];
        items.extend(
            row.detail_notes
                .iter()
                .map(|(k, v)| kv_row(k.clone(), None, end_truncate(v, 52), cx)),
        );
        grouped_rows("work-selected-detail", items, cx).flex_shrink_0()
    }

    fn render_proposal_drawer(
        &self,
        drawer: &WorkProposalDrawer,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let can_approve = self.proposal_block_reason(drawer, sess).is_none();
        modal_frame(
            "work-proposal-drawer",
            drawer.title.clone(),
            Some(
                format!(
                    "Proposal {} · {}",
                    middle_truncate(&drawer.proposal_id, 28),
                    end_truncate(&drawer.summary, 64)
                )
                .into(),
            ),
            "work-proposal-close",
            cx.listener(|this, _, _, cx| {
                this.proposal_drawer = None;
                cx.notify();
            }),
            cx,
        )
        .border_color(rgb(NoticeTone::InfoBlue.border_hex(cx.theme().is_dark())))
        .when_some(drawer.stale_reason.clone(), |el, r| {
            el.child(notice_banner(NoticeTone::SecurityOrange, r, None, cx))
        })
        .when_some(drawer.outcome_status.clone(), |el, o| {
            el.child(notice_banner(NoticeTone::InfoBlue, o, None, cx))
        })
        .child(quiet_value(
            format!(
                "Op: {} · Epoch {} · Gen {} · Rev {} · Effect {}",
                drawer.operation_id,
                drawer.bound_policy_epoch,
                drawer.bound_service_generation,
                drawer.bound_revision,
                middle_truncate(&drawer.effect_digest_sha256, 24)
            ),
            cx,
        ))
        .child(quiet_value(
            format!("Posture: {}", middle_truncate(&drawer.posture_hash, 36)),
            cx,
        ))
        .children(
            drawer.clear_sign_lines.iter().map(|(k, v)| {
                adaptive_row(k.clone(), None, quiet_value(end_truncate(v, 44), cx), cx)
            }),
        )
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
                .child(act_btn(
                    "work-proposal-decline",
                    "Decline",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.proposal_drawer = None;
                        this.status_notice =
                            Some("Proposal declined safely with zero effect.".into());
                        cx.notify();
                    }),
                ))
                .child(btn(
                    "work-proposal-approve",
                    "Stage Preview (V3)",
                    Btn::Primary,
                    !can_approve,
                    cx.listener(|this, _, _, cx| this.approve_staged_proposal(cx)),
                )),
        )
    }
}
