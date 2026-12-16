//! Connected Apps -> Agent Home sub-tab: unified Proposals Inbox across all 19 MCP domains
//! (`uniform_list`), PolicyEpoch & hard-blocked scopes, Project Context Packs, and strictly
//! side-effect-free read-only Job Journal viewer.

use super::break_ui::{
    ALL_MCP_DOMAINS, ContextPackUiRow, JobJournalUiRow, UnifiedProposalRow, build_context_packs,
    build_job_journal_rows, build_unified_proposals, canonical_domain_filter_id,
};
use super::state::{AppsPostureStamp, AppsUiState};
use crate::workspace::WorkspaceWindow;
use cloak_core::agent_home::{CapabilityScope, DurableJob, JobState, ProjectContextPack};
use cloak_core::antseed_mcp::collect_antseed_pending_proposals;
use cloak_core::app_platform::{
    DEFAULT_JOURNAL_MAX_BYTES, PendingProposalItem, PendingProposalStatus,
    collect_pending_proposals, compute_posture_hash, read_bounded_json,
};
use cloak_core::approval_contract::{APPROVAL_BINDING_SCHEMA_VERSION, V3_REQUIRED_OPERATION_IDS};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, act_btn, adaptive_row, btn, choice_btn, end_truncate,
    format_usd_micros, header_bar, human_plural, kv_sub, list_or_notice, maybe_group_rows,
    middle_truncate, notice_banner, pick, quiet_value, row_divider, section_heading_xs,
    section_sub, settings_group, v_scroll, virtual_list_frame, vlist_row, wrap_bar,
};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;
use wallet_clear_sign_core::InboxProposalRef;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PacksFileSnapshot {
    #[serde(default)]
    packs: Vec<ProjectContextPack>,
}

fn proposal_row_from_core(p: PendingProposalItem) -> UnifiedProposalRow {
    UnifiedProposalRow {
        id: p.id,
        domain_id: canonical_domain_filter_id(&p.domain_id),
        domain_title: p.domain_title,
        title: p.title,
        exact_effect: p.exact_effect,
        proposed_by: p.proposed_by,
        status: p.status,
        stale_reason: p.stale_reason,
        cost_micro_usd: p.cost_micro_usd,
        wallet_proposal_id: None,
    }
}

