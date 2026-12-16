//! Connected Apps -> Agent Home sub-tab: unified Proposals Inbox across all 19 MCP domains
//! (`uniform_list`), PolicyEpoch & hard-blocked scopes, Project Context Packs, and read-only
//! Job Journal viewer.

use super::break_ui::{
    ALL_MCP_DOMAINS, ContextPackUiRow, JobJournalUiRow, UnifiedProposalRow, build_context_packs,
    build_job_journal_rows, build_unified_proposals,
};
use super::state::{AppsPostureStamp, AppsUiState};
use crate::workspace::WorkspaceWindow;
use cloak_core::agent_home::{CapabilityScope, JobState};
use cloak_core::antseed_mcp::collect_antseed_pending_proposals;
use cloak_core::app_platform::{PendingProposalStatus, compute_posture_hash};
use cloak_core::approval_contract::{APPROVAL_BINDING_SCHEMA_VERSION, V3_REQUIRED_OPERATION_IDS};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{
    BreakUiMode, Btn, act_btn, adaptive_row, btn, choice_btn, end_truncate, format_usd_micros,
    header_bar, human_plural, kv_sub, list_or_notice, maybe_group_rows, middle_truncate, pick,
    quiet_value, row_divider, section_heading_xs, section_sub, settings_group, v_scroll,
    virtual_list_frame, vlist_row, wrap_bar,
};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

