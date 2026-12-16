//! Connected Apps -> Agent Home sub-tab:
//! - Unified live Proposals Inbox across ALL 17+ MCP domains (19 total domains, virtualized `uniform_list`)
//! - PolicyEpoch indicator & hard-blocked scopes (`ReadFinancialInfo`, `ExternalPublication`, `ModifySecurityPosture`)
//! - Project Context Packs viewer
//! - `ApprovalBindingV3` & `WalletReviewView` approval drawer
//! - Strictly side-effect-free Job Journal & handoff recovery viewer.

use super::break_ui::{
    ALL_MCP_DOMAINS, UnifiedProposalRow, build_context_packs, build_job_journal_rows,
    build_unified_proposals,
};
use super::state::{AppsSphereGlobal, AppsUiState};
use crate::workspace::WorkspaceWindow;
use cloak_core::agent_home::{CapabilityScope, JobState};
use cloak_core::app_platform::{PendingProposalStatus, compute_posture_hash};
use cloak_core::approval_contract::{APPROVAL_BINDING_SCHEMA_VERSION, V3_REQUIRED_OPERATION_IDS};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{
    NoticeTone, end_truncate, format_usd_micros, human_plural, middle_truncate, notice_banner,
    quiet_value, row_divider, section_header, settings_group, settings_row,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

impl WorkspaceWindow {
    pub(super) fn render_agent_home_tab(
        &self,
        ui: &AppsUiState,
        effective_profile: SecurityProfile,
        offline: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let wallet_items = self.inbox.read(cx).items.clone();
        let posture_hash = compute_posture_hash(effective_profile, offline, sess.policy_epoch);

        // Merge live SQLite wallet proposals with cross-domain Agent Home proposals.
        let mut all_proposals: Vec<UnifiedProposalRow> = Vec::new();
        if ui.break_ui_mode != cloak_ui_kit::BreakUiMode::Empty {
            for w in &wallet_items {
                all_proposals.push(UnifiedProposalRow {
                    id: format!("wallet-{}", w.proposal_id),
                    domain_id: "agent_home_packs".into(),
                    domain_title: "Wallet Review".into(),
                    title: format!("{} · {}", w.proposal_id, w.summary_label),
                    exact_effect: format!(
                        "rev {} · {} · {} (detail loads strictly on open)",
                        w.revision, w.state, w.environment_badge
                    ),
                    proposed_by: "Owner / Wallet Broker".into(),
                    status: if w.state == "awaiting_review" {
                        PendingProposalStatus::Pending
                    } else {
                        PendingProposalStatus::Stale
                    },
                    stale_reason: (w.state != "awaiting_review")
                        .then(|| format!("Current state: {}", w.state)),
                    cost_micro_usd: None,
                    wallet_proposal_id: Some(w.proposal_id.clone()),
                });
            }
        }
        all_proposals.extend(build_unified_proposals(
            ui.break_ui_mode,
            sess.policy_epoch,
            offline,
        ));

        let filtered: Rc<Vec<UnifiedProposalRow>> = Rc::new(
            all_proposals
                .into_iter()
                .filter(|p| {
                    ui.selected_domain_filter
                        .as_deref()
                        .is_none_or(|dom| p.domain_id == dom)
                })
                .collect(),
        );
        let filtered_len = filtered.len();
        let filtered_for_list = Rc::clone(&filtered);
        let locked = sess.locked;

        let packs = build_context_packs(ui.break_ui_mode);
        let jobs = build_job_journal_rows(ui.break_ui_mode);

        v_flex()
            .id("agent-home-tab-scroll")
            .size_full()
            .gap_3()
            .overflow_y_scroll()
            // 1. PolicyEpoch & ApprovalBindingV3 Header
            .child(
                settings_group("agent-home-policy-epoch-group", cx)
                    .child(settings_row(
                        format!(
                            "PolicyEpoch {} · Gen {} · Accounting Rev {}",
                            sess.policy_epoch, sess.service_generation, sess.accounting_revision
                        ),
                        Some(
                            format!(
                                "Posture digest: {} · Hard-blocked scopes: {} (never grantable)",
                                middle_truncate(&posture_hash, 34),
                                CapabilityScope::HARD_BLOCKED.len()
                            )
                            .into(),
                        ),
                        Button::new("agent-home-toggle-v3-drawer")
                            .xsmall()
                            .ghost()
                            .label(if ui.approval_binding_drawer_open {
                                "Hide ApprovalBindingV3"
                            } else {
                                "ApprovalBindingV3…"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                let st = cx
                                    .default_global::<AppsSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                st.approval_binding_drawer_open = !st.approval_binding_drawer_open;
                                cx.notify();
                            })),
                        cx,
                    ))
                    .when(ui.approval_binding_drawer_open, |el| {
                        el.child(row_divider(cx)).child(
                            v_flex()
                                .id("approval-binding-v3-drawer")
                                .px_3()
                                .py_2()
                                .gap_1()
                                .child(div().text_xs().font_semibold().child(format!(
                                    "ApprovalBindingV3 (schema v{}) · Canonical RFC 8785 JCS Execution Revalidation",
                                    APPROVAL_BINDING_SCHEMA_VERSION
                                )))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "Required V3 operation IDs ({}): {}",
                                            V3_REQUIRED_OPERATION_IDS.len(),
                                            end_truncate(&V3_REQUIRED_OPERATION_IDS.join(", "), 150)
                                        )),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(concat!(
                                            "Hard-blocked scopes: ReadFinancialInfo, ",
                                            "ExternalPublication, ModifySecurityPosture. ",
                                            "Any epoch drift invalidates pending approvals automatically."
                                        )),
                                ),
                        )
                    }),
            )
            // 2. Unified Live Proposals Inbox across ALL 17+ MCP Domains
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(section_header(
                        format!(
                            "Unified Proposals Inbox ({} across {} domains)",
                            human_plural(filtered_len, "proposal", "proposals"),
                            ALL_MCP_DOMAINS.len()
                        ),
                        Some("Virtualized feed across all MCP domains · zero pagination footers.".into()),
                        cx,
                    ))
                    .when(ui.selected_domain_filter.is_some(), |el| {
                        el.child(
                            Button::new("agent-home-clear-domain-filter")
                                .xsmall()
                                .ghost()
                                .label("All Domains")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.default_global::<AppsSphereGlobal>()
                                        .entry_mut(&this.window_id)
                                        .selected_domain_filter = None;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                h_flex()
                    .id("agent-home-domain-filter-chips")
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .flex_wrap()
                    .children(ALL_MCP_DOMAINS.iter().map(|&(dom_id, dom_label)| {
                        let active = ui.selected_domain_filter.as_deref() == Some(dom_id);
                        let dom_owned = dom_id.to_owned();
                        let mut b = Button::new(format!("dom-chip-{dom_id}"))
                            .xsmall()
                            .label(dom_label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let st = cx
                                    .default_global::<AppsSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                if st.selected_domain_filter.as_deref() == Some(dom_owned.as_str()) {
                                    st.selected_domain_filter = None;
                                } else {
                                    st.selected_domain_filter = Some(dom_owned.clone());
                                }
                                cx.notify();
                            }));
                        b = if active { b.primary() } else { b.ghost() };
                        b
                    })),
            )
            .when(filtered_len == 0, |el| {
                el.child(notice_banner(
                    NoticeTone::Neutral,
                    "No proposals in this domain",
                    Some("Staged agent proposals across all 19 MCP domains appear here for owner review.".into()),
                    cx,
                ))
            })
            .when(filtered_len > 0, |el| {
                el.child(
                    div()
                        .id("agent-home-proposals-virtual-box")
                        .w_full()
                        .h(px(230.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().secondary)
                        .overflow_hidden()
                        .child(
                            uniform_list(
                                "agent-home-proposals-uniform-list",
                                filtered_len,
                                cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                                    let mut rows = Vec::with_capacity(range.len());
                                    for ix in range {
                                        let prop = &filtered_for_list[ix];
                                        let wallet_pid = prop.wallet_proposal_id.clone();
                                        let cost_str = prop
                                            .cost_micro_usd
                                            .map(format_usd_micros)
                                            .unwrap_or_else(|| "No spend".into());
                                        let status_label = match prop.status {
                                            PendingProposalStatus::Pending => "Pending review",
                                            PendingProposalStatus::Approved => "Approved",
                                            PendingProposalStatus::Denied => "Declined",
                                            PendingProposalStatus::Stale => "Stale",
                                        };
                                        let sub = prop
                                            .stale_reason
                                            .as_deref()
                                            .unwrap_or(&prop.exact_effect);
                                        rows.push(
                                            h_flex()
                                                .id(("ah-prop-row", ix))
                                                .w_full()
                                                .min_w_0()
                                                .h(px(54.))
                                                .px_3()
                                                .gap_2()
                                                .items_center()
                                                .justify_between()
                                                .border_b_1()
                                                .border_color(cx.theme().border)
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap_0p5()
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_medium()
                                                                .child(format!(
                                                                    "[{}] {} ({})",
                                                                    prop.domain_title,
                                                                    end_truncate(&prop.title, 50),
                                                                    prop.id
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(
                                                                    cx.theme().muted_foreground,
                                                                )
                                                                .child(format!(
                                                                    "{} · {}",
                                                                    end_truncate(&prop.proposed_by, 24),
                                                                    end_truncate(sub, 58)
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    h_flex()
                                                        .flex_shrink_0()
                                                        .gap_1p5()
                                                        .items_center()
                                                        .child(quiet_value(
                                                            format!("{status_label} · {cost_str}"),
                                                            cx,
                                                        ))
                                                        .when_some(wallet_pid, |h, pid| {
                                                            h.child(
                                                                Button::new(format!(
                                                                    "ah-open-wallet-{pid}"
                                                                ))
                                                                .xsmall()
                                                                .primary()
                                                                .label("Review")
                                                                .disabled(locked)
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        this.open_proposal_review(
                                                                            &pid, window, cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                )
                                                .into_any_element(),
                                        );
                                    }
                                    rows
                                }),
                            )
                            .size_full(),
                        ),
                )
            })
            // 3. Project Context Packs
            .child(section_header(
                format!(
                    "Project Context Packs ({})",
                    human_plural(packs.len(), "pack", "packs")
                ),
                Some("Scoped project packs with non-overwriting 0600 handoff artifacts.".into()),
                cx,
            ))
            .child(self.render_context_packs_group(&packs, cx))
            // 4. Side-Effect-Free Job Journal & Handoff Recovery View
            .child(section_header(
                format!(
                    "Job Journal & Handoff Recovery ({})",
                    human_plural(jobs.len(), "job", "jobs")
                ),
                Some(
                    "Strictly read-only inspection — listing jobs never mutates live records into recovery states."
                        .into(),
                ),
                cx,
            ))
            .child(self.render_job_journal_group(&jobs, cx))
    }

    fn render_context_packs_group(
        &self,
        packs: &[super::break_ui::ContextPackUiRow],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut group = settings_group("agent-home-context-packs", cx);
        if packs.is_empty() {
            return group.p_3().child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No Project Context Packs created yet."),
            );
        }
        for (idx, pack) in packs.iter().enumerate() {
            if idx > 0 {
                group = group.child(row_divider(cx));
            }
            group = group.child(settings_row(
                format!("{} · {} · v{}", pack.title, pack.id, pack.version),
                Some(
                    format!(
                        "{} · {}",
                        middle_truncate(&pack.sha256, 36),
                        pack.scopes_summary
                    )
                    .into(),
                ),
                quiet_value(human_plural(pack.handoff_count, "handoff", "handoffs"), cx),
                cx,
            ));
        }
        group
    }

    fn render_job_journal_group(
        &self,
        jobs: &[super::break_ui::JobJournalUiRow],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut group = settings_group("agent-home-job-journal", cx);
        if jobs.is_empty() {
            return group.p_3().child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Job journal is empty."),
            );
        }
        for (idx, job) in jobs.iter().enumerate() {
            if idx > 0 {
                group = group.child(row_divider(cx));
            }
            let state_label = match job.state {
                JobState::Drafted => "Drafted",
                JobState::Rehearsing => "Rehearsing",
                JobState::AwaitingApproval => "Awaiting approval",
                JobState::Queued => "Queued",
                JobState::Running => "Running",
                JobState::StopRequested => "Stopping",
                JobState::Stopped => "Stopped",
                JobState::StopUnconfirmed => "Stop unconfirmed",
                JobState::SuspendedOnSleep => "Suspended on sleep",
                JobState::Reconciling => "Reconciling",
                JobState::Completed => "Completed",
                JobState::PartialCompleted => "Partial (recoverable)",
                JobState::Failed => "Failed",
                JobState::Cancelled => "Cancelled",
            };
            group = group.child(settings_row(
                format!("{} · {}", job.job_id, job.op_id),
                Some(job.summary.clone().into()),
                quiet_value(format!("{state_label} · {}", job.updated_label), cx),
                cx,
            ));
        }
        group
    }
}