/// Collects live pending proposals from wallet inbox + all MCP domain journals on disk
/// (deduplicated by `id`). Never fabricates proposals.
fn load_live_proposals(
    data_dir: &Path,
    wallet_items: &[InboxProposalRef],
    stamp: AppsPostureStamp,
    policy_epoch: u64,
) -> Vec<UnifiedProposalRow> {
    let mut seen_ids = BTreeSet::new();
    let mut rows = Vec::new();

    for w in wallet_items {
        let id = format!("wallet-{}", w.proposal_id);
        if !seen_ids.insert(id.clone()) {
            continue;
        }
        rows.push(UnifiedProposalRow {
            id,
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

    let snap = collect_pending_proposals(
        data_dir,
        stamp.effective_profile,
        stamp.offline,
        policy_epoch,
    );
    for p in snap.items {
        if seen_ids.insert(p.id.clone()) {
            rows.push(proposal_row_from_core(p));
        }
    }

    let antseed_blocked = stamp.offline || stamp.effective_profile != SecurityProfile::PrivateCloud;
    for p in collect_antseed_pending_proposals(
        data_dir,
        antseed_blocked,
        policy_epoch,
        chrono::Utc::now(),
    ) {
        if seen_ids.insert(p.id.clone()) {
            rows.push(proposal_row_from_core(p));
        }
    }

    rows
}

fn summarize_pack_scopes(pack: &ProjectContextPack) -> String {
    let mut parts = vec![human_plural(
        pack.approved_folders.len(),
        "folder",
        "folders",
    )];
    if pack.output_folder.is_some() {
        parts.push("output scoped".into());
    }
    if !pack.allowed_providers.is_empty() {
        parts.push(human_plural(
            pack.allowed_providers.len(),
            "provider",
            "providers",
        ));
    }
    if let Some(cap) = pack.max_task_cost_micro_usd {
        parts.push(format!("cap {}", format_usd_micros(cap)));
    }
    parts.join(" · ")
}

/// Strictly side-effect-free, symlink-safe, size-bounded read of persisted Project Context Packs.
fn load_readonly_context_packs(data_dir: &Path) -> (Vec<ContextPackUiRow>, Option<String>) {
    let path = data_dir.join("agent-home").join("packs.json");
    match read_bounded_json::<PacksFileSnapshot>(&path, DEFAULT_JOURNAL_MAX_BYTES) {
        Ok(Some(snapshot)) => {
            let rows = snapshot
                .packs
                .into_iter()
                .map(|pack| {
                    let sha256 = if pack.pack_sha256.trim().is_empty() {
                        pack.compute_digest()
                            .unwrap_or_else(|_| "sha256:uncomputed".into())
                    } else {
                        pack.pack_sha256.clone()
                    };
                    let scopes_summary = summarize_pack_scopes(&pack);
                    ContextPackUiRow {
                        id: pack.project_id.to_string(),
                        title: pack.name,
                        version: pack.pack_version,
                        sha256,
                        handoff_count: pack.handoff_artifacts.len(),
                        scopes_summary,
                    }
                })
                .collect();
            (rows, None)
        }
        Ok(None) => (Vec::new(), None),
        Err(err) => (
            Vec::new(),
            Some(format!(
                "Could not read Project Context Packs safely (no files were modified): {err}"
            )),
        ),
    }
}

fn format_relative_age(
    updated_at: chrono::DateTime<chrono::Utc>,
    now: chrono::DateTime<chrono::Utc>,
) -> String {
    let secs = now.signed_duration_since(updated_at).num_seconds();
    if secs < 0 {
        updated_at.format("%Y-%m-%d %H:%M UTC").to_string()
    } else if secs < 60 {
        "Just now".into()
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86_400)
    }
}

fn summarize_durable_job(job: &DurableJob) -> String {
    if let Some(reason) = job
        .stop_unconfirmed_reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return reason.to_owned();
    }
    let mut parts = Vec::new();
    if let Some(pid) = job.proposal_id {
        let short: String = pid.to_string().chars().take(8).collect();
        parts.push(format!("Proposal {short}"));
    }
    if !job.output_resource_ids.is_empty() {
        parts.push(human_plural(
            job.output_resource_ids.len(),
            "output artifact",
            "output artifacts",
        ));
    }
    if !job.spend_reservation_ids.is_empty() {
        parts.push(human_plural(
            job.spend_reservation_ids.len(),
            "spend reservation",
            "spend reservations",
        ));
    }
    if parts.is_empty() {
        "Recorded in durable job journal (read-only view).".into()
    } else {
        parts.join(" · ")
    }
}

/// Strictly side-effect-free, symlink-safe, size-bounded read of `<data_dir>/jobs/journal.json`.
/// Never calls `JobJournal::open` or `reconcile_abandoned_jobs` and never mutates live records.
fn load_readonly_job_journal(data_dir: &Path) -> (Vec<JobJournalUiRow>, Option<String>) {
    let path = data_dir.join("jobs").join("journal.json");
    match read_bounded_json::<Vec<DurableJob>>(&path, DEFAULT_JOURNAL_MAX_BYTES) {
        Ok(Some(jobs)) => {
            let now = chrono::Utc::now();
            let rows = jobs
                .into_iter()
                .map(|job| {
                    let short_prefix: String = job.job_id.to_string().chars().take(8).collect();
                    let short_id = format!("job-{short_prefix}");
                    let summary = summarize_durable_job(&job);
                    let updated_label = format_relative_age(job.updated_at, now);
                    JobJournalUiRow {
                        job_id: short_id,
                        op_id: job.op_id,
                        state: job.state,
                        summary,
                        updated_label,
                    }
                })
                .collect();
            (rows, None)
        }
        Ok(None) => (Vec::new(), None),
        Err(err) => (
            Vec::new(),
            Some(format!(
                "Could not read Job Journal safely (no files were modified): {err}"
            )),
        ),
    }
}

impl WorkspaceWindow {
    pub(super) fn render_agent_home_tab(
        &self,
        ui: &AppsUiState,
        stamp: AppsPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let wallet_items = self.inbox.read(cx).items.clone();
        let data_dir = self.service.data_dir();
        let posture_hash =
            compute_posture_hash(stamp.effective_profile, stamp.offline, sess.policy_epoch);

        let (all_proposals, packs, packs_err, jobs, jobs_err) = match ui.break_ui_mode {
            BreakUiMode::Normal => {
                let props = load_live_proposals(&data_dir, &wallet_items, stamp, sess.policy_epoch);
                let (packs, packs_err) = load_readonly_context_packs(&data_dir);
                let (jobs, jobs_err) = load_readonly_job_journal(&data_dir);
                (props, packs, packs_err, jobs, jobs_err)
            }
            BreakUiMode::Empty => (Vec::new(), Vec::new(), None, Vec::new(), None),
            mode => (
                build_unified_proposals(mode, sess.policy_epoch, stamp.offline),
                build_context_packs(mode),
                None,
                build_job_journal_rows(mode),
                None,
            ),
        };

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
        let empty_title = if ui.selected_domain_filter.is_some() {
            "No proposals in this domain"
        } else {
            "No pending proposals"
        };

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
                empty_title,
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
                                                middle_truncate(&prop.id, 14)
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
            .when_some(packs_err, |el, msg| {
                el.child(notice_banner(NoticeTone::SecurityOrange, msg, None, cx))
            })
            .child(render_context_packs_group(&packs, cx))
            .child(section_sub(
                format!(
                    "Job Journal & Handoff Recovery ({})",
                    human_plural(jobs.len(), "job", "jobs")
                ),
                "Strictly read-only inspection — listing jobs never mutates live records into recovery states.",
                cx,
            ))
            .when_some(jobs_err, |el, msg| {
                el.child(notice_banner(NoticeTone::SecurityOrange, msg, None, cx))
            })
            .child(render_job_journal_group(&jobs, cx))
    }
}

fn render_context_packs_group(packs: &[ContextPackUiRow], cx: &App) -> impl IntoElement {
    let rows = packs
        .iter()
        .map(|p| {
            kv_sub(
                format!(
                    "{} · {} · v{}",
                    p.title,
                    middle_truncate(&p.id, 18),
                    p.version
                ),
                format!("{} · {}", middle_truncate(&p.sha256, 36), p.scopes_summary),
                human_plural(p.handoff_count, "handoff", "handoffs"),
                cx,
            )
        })
        .collect();
    maybe_group_rows(
        "agent-home-context-packs",
        "No Project Context Packs saved on disk yet.",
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