impl WorkspaceWindow {
    pub(super) fn render_agent_home_tab(
        &self,
        ui: &AppsUiState,
        stamp: AppsPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let wallet_items = self.inbox.read(cx).items.clone();
        let posture_hash =
            compute_posture_hash(stamp.effective_profile, stamp.offline, sess.policy_epoch);

        let mut all_proposals: Vec<UnifiedProposalRow> = Vec::new();
        if !matches!(ui.break_ui_mode, BreakUiMode::Empty | BreakUiMode::One) {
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
            if let Some(data_dir) = self.service.db_path().parent()
                && data_dir.join("antseed").join("journal.json").exists()
            {
                let blocked =
                    stamp.offline || stamp.effective_profile != SecurityProfile::PrivateCloud;
                for p in collect_antseed_pending_proposals(
                    data_dir,
                    blocked,
                    sess.policy_epoch,
                    chrono::Utc::now(),
                ) {
                    all_proposals.push(UnifiedProposalRow {
                        id: p.id,
                        domain_id: p.domain_id,
                        domain_title: p.domain_title,
                        title: p.title,
                        exact_effect: p.exact_effect,
                        proposed_by: p.proposed_by,
                        status: p.status,
                        stale_reason: p.stale_reason,
                        cost_micro_usd: p.cost_micro_usd,
                        wallet_proposal_id: None,
                    });
                }
            }
        }
        all_proposals.extend(build_unified_proposals(
            ui.break_ui_mode,
            sess.policy_epoch,
            stamp.offline,
        ));

        let filtered: Rc<Vec<UnifiedProposalRow>> = Rc::new(
            all_proposals
                .into_iter()
                .filter(|p| {
                    ui.selected_domain_filter
                        .as_deref()
                        .is_none_or(|d| p.domain_id == d)
                })
                .collect(),
        );
        let filtered_len = filtered.len();
        let filtered_for_list = Rc::clone(&filtered);
        let locked = sess.locked;
        let packs = build_context_packs(ui.break_ui_mode);
        let jobs = build_job_journal_rows(ui.break_ui_mode);

        v_scroll("agent-home-tab-scroll")
            .child(
                settings_group("agent-home-policy-epoch-group", cx)
                    .child(adaptive_row(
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
                        act_btn(
                            "agent-home-toggle-v3-drawer",
                            pick(
                                ui.approval_binding_drawer_open,
                                "Hide ApprovalBindingV3",
                                "ApprovalBindingV3…",
                            ),
                            Btn::Ghost,
                            cx.listener(|this, _, _, cx| {
                                this.update_apps_ui(cx, |st| {
                                    st.approval_binding_drawer_open =
                                        !st.approval_binding_drawer_open;
                                });
                            }),
                        ),
                        cx,
                    ))
                    .when(ui.approval_binding_drawer_open, |el| {
                        el.child(row_divider(cx)).child(
                            v_flex()
                                .id("approval-binding-v3-drawer")
                                .px_3()
                                .py_2()
                                .gap_1()
                                .child(section_heading_xs(format!(
                                    "ApprovalBindingV3 (schema v{}) · Canonical RFC 8785 JCS Execution Revalidation",
                                    APPROVAL_BINDING_SCHEMA_VERSION
                                )))
                                .child(quiet_value(
                                    format!(
                                        "Required V3 operation IDs ({}): {}",
                                        V3_REQUIRED_OPERATION_IDS.len(),
                                        end_truncate(&V3_REQUIRED_OPERATION_IDS.join(", "), 150)
                                    ),
                                    cx,
                                ))
                                .child(quiet_value(
                                    "Hard-blocked scopes: ReadFinancialInfo, ExternalPublication, \
                                     ModifySecurityPosture. Any epoch drift invalidates pending approvals automatically.",
                                    cx,
                                )),
                        )
                    }),
            )
            .child(header_bar(
                format!(
                    "Unified Proposals Inbox ({} across {} domains)",
                    human_plural(filtered_len, "proposal", "proposals"),
                    ALL_MCP_DOMAINS.len()
                ),
                Some("Virtualized feed across all MCP domains · zero pagination footers.".into()),
                ui.selected_domain_filter.is_some().then(|| {
                    act_btn(
                        "agent-home-clear-domain-filter",
                        "All Domains",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.update_apps_ui(cx, |st| st.selected_domain_filter = None);
                        }),
                    )
                    .into_any_element()
                }),
                cx,
            ))
            .child(
                wrap_bar()
                    .id("agent-home-domain-filter-chips")
                    .gap_1()
                    .children(ALL_MCP_DOMAINS.iter().map(|&(dom_id, dom_label)| {
                        let active = ui.selected_domain_filter.as_deref() == Some(dom_id);
                        let dom_owned = dom_id.to_owned();
                        choice_btn(
                            format!("dom-chip-{dom_id}"),
                            dom_label,
                            active,
                            cx.listener(move |this, _, _, cx| {
                                let d = dom_owned.clone();
                                this.update_apps_ui(cx, |st| {
                                    st.selected_domain_filter =
                                        (st.selected_domain_filter.as_deref() != Some(d.as_str()))
                                            .then_some(d);
                                });
                            }),
                        )
                    })),
            )
            .child(list_or_notice(
                filtered_len == 0,
                "No proposals in this domain",
                "Staged agent proposals across all 19 MCP domains appear here for owner review.",
                cx,
                |cx| {
                    virtual_list_frame(
                        "agent-home-proposals-virtual-box",
                        230.0,
                        uniform_list(
                            "agent-home-proposals-uniform-list",
                            filtered_len,
                            cx.processor(move |_this, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .map(|ix| {
                                        let prop = &filtered_for_list[ix];
                                        let wallet_pid = prop.wallet_proposal_id.clone();
                                        let cost = prop
                                            .cost_micro_usd
                                            .map(format_usd_micros)
                                            .unwrap_or_else(|| "No spend".into());
                                        let status = match prop.status {
                                            PendingProposalStatus::Pending => "Pending review",
                                            PendingProposalStatus::Approved => "Approved",
                                            PendingProposalStatus::Denied => "Declined",
                                            PendingProposalStatus::Stale => "Stale",
                                        };
                                        let sub = prop
                                            .stale_reason
                                            .as_deref()
                                            .unwrap_or(&prop.exact_effect);
                                        let right = h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(quiet_value(format!("{status} · {cost}"), cx))
                                            .when_some(wallet_pid, |h, pid| {
                                                h.child(btn(
                                                    format!("ah-open-wallet-{pid}"),
                                                    "Review",
                                                    Btn::Primary,
                                                    locked,
                                                    cx.listener(move |this, _, window, cx| {
                                                        this.open_proposal_review(
                                                            &pid, window, cx,
                                                        );
                                                    }),
                                                ))
                                            });
                                        vlist_row(
                                            ("ah-prop-row", ix),
                                            54.0,
                                            cx.theme().border,
                                            format!(
                                                "[{}] {} ({})",
                                                prop.domain_title,
                                                end_truncate(&prop.title, 46),
                                                prop.id
                                            ),
                                            Some(
                                                format!(
                                                    "{} · {}",
                                                    end_truncate(&prop.proposed_by, 22),
                                                    end_truncate(sub, 52)
                                                )
                                                .into(),
                                            ),
                                            right,
                                            cx,
                                        )
                                        .into_any_element()
                                    })
                                    .collect()
                            }),
                        )
                        .size_full(),
                        cx,
                    )
                },
            ))
            .child(section_sub(
                format!(
                    "Project Context Packs ({})",
                    human_plural(packs.len(), "pack", "packs")
                ),
                "Scoped project packs with non-overwriting 0600 handoff artifacts.",
                cx,
            ))
            .child(render_context_packs_group(&packs, cx))
            .child(section_sub(
                format!(
                    "Job Journal & Handoff Recovery ({})",
                    human_plural(jobs.len(), "job", "jobs")
                ),
                "Strictly read-only inspection — listing jobs never mutates live records into recovery states.",
                cx,
            ))
            .child(render_job_journal_group(&jobs, cx))
    }
}

fn render_context_packs_group(packs: &[ContextPackUiRow], cx: &App) -> impl IntoElement {
    let rows = packs
        .iter()
        .map(|p| {
            kv_sub(
                format!("{} · {} · v{}", p.title, p.id, p.version),
                format!("{} · {}", middle_truncate(&p.sha256, 36), p.scopes_summary),
                human_plural(p.handoff_count, "handoff", "handoffs"),
                cx,
            )
        })
        .collect();
    maybe_group_rows(
        "agent-home-context-packs",
        "No Project Context Packs loaded yet.",
        rows,
        cx,
    )
}

fn render_job_journal_group(jobs: &[JobJournalUiRow], cx: &App) -> impl IntoElement {
    let rows = jobs
        .iter()
        .map(|j| {
            let state = match j.state {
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
            kv_sub(
                format!("{} · {}", j.job_id, j.op_id),
                j.summary.clone(),
                format!("{state} · {}", j.updated_label),
                cx,
            )
        })
        .collect();
    maybe_group_rows(
        "agent-home-job-journal",
        "Job journal is empty (read-only inspection).",
        rows,
        cx,
    )
}
