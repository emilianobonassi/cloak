//! Connected Apps -> Agent Home sub-tab: unified Proposals Inbox across all 19 MCP domains
//! (`uniform_list`), live OS Owner Presence approve/decline & legacy pre-V3 re-rehearsal,
//! `PolicyEpoch` & hard-blocked scopes, Project Context Packs, strictly side-effect-free
//! read-only Job Journal inspection with explicit recovery, and verified Ed25519 receipts.

use super::break_ui::{
    ALL_MCP_DOMAINS, ContextPackUiRow, JobJournalUiRow, UnifiedProposalRow, build_context_packs,
    build_job_journal_rows, build_unified_proposals, canonical_domain_filter_id,
};
use super::state::{
    AgentHomeDiskSnapshot, AgentHomeJobEntry, AgentHomeProposalEntry, AgentHomeReceiptRow,
    AppsPostureStamp, AppsSphereGlobal, AppsUiState, ProposalActionKind, StagedDraftPreviewUi,
    format_relative_age, is_recoverable_handoff_job, proposal_status_label, stamp_from_session,
    summarize_pack_scopes,
};
use crate::workspace::WorkspaceWindow;
use chrono::{DateTime, Utc};
use cloak_core::agent_home::{
    CapabilityScope, DurableJob, ExecutionReceiptRecord, JobState, Proposal, ProposalStatus,
    current_runtime_session_id,
};
use cloak_core::app_platform::{
    DEFAULT_JOURNAL_MAX_BYTES, PendingProposalItem, PendingProposalStatus,
    collect_pending_proposals, compute_posture_hash, read_bounded_json,
};
use cloak_core::approval_contract::{
    APPROVAL_BINDING_SCHEMA_VERSION, V3_REQUIRED_OPERATION_IDS, requires_approval_binding_v3,
};
use cloak_core::siwa_identity::{SiwaGrantProposal, SiwaGrantProposalStatus};
use cloak_core::storage;
use cloak_desktop_service::{
    AgentHomeOp, AgentHomePosture, PacksFileSnapshot, PolicyEpochFileView, VerifiedAgentHomeOp,
};
use cloak_platform::chrome::{
    CloakDestination, CloudSubRoute, LocalSubRoute, PrivateFundsSubRoute, RegentsSubRoute,
    WorkSubRoute,
};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, act_btn, adaptive_row, btn, end_truncate, format_usd_micros,
    header_bar, human_plural, kv_sub, list_or_notice, maybe_group_rows, middle_truncate,
    notice_banner, pick, quiet_value, row_divider, row_sub, row_wrap, section_heading_xs,
    section_sub, settings_group, toggle_btn, v_scroll, virtual_list_frame, vlist_row, wrap_bar,
};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::rc::Rc;
use uuid::Uuid;
use wallet_clear_sign_core::InboxProposalRef;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SiwaStateSnapshot {
    #[serde(default)]
    grant_proposals: Vec<SiwaGrantProposal>,
}

fn cross_domain_destination(item: &PendingProposalItem) -> Option<CloakDestination> {
    let target = item.target_id.clone();
    match (
        item.sphere.as_str(),
        item.tab_id.as_str(),
        item.domain_id.as_str(),
    ) {
        ("localWork", "taskmarket", _) | (_, _, "taskmarket") => Some(CloakDestination::Work {
            sub: WorkSubRoute::Taskmarket,
            item_id: target,
        }),
        ("localWork", "bio", _) | (_, _, "science" | "bio" | "molecule") => {
            Some(CloakDestination::Work {
                sub: WorkSubRoute::Bio,
                item_id: target,
            })
        }
        ("local", "notebooks", _) | (_, _, "notebooks") => Some(CloakDestination::Local {
            sub: LocalSubRoute::Notebooks,
        }),
        ("local", "models", _) | (_, _, "local_ai") => Some(CloakDestination::Local {
            sub: LocalSubRoute::Models,
        }),
        ("localWork", "arkhai", _) | (_, _, "arkhai") => Some(CloakDestination::Work {
            sub: WorkSubRoute::Arkhai,
            item_id: target,
        }),
        ("localWork", "yukon", _) | (_, _, "yukon") => Some(CloakDestination::Work {
            sub: WorkSubRoute::Yukon,
            item_id: target,
        }),
        ("localWork", "malibu", _) | (_, _, "malibu") => Some(CloakDestination::Work {
            sub: WorkSubRoute::Malibu,
            item_id: target,
        }),
        ("localWork", "poidh", _) | (_, _, "poidh") => Some(CloakDestination::Work {
            sub: WorkSubRoute::Poidh,
            item_id: target,
        }),
        ("local", "swarm", _) | (_, _, "model_swarm") => Some(CloakDestination::Local {
            sub: LocalSubRoute::Swarm,
        }),
        ("localWork", "imd", _) | (_, _, "imd") => Some(CloakDestination::Work {
            sub: WorkSubRoute::Imd,
            item_id: target,
        }),
        ("localWork", "antseed", _) | (_, _, "antseed") => Some(CloakDestination::Work {
            sub: WorkSubRoute::Antseed,
            item_id: target,
        }),
        ("localWork", "darkbloom", _) | (_, _, "darkbloom") => Some(CloakDestination::Work {
            sub: WorkSubRoute::Darkbloom,
            item_id: target,
        }),
        ("localWork", "pearl", _) | (_, _, "pearl") => Some(CloakDestination::Work {
            sub: WorkSubRoute::Pearl,
            item_id: target,
        }),
        ("localWork", "visa", _) | (_, _, "visa") => Some(CloakDestination::Work {
            sub: WorkSubRoute::Visa,
            item_id: target,
        }),
        ("privateFunds", "zama", _) | (_, _, "zama") => Some(CloakDestination::PrivateFunds {
            sub: PrivateFundsSubRoute::Zama,
        }),
        ("privateFunds", "aztec", _) | (_, _, "aztec" | "aztec_zkmoney") => {
            Some(CloakDestination::PrivateFunds {
                sub: PrivateFundsSubRoute::Aztec,
            })
        }
        ("cloud", "blackthorn", _) | (_, _, "blackthorn") => Some(CloakDestination::Cloud {
            sub: CloudSubRoute::Blackthorn,
        }),
        ("regents", _, _) | (_, _, "regents" | "regents_work") => Some(CloakDestination::Regents {
            sub: RegentsSubRoute::Today,
            item_id: target,
        }),
        (_, _, "core_context") => Some(CloakDestination::Local {
            sub: LocalSubRoute::AiProfile,
        }),
        _ => None,
    }
}

fn build_pack_proposal_entry(
    prop: &Proposal,
    live_epoch: u64,
    live_posture_hash: Option<&str>,
    posture_mismatched: bool,
    now: DateTime<Utc>,
) -> AgentHomeProposalEntry {
    let is_handoff = prop.op_id.eq_ignore_ascii_case("cloak_pack_save_handoff");
    let missing_v3 = prop.status == ProposalStatus::Pending
        && requires_approval_binding_v3(&prop.op_id)
        && prop.approval_binding_v3.is_none();
    let expired = prop.status == ProposalStatus::Pending && now >= prop.expires_at;
    let epoch_drifted = prop.status == ProposalStatus::Pending
        && (posture_mismatched
            || (live_epoch > 0 && prop.policy_epoch != live_epoch)
            || live_posture_hash.is_some_and(|h| !h.is_empty() && prop.posture_hash != h));
    let stale_reason = if missing_v3 {
        Some(
            "Legacy draft lacks ApprovalBindingV3 — click Re-rehearse (V3) under the current \
             posture before approving."
                .into(),
        )
    } else if expired {
        Some("Proposal expired before approval — ask the agent to rehearse again.".into())
    } else if prop.status == ProposalStatus::Stale || epoch_drifted {
        Some(format!(
            "Security posture changed since Epoch #{} — re-stage before approving.",
            prop.policy_epoch
        ))
    } else {
        None
    };
    let status = if stale_reason.is_some() {
        PendingProposalStatus::Stale
    } else {
        PendingProposalStatus::Pending
    };
    let title = if prop.plain_english_summary.trim().is_empty() {
        format!("Agent Home · {}", prop.op_id)
    } else {
        prop.plain_english_summary.clone()
    };
    let can_approve = is_handoff && status == PendingProposalStatus::Pending && !missing_v3;
    let can_deny = matches!(prop.status, ProposalStatus::Pending | ProposalStatus::Stale);
    AgentHomeProposalEntry {
        row: UnifiedProposalRow {
            id: prop.proposal_id.to_string(),
            domain_id: "agent_home_packs".into(),
            domain_title: "Agent Home".into(),
            title,
            exact_effect: prop.exact_effect.clone(),
            proposed_by: if prop.destination_label.trim().is_empty() {
                "Connected Agent".into()
            } else {
                prop.destination_label.clone()
            },
            status,
            stale_reason,
            cost_micro_usd: (prop.cost_ceiling_micro_usd > 0)
                .then_some(prop.cost_ceiling_micro_usd),
            wallet_proposal_id: None,
        },
        action: ProposalActionKind::Handoff {
            proposal_id: prop.proposal_id,
            proposal_hash: prop.proposal_hash.clone(),
            policy_epoch: prop.policy_epoch,
            is_handoff,
            missing_v3_binding: is_handoff && missing_v3,
            can_approve,
            can_deny,
        },
    }
}

fn build_siwa_proposal_entry(
    prop: &SiwaGrantProposal,
    live_epoch: u64,
    posture_mismatched: bool,
) -> AgentHomeProposalEntry {
    let stale_reason = if prop.policy_epoch == 0 {
        Some("Missing valid PolicyEpoch — run cloak siwa grant again.".into())
    } else if posture_mismatched || (live_epoch > 0 && prop.policy_epoch != live_epoch) {
        Some(format!(
            "Security posture changed since Epoch #{} — re-propose before approving.",
            prop.policy_epoch
        ))
    } else {
        None
    };
    let status = if stale_reason.is_some() {
        PendingProposalStatus::Stale
    } else {
        PendingProposalStatus::Pending
    };
    let actions = prop
        .allowed_actions
        .iter()
        .map(|a| a.summary())
        .collect::<Vec<_>>()
        .join(", ");
    AgentHomeProposalEntry {
        row: UnifiedProposalRow {
            id: prop.proposal_id.to_string(),
            domain_id: "agent_home_packs".into(),
            domain_title: "SIWA Agents".into(),
            title: format!("Grant access for {}", prop.agent_name),
            exact_effect: format!(
                "Allow {} (up to {} calls) after OS owner verification.",
                actions, prop.max_calls
            ),
            proposed_by: "SIWA Agent".into(),
            status,
            stale_reason,
            cost_micro_usd: None,
            wallet_proposal_id: None,
        },
        action: ProposalActionKind::SiwaGrant {
            proposal_id: prop.proposal_id,
            proposal_hash: prop.proposal_hash.clone(),
            policy_epoch: prop.policy_epoch,
            agent_name: prop.agent_name.clone(),
            can_approve: status == PendingProposalStatus::Pending,
            can_deny: prop.status == SiwaGrantProposalStatus::Pending,
        },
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
    if job.checkpoint_json.is_some() {
        parts.push("checkpoint saved".into());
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

/// Strictly side-effect-free, symlink-safe, size-bounded load of Agent Home disk state.
/// Never calls `JobJournal::open`, `PolicyEpochStore::open`, or `ProjectContextPackStore::open`
/// on corrupt files, so zero quarantine files, lockfiles, or directories are ever created on read.
pub fn load_agent_home_disk_snapshot(
    data_dir: &Path,
    stamp: AppsPostureStamp,
    apps_paused: bool,
) -> AgentHomeDiskSnapshot {
    let now = Utc::now();
    let epoch_path = data_dir.join("agent-home").join("policy-epoch.json");
    let (epoch_view, policy_epoch_error) =
        match read_bounded_json::<PolicyEpochFileView>(&epoch_path, DEFAULT_JOURNAL_MAX_BYTES) {
            Ok(Some(v))
                if v.policy_epoch > 0
                    && !v.last_dimensions.as_ref().is_some_and(|d| {
                        d.canonical_hash().ok().as_deref() == Some(v.last_posture_hash.as_str())
                    }) =>
            {
                (
                    None,
                    Some(
                        "policy-epoch.json failed postureHash integrity check (no files were \
                         modified)."
                            .into(),
                    ),
                )
            }
            Ok(opt) => (opt, None),
            Err(err) => (
                None,
                Some(format!(
                    "Could not read policy-epoch.json safely (no files were modified): {err}"
                )),
            ),
        };
    let persisted_policy_epoch = epoch_view
        .as_ref()
        .filter(|v| v.policy_epoch > 0)
        .map(|v| v.policy_epoch);
    let persisted_posture_hash = epoch_view
        .as_ref()
        .filter(|v| !v.last_posture_hash.is_empty())
        .map(|v| v.last_posture_hash.clone());
    let posture_mismatched = epoch_view
        .as_ref()
        .and_then(|v| v.last_dimensions.as_ref())
        .is_some_and(|d| {
            d.security_profile != stamp.effective_profile
                || d.offline_session_enforced != stamp.offline
                || d.apps_paused != apps_paused
        });
    let live_epoch = persisted_policy_epoch.unwrap_or(stamp.policy_epoch);

    let packs_path = data_dir.join("agent-home").join("packs.json");
    let (packs_snap, packs_error) =
        match read_bounded_json::<PacksFileSnapshot>(&packs_path, DEFAULT_JOURNAL_MAX_BYTES) {
            Ok(Some(s)) => (Some(s), None),
            Ok(None) => (None, None),
            Err(err) => (
                None,
                Some(format!(
                    "Could not read Project Context Packs safely (no files were modified): {err}"
                )),
            ),
        };
    let mut pack_proposals_by_id: BTreeMap<String, Proposal> = BTreeMap::new();
    let mut approved_proposal_ids: BTreeSet<Uuid> = BTreeSet::new();
    let packs = match packs_snap {
        Some(s) => {
            for p in s.proposals {
                if p.status == ProposalStatus::Approved {
                    approved_proposal_ids.insert(p.proposal_id);
                } else if matches!(p.status, ProposalStatus::Pending | ProposalStatus::Stale) {
                    pack_proposals_by_id.insert(p.proposal_id.to_string(), p);
                }
            }
            s.packs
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
                .collect()
        }
        None => Vec::new(),
    };

    let siwa_path = data_dir.join("siwa").join("state.json");
    let mut siwa_by_id: BTreeMap<String, SiwaGrantProposal> = BTreeMap::new();
    let siwa_error =
        match read_bounded_json::<SiwaStateSnapshot>(&siwa_path, DEFAULT_JOURNAL_MAX_BYTES) {
            Ok(Some(siwa)) => {
                for p in siwa.grant_proposals {
                    if p.status == SiwaGrantProposalStatus::Pending {
                        siwa_by_id.insert(p.proposal_id.to_string(), p);
                    }
                }
                None
            }
            Ok(None) => None,
            Err(err) => Some(format!(
                "Could not read SIWA grant store safely (no files were modified): {err}"
            )),
        };

    let mut seen_ids = BTreeSet::new();
    let mut proposals = Vec::new();
    for (id, prop) in &pack_proposals_by_id {
        if seen_ids.insert(id.clone()) {
            proposals.push(build_pack_proposal_entry(
                prop,
                live_epoch,
                persisted_posture_hash.as_deref(),
                posture_mismatched,
                now,
            ));
        }
    }
    for (id, prop) in &siwa_by_id {
        if seen_ids.insert(id.clone()) {
            proposals.push(build_siwa_proposal_entry(
                prop,
                live_epoch,
                posture_mismatched,
            ));
        }
    }

    // Only call `collect_pending_proposals` when `policy-epoch.json` is valid or absent,
    // because its internal `PolicyEpochStore::open` would quarantine a corrupted file.
    if policy_epoch_error.is_none() {
        let collected =
            collect_pending_proposals(data_dir, stamp.effective_profile, stamp.offline, live_epoch);
        for item in collected.items {
            if !seen_ids.insert(item.id.clone()) {
                continue;
            }
            let action = match cross_domain_destination(&item) {
                Some(dest) => ProposalActionKind::CrossDomainRoute {
                    dest,
                    target_id: item.target_id.clone(),
                    label: "Open",
                },
                None => ProposalActionKind::ReadOnly,
            };
            proposals.push(AgentHomeProposalEntry {
                row: UnifiedProposalRow {
                    id: item.id,
                    domain_id: canonical_domain_filter_id(&item.domain_id),
                    domain_title: item.domain_title,
                    title: item.title,
                    exact_effect: item.exact_effect,
                    proposed_by: item.proposed_by,
                    status: item.status,
                    stale_reason: item.stale_reason,
                    cost_micro_usd: item.cost_micro_usd,
                    wallet_proposal_id: None,
                },
                action,
            });
        }
    }

    let jobs_path = data_dir.join("jobs").join("journal.json");
    let current_sid = current_runtime_session_id();
    let mut abandoned_job_count = 0usize;
    let (jobs, jobs_error) =
        match read_bounded_json::<Vec<DurableJob>>(&jobs_path, DEFAULT_JOURNAL_MAX_BYTES) {
            Ok(Some(list)) => {
                let rows = list
                    .into_iter()
                    .map(|job| {
                        let abandoned = job.owner_session_id.as_deref() != Some(current_sid)
                            && matches!(job.state, JobState::Running | JobState::StopRequested);
                        if abandoned {
                            abandoned_job_count += 1;
                        }
                        let short_prefix: String = job.job_id.to_string().chars().take(8).collect();
                        let summary = summarize_durable_job(&job);
                        let updated_label = format_relative_age(job.updated_at, now);
                        let proposal_approved = job
                            .proposal_id
                            .is_some_and(|id| approved_proposal_ids.contains(&id));
                        let can_recover = is_recoverable_handoff_job(
                            &job.op_id,
                            job.state,
                            proposal_approved,
                            job.checkpoint_json.is_some(),
                        );
                        let can_request_stop = matches!(
                            job.state,
                            JobState::Running
                                | JobState::Queued
                                | JobState::Reconciling
                                | JobState::SuspendedOnSleep
                        );
                        let can_confirm_stop = matches!(
                            job.state,
                            JobState::StopRequested | JobState::StopUnconfirmed
                        );
                        AgentHomeJobEntry {
                            row: JobJournalUiRow {
                                job_id: format!("job-{short_prefix}"),
                                op_id: job.op_id,
                                state: job.state,
                                summary,
                                updated_label,
                            },
                            full_job_id: Some(job.job_id),
                            proposal_id: job.proposal_id,
                            can_recover_handoff: can_recover,
                            can_request_stop,
                            can_confirm_stop,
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
        };

    let (receipts, receipts_error) =
        match storage::reject_symlink_path(&data_dir.join("job-records")) {
            Err(err) => (
                Vec::new(),
                Some(format!(
                    "Refused symlink execution receipts directory: {err}"
                )),
            ),
            Ok(()) => match ExecutionReceiptRecord::list_verified(data_dir, 12) {
                Ok(list) => (
                    list.into_iter()
                        .map(|e| AgentHomeReceiptRow {
                            receipt_id: e.receipt.payload.receipt_id.to_string(),
                            op_id: e.receipt.payload.op_id,
                            policy_epoch: e.receipt.payload.policy_epoch,
                            verified: e.verified,
                            recorded_label: format_relative_age(e.receipt.payload.recorded_at, now),
                        })
                        .collect(),
                    None,
                ),
                Err(err) => (
                    Vec::new(),
                    Some(format!("Could not verify execution receipts: {err}")),
                ),
            },
        };

    AgentHomeDiskSnapshot {
        persisted_policy_epoch,
        policy_epoch_error,
        proposals,
        packs,
        packs_error,
        siwa_error,
        jobs,
        jobs_error,
        receipts,
        receipts_error,
        abandoned_job_count,
    }
}

fn posture_for_service(stamp: AppsPostureStamp, apps_paused: bool) -> AgentHomePosture {
    AgentHomePosture {
        policy_epoch: stamp.policy_epoch,
        service_generation: stamp.service_generation,
        effective_profile: stamp.effective_profile,
        offline: stamp.offline,
        apps_paused,
    }
}

impl WorkspaceWindow {
    pub(crate) fn trigger_agent_home_refresh(&self, cx: &mut Context<Self>) {
        let sess = self.session.read(cx).clone();
        let stamp = stamp_from_session(&sess);
        let apps_paused = sess.apps_paused;
        let Some(my_gen) = ({
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            st.agent_home_busy
                .is_none()
                .then(|| st.next_agent_home_gen())
        }) else {
            return;
        };
        let service = self.service.clone();
        cx.spawn(async move |weak, cx| {
            let snap = cx
                .background_executor()
                .spawn(async move {
                    service.with_agent_home_gate(|data_dir| {
                        load_agent_home_disk_snapshot(data_dir, stamp, apps_paused)
                    })
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.update_apps_ui(cx, |st| {
                    if st.agent_home_gen == my_gen && st.agent_home_busy.is_none() {
                        st.agent_home = snap;
                    }
                });
            });
        })
        .detach();
    }

    fn start_verified_agent_home_op(
        &mut self,
        op: VerifiedAgentHomeOp,
        busy_key: String,
        cx: &mut Context<Self>,
    ) {
        let sess = self.session.read(cx).clone();
        if sess.locked || sess.os_auth_in_progress {
            self.update_apps_ui(cx, |st| {
                st.set_notice(
                    NoticeTone::SecurityOrange,
                    if sess.locked {
                        "Unlock Cloak before approving or recovering Agent Home actions."
                    } else {
                        "Owner authentication is already in progress."
                    },
                );
            });
            return;
        }
        let stamp = stamp_from_session(&sess);
        let apps_paused = sess.apps_paused;
        let pgen_now = self.presence_request_gen;
        let has_pending = self.pending_presence_task.is_some();
        let mode = self.break_ui_mode(cx);
        let busy = {
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            st.clear_stale_agent_home_presence(pgen_now, has_pending);
            st.agent_home_busy.is_some()
        };
        if mode != BreakUiMode::Normal || busy {
            return;
        }
        let prompt = match &op {
            VerifiedAgentHomeOp::ApproveHandoff { title, .. } => {
                format!(
                    "Confirm it is you to approve handoff: {}",
                    end_truncate(title, 60)
                )
            }
            VerifiedAgentHomeOp::ApproveSiwaGrant { agent_name, .. } => {
                format!("Confirm it is you to approve SIWA grant for {agent_name}")
            }
            VerifiedAgentHomeOp::RecoverHandoff { job_short, .. } => {
                format!("Confirm it is you to recover handoff commit {job_short}")
            }
        };
        self.presence_request_gen = self.presence_request_gen.saturating_add(1);
        let my_presence_gen = self.presence_request_gen;
        let my_action_gen = {
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            st.agent_home_busy = Some(busy_key);
            st.agent_home_presence_gen = Some(my_presence_gen);
            st.set_notice(
                NoticeTone::InfoBlue,
                "Confirm your identity to authorize this Agent Home action…",
            );
            st.next_agent_home_action_gen()
        };
        self.session.update(cx, |s, cx| {
            s.os_auth_in_progress = true;
            cx.notify();
        });
        cx.notify();

        let rx = self
            .service
            .request_owner_presence_async(prompt, stamp.service_generation);
        self.pending_presence_task = Some(cx.spawn(async move |weak_self, cx| {
            let auth_res = rx.recv().await;
            let _ = weak_self.update(cx, |this, cx| {
                if this.presence_request_gen != my_presence_gen {
                    return;
                }
                this.pending_presence_task = None;
                this.refresh_all_stores(cx);
                let live_sess = this.session.read(cx).clone();
                let live_stamp = stamp_from_session(&live_sess);
                let action_matches = {
                    let st = cx
                        .default_global::<AppsSphereGlobal>()
                        .0
                        .entry_mut(&this.window_id);
                    if st.agent_home_action_gen == my_action_gen {
                        st.agent_home_presence_gen = None;
                        true
                    } else {
                        false
                    }
                };
                if !action_matches {
                    return;
                }
                let posture_changed = live_stamp.locked
                    || live_stamp.service_generation != stamp.service_generation
                    || live_stamp.policy_epoch != stamp.policy_epoch
                    || live_stamp.effective_profile != stamp.effective_profile
                    || live_stamp.offline != stamp.offline
                    || live_sess.apps_paused != apps_paused;
                if posture_changed {
                    this.update_apps_ui(cx, |st| {
                        st.agent_home_busy = None;
                        st.set_notice(
                            NoticeTone::SecurityOrange,
                            "Session or security posture changed during owner confirmation; \
                             action was not executed.",
                        );
                    });
                    return;
                }
                let presence = match auth_res {
                    Ok(Ok(presence))
                        if presence.is_verified()
                            && presence.auth_generation() == live_stamp.service_generation =>
                    {
                        presence
                    }
                    Ok(Ok(presence)) => {
                        let reason = presence
                            .reason()
                            .unwrap_or("Owner presence was not verified.")
                            .to_owned();
                        this.update_apps_ui(cx, |st| {
                            st.agent_home_busy = None;
                            st.set_notice(NoticeTone::SecurityOrange, reason);
                        });
                        return;
                    }
                    Ok(Err(err)) => {
                        this.update_apps_ui(cx, |st| {
                            st.agent_home_busy = None;
                            st.set_notice(NoticeTone::SecurityOrange, err.to_string());
                        });
                        return;
                    }
                    Err(_) => {
                        this.update_apps_ui(cx, |st| {
                            st.agent_home_busy = None;
                            st.set_notice(
                                NoticeTone::SecurityOrange,
                                "Owner authentication did not complete.",
                            );
                        });
                        return;
                    }
                };
                let service = this.service.clone();
                let my_ah_gen = cx
                    .default_global::<AppsSphereGlobal>()
                    .0
                    .entry_mut(&this.window_id)
                    .next_agent_home_gen();
                let paused_now = live_sess.apps_paused;
                let expected = posture_for_service(live_stamp, paused_now);
                cx.spawn(async move |weak2, cx| {
                    let (res, snap) = cx
                        .background_executor()
                        .spawn(async move {
                            let res =
                                service.execute_verified_agent_home_op(op, expected, &presence);
                            let snap = service.with_agent_home_gate(|dir| {
                                load_agent_home_disk_snapshot(dir, live_stamp, paused_now)
                            });
                            (res, snap)
                        })
                        .await;
                    let _ = weak2.update(cx, |this, cx| {
                        let mut applied = false;
                        this.update_apps_ui(cx, |st| {
                            if st.agent_home_action_gen != my_action_gen {
                                return;
                            }
                            applied = true;
                            st.agent_home_busy = None;
                            if st.agent_home_gen == my_ah_gen {
                                st.agent_home = snap;
                            }
                            match res {
                                Ok(msg) => {
                                    st.draft_preview = None;
                                    st.set_notice(NoticeTone::LiveGreen, msg);
                                }
                                Err(err) => st.set_notice(NoticeTone::SecurityOrange, err),
                            }
                        });
                        if applied {
                            this.refresh_all_stores(cx);
                        }
                    });
                })
                .detach();
            });
        }));
    }

    fn dispatch_simple_agent_home_op(
        &self,
        busy_key: String,
        op: AgentHomeOp,
        cx: &mut Context<Self>,
    ) {
        let sess = self.session.read(cx).clone();
        if sess.locked || sess.os_auth_in_progress {
            self.update_apps_ui(cx, |st| {
                st.set_notice(
                    NoticeTone::SecurityOrange,
                    "Unlock Cloak before modifying Agent Home items.",
                );
            });
            return;
        }
        let stamp = stamp_from_session(&sess);
        let apps_paused = sess.apps_paused;
        let pgen_now = self.presence_request_gen;
        let has_pending = self.pending_presence_task.is_some();
        let in_break = self.is_any_break_ui_active(cx);
        let (my_action_gen, my_ah_gen, ok) = {
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            st.clear_stale_agent_home_presence(pgen_now, has_pending);
            if in_break || st.agent_home_busy.is_some() {
                (0, 0, false)
            } else {
                st.agent_home_busy = Some(busy_key);
                (
                    st.next_agent_home_action_gen(),
                    st.next_agent_home_gen(),
                    true,
                )
            }
        };
        if !ok {
            return;
        }
        cx.notify();
        let service = self.service.clone();
        cx.spawn(async move |weak, cx| {
            let (res, snap) = cx
                .background_executor()
                .spawn(async move {
                    let res = service.execute_agent_home_op(op);
                    let snap = service.with_agent_home_gate(|data_dir| {
                        load_agent_home_disk_snapshot(data_dir, stamp, apps_paused)
                    });
                    (res, snap)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let mut applied = false;
                this.update_apps_ui(cx, |st| {
                    if st.agent_home_action_gen != my_action_gen {
                        return;
                    }
                    applied = true;
                    st.agent_home_busy = None;
                    if st.agent_home_gen == my_ah_gen {
                        st.agent_home = snap;
                    }
                    match res {
                        Ok(msg) => {
                            st.draft_preview = None;
                            st.set_notice(NoticeTone::InfoBlue, msg);
                        }
                        Err(err) => st.set_notice(NoticeTone::SecurityOrange, err),
                    }
                });
                if applied {
                    this.refresh_all_stores(cx);
                }
            });
        })
        .detach();
    }

    fn trigger_inspect_staged_handoff(&self, proposal_id: Uuid, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let Some(my_gen) = ({
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            st.agent_home_busy
                .is_none()
                .then(|| st.next_agent_home_inspect_gen())
        }) else {
            return;
        };
        let service = self.service.clone();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let prev = service.inspect_staged_handoff_readonly(proposal_id)?;
                    Ok::<_, String>(StagedDraftPreviewUi {
                        title: prev.title,
                        proposer: prev.proposer.label,
                        content_sha256: prev.content_sha256,
                        excerpt: end_truncate(&prev.content, 480).to_string(),
                        exact_effect: prev.proposal.exact_effect,
                        has_v3_binding: prev.proposal.approval_binding_v3.is_some(),
                    })
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let locked_now = this.session.read(cx).locked;
                let in_break = this.is_any_break_ui_active(cx);
                this.update_apps_ui(cx, |st| {
                    if st.agent_home_inspect_gen != my_gen || locked_now || in_break {
                        return;
                    }
                    match res {
                        Ok(prev) => st.draft_preview = Some(prev),
                        Err(err) => st.set_notice(NoticeTone::SecurityOrange, err),
                    }
                });
            });
        })
        .detach();
    }

    pub(super) fn render_agent_home_tab(
        &self,
        ui: &AppsUiState,
        stamp: AppsPostureStamp,
        os_auth_in_progress: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let wallet_items = self.inbox.read(cx).items.clone();
        let posture_hash =
            compute_posture_hash(stamp.effective_profile, stamp.offline, sess.policy_epoch);
        let snap = &ui.agent_home;

        let break_mode = self.break_ui_mode(cx);
        let (all_proposals, packs, jobs, receipts) = match break_mode {
            BreakUiMode::Normal => {
                let mut seen = BTreeSet::new();
                let mut props = Vec::new();
                for w in &wallet_items {
                    let id = format!("wallet-{}", w.proposal_id);
                    if seen.insert(id.clone()) {
                        props.push(wallet_proposal_entry(id, w));
                    }
                }
                for entry in &snap.proposals {
                    if seen.insert(entry.row.id.clone()) {
                        props.push(entry.clone());
                    }
                }
                (
                    props,
                    snap.packs.clone(),
                    snap.jobs.clone(),
                    snap.receipts.clone(),
                )
            }
            BreakUiMode::Empty => (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
            mode => (
                build_unified_proposals(mode, sess.policy_epoch, stamp.offline)
                    .into_iter()
                    .map(|row| AgentHomeProposalEntry {
                        row,
                        action: ProposalActionKind::ReadOnly,
                    })
                    .collect(),
                build_context_packs(mode),
                build_job_journal_rows(mode)
                    .into_iter()
                    .map(|row| AgentHomeJobEntry {
                        row,
                        full_job_id: None,
                        proposal_id: None,
                        can_recover_handoff: false,
                        can_request_stop: false,
                        can_confirm_stop: false,
                    })
                    .collect(),
                Vec::new(),
            ),
        };

        let filtered: Rc<Vec<AgentHomeProposalEntry>> = Rc::new(
            all_proposals
                .into_iter()
                .filter(|p| {
                    ui.selected_domain_filter
                        .as_deref()
                        .is_none_or(|d| p.row.domain_id == d)
                })
                .collect(),
        );
        let filtered_len = filtered.len();
        let filtered_for_list = Rc::clone(&filtered);
        let locked = sess.locked;
        let can_mutate = !locked
            && !os_auth_in_progress
            && break_mode == BreakUiMode::Normal
            && ui.agent_home_busy.is_none();
        let empty_title = if ui.selected_domain_filter.is_some() {
            "No proposals in this domain"
        } else {
            "No pending proposals"
        };
        let store_epoch_note = snap
            .persisted_policy_epoch
            .filter(|&e| e != sess.policy_epoch)
            .map(|e| format!(" · Store Epoch {e}"))
            .unwrap_or_default();

        v_scroll("agent-home-tab-scroll")
            .child(
                settings_group("agent-home-policy-epoch-group", cx)
                    .child(adaptive_row(
                        format!(
                            "PolicyEpoch {}{store_epoch_note} · Gen {} · Accounting Rev {}",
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
                        row_wrap()
                            .gap_1()
                            .child(act_btn(
                                "agent-home-refresh-btn",
                                "Refresh",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.trigger_agent_home_refresh(cx);
                                }),
                            ))
                            .child(act_btn(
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
                            )),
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
                                    "ApprovalBindingV3 (schema v{}) · Canonical RFC 8785 JCS \
                                     Execution Revalidation",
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
                                     ModifySecurityPosture. Any epoch drift invalidates pending \
                                     approvals automatically.",
                                    cx,
                                )),
                        )
                    }),
            )
            .when_some(
                (break_mode == BreakUiMode::Normal)
                    .then(|| snap.policy_epoch_error.clone())
                    .flatten(),
                |el, msg| el.child(notice_banner(NoticeTone::SecurityOrange, msg, None, cx)),
            )
            .when_some(
                (break_mode == BreakUiMode::Normal)
                    .then(|| snap.siwa_error.clone())
                    .flatten(),
                |el, msg| el.child(notice_banner(NoticeTone::SecurityOrange, msg, None, cx)),
            )
            .child(header_bar(
                format!(
                    "Unified Proposals Inbox ({} across {} domains)",
                    human_plural(filtered_len, "proposal", "proposals"),
                    ALL_MCP_DOMAINS.len()
                ),
                Some(
                    "Virtualized feed across all 19 MCP domains · wallet proposals route to \
                     Lock #2 review."
                        .into(),
                ),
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
                        toggle_btn(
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
            .when_some(ui.draft_preview.clone(), |el, prev| {
                el.child(render_draft_preview_card(prev, cx))
            })
            .child(list_or_notice(
                filtered_len == 0,
                empty_title,
                "Staged agent proposals across all 19 MCP domains appear here for owner review.",
                cx,
                |cx| {
                    virtual_list_frame(
                        "agent-home-proposals-virtual-box",
                        260.0,
                        uniform_list(
                            "agent-home-proposals-uniform-list",
                            filtered_len,
                            cx.processor(move |_this, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .map(|ix| {
                                        let entry = &filtered_for_list[ix];
                                        render_proposal_row(ix, entry, locked, can_mutate, cx)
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
            .when_some(
                (break_mode == BreakUiMode::Normal)
                    .then(|| snap.packs_error.clone())
                    .flatten(),
                |el, msg| el.child(notice_banner(NoticeTone::SecurityOrange, msg, None, cx)),
            )
            .child(render_context_packs_group(&packs, cx))
            .child(header_bar(
                format!(
                    "Job Journal & Handoff Recovery ({})",
                    human_plural(jobs.len(), "job", "jobs")
                ),
                Some(
                    "Strictly read-only inspection — listing jobs never mutates live records \
                     into recovery states."
                        .into(),
                ),
                (break_mode == BreakUiMode::Normal && snap.abandoned_job_count > 0).then(|| {
                    let count = snap.abandoned_job_count;
                    btn(
                        "ah-reconcile-abandoned-btn",
                        format!("Mark {count} Abandoned for Recovery"),
                        Btn::Ghost,
                        !can_mutate,
                        cx.listener(|this, _, _, cx| {
                            this.dispatch_simple_agent_home_op(
                                "reconcile".into(),
                                AgentHomeOp::ReconcileAbandonedJobs,
                                cx,
                            );
                        }),
                    )
                    .into_any_element()
                }),
                cx,
            ))
            .when_some(
                (break_mode == BreakUiMode::Normal)
                    .then(|| snap.jobs_error.clone())
                    .flatten(),
                |el, msg| el.child(notice_banner(NoticeTone::SecurityOrange, msg, None, cx)),
            )
            .child(self.render_job_journal_group(&jobs, can_mutate, break_mode, cx))
            .child(section_sub(
                format!(
                    "Verified Execution Receipts ({})",
                    human_plural(receipts.len(), "receipt", "receipts")
                ),
                "Ed25519-signed execution receipts verified read-only from disk.",
                cx,
            ))
            .when_some(
                (break_mode == BreakUiMode::Normal)
                    .then(|| snap.receipts_error.clone())
                    .flatten(),
                |el, msg| el.child(notice_banner(NoticeTone::SecurityOrange, msg, None, cx)),
            )
            .child(render_receipts_group(&receipts, cx))
    }

    fn render_job_journal_group(
        &self,
        jobs: &[AgentHomeJobEntry],
        can_mutate: bool,
        mode: BreakUiMode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows: Vec<AnyElement> = jobs
            .iter()
            .map(|entry| {
                let j = &entry.row;
                let state = job_state_label(j.state);
                let mut right = row_wrap()
                    .gap_1()
                    .items_center()
                    .child(quiet_value(format!("{state} · {}", j.updated_label), cx));
                if mode == BreakUiMode::Normal {
                    if entry.can_recover_handoff
                        && let Some(pid) = entry.proposal_id
                    {
                        let short = j.job_id.clone();
                        right = right.child(btn(
                            format!("ah-recover-{short}"),
                            "Recover",
                            Btn::Primary,
                            !can_mutate,
                            cx.listener(move |this, _, _, cx| {
                                this.start_verified_agent_home_op(
                                    VerifiedAgentHomeOp::RecoverHandoff {
                                        proposal_id: pid,
                                        job_short: short.clone(),
                                    },
                                    format!("recover-{pid}"),
                                    cx,
                                );
                            }),
                        ));
                    }
                    if let Some(full_id) = entry.full_job_id {
                        if entry.can_confirm_stop {
                            right = right.child(btn(
                                format!("ah-confirm-stop-{}", j.job_id),
                                "Confirm Stop",
                                Btn::Ghost,
                                !can_mutate,
                                cx.listener(move |this, _, _, cx| {
                                    this.dispatch_simple_agent_home_op(
                                        format!("stop-{full_id}"),
                                        AgentHomeOp::ConfirmJobStop { job_id: full_id },
                                        cx,
                                    );
                                }),
                            ));
                        } else if entry.can_request_stop {
                            right = right.child(btn(
                                format!("ah-stop-{}", j.job_id),
                                "Stop",
                                Btn::Ghost,
                                !can_mutate,
                                cx.listener(move |this, _, _, cx| {
                                    this.dispatch_simple_agent_home_op(
                                        format!("stop-{full_id}"),
                                        AgentHomeOp::RequestJobStop { job_id: full_id },
                                        cx,
                                    );
                                }),
                            ));
                        }
                    }
                }
                row_sub(
                    format!("{} · {}", j.job_id, j.op_id),
                    j.summary.clone(),
                    right,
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
}

fn wallet_proposal_entry(id: String, w: &InboxProposalRef) -> AgentHomeProposalEntry {
    AgentHomeProposalEntry {
        row: UnifiedProposalRow {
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
        },
        action: ProposalActionKind::Wallet,
    }
}

fn render_draft_preview_card(
    prev: StagedDraftPreviewUi,
    cx: &mut Context<WorkspaceWindow>,
) -> impl IntoElement {
    let binding_label = if prev.has_v3_binding {
        "ApprovalBindingV3 attached"
    } else {
        "Legacy pre-V3 draft (re-rehearse before approving)"
    };
    v_flex()
        .id("agent-home-draft-preview")
        .p_3()
        .gap_1p5()
        .rounded(px(10.))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(section_heading_xs(format!(
                    "Staged Handoff Preview: {}",
                    prev.title
                )))
                .child(act_btn(
                    "ah-close-draft-preview",
                    "Close",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.update_apps_ui(cx, |st| st.draft_preview = None);
                    }),
                )),
        )
        .child(quiet_value(
            format!(
                "By {} · sha256:{} · {binding_label}",
                prev.proposer,
                middle_truncate(&prev.content_sha256, 20)
            ),
            cx,
        ))
        .child(quiet_value(prev.exact_effect, cx))
        .child(div().text_xs().child(prev.excerpt))
}

fn render_proposal_row(
    ix: usize,
    entry: &AgentHomeProposalEntry,
    locked: bool,
    can_mutate: bool,
    cx: &mut Context<WorkspaceWindow>,
) -> AnyElement {
    let prop = &entry.row;
    let cost = prop
        .cost_micro_usd
        .map(format_usd_micros)
        .unwrap_or_else(|| "No spend".into());
    let status = proposal_status_label(prop.status);
    let sub = prop.stale_reason.as_deref().unwrap_or(&prop.exact_effect);
    let mut right = h_flex()
        .gap_1()
        .items_center()
        .child(quiet_value(format!("{status} · {cost}"), cx));

    match entry.action.clone() {
        ProposalActionKind::Wallet => {
            if let Some(proposal_id) = prop.wallet_proposal_id.clone() {
                right = right.child(btn(
                    format!("ah-open-wallet-{proposal_id}"),
                    "Review",
                    Btn::Primary,
                    locked,
                    cx.listener(move |this, _, window, cx| {
                        this.open_proposal_review(&proposal_id, window, cx);
                    }),
                ));
            }
        }
        ProposalActionKind::Handoff {
            proposal_id,
            proposal_hash,
            policy_epoch,
            is_handoff,
            missing_v3_binding,
            can_approve,
            can_deny,
        } => {
            let short = proposal_id.simple().to_string();
            if is_handoff {
                right = right.child(btn(
                    format!("ah-inspect-{short}"),
                    "Inspect",
                    Btn::Ghost,
                    locked,
                    cx.listener(move |this, _, _, cx| {
                        this.trigger_inspect_staged_handoff(proposal_id, cx);
                    }),
                ));
            }
            if missing_v3_binding {
                right = right.child(btn(
                    format!("ah-upgrade-v3-{short}"),
                    "Re-rehearse (V3)",
                    Btn::Primary,
                    !can_mutate,
                    cx.listener(move |this, _, _, cx| {
                        this.dispatch_simple_agent_home_op(
                            format!("upgrade-{proposal_id}"),
                            AgentHomeOp::UpgradeLegacyHandoff { proposal_id },
                            cx,
                        );
                    }),
                ));
            } else if can_approve {
                let title = prop.title.clone();
                right = right.child(btn(
                    format!("ah-approve-{short}"),
                    "Approve",
                    Btn::Primary,
                    !can_mutate,
                    cx.listener(move |this, _, _, cx| {
                        this.start_verified_agent_home_op(
                            VerifiedAgentHomeOp::ApproveHandoff {
                                proposal_id,
                                expected_proposal_hash: proposal_hash.clone(),
                                expected_policy_epoch: policy_epoch,
                                title: title.clone(),
                            },
                            format!("approve-{proposal_id}"),
                            cx,
                        );
                    }),
                ));
            }
            if can_deny {
                right = right.child(btn(
                    format!("ah-decline-{short}"),
                    "Decline",
                    Btn::Danger,
                    !can_mutate,
                    cx.listener(move |this, _, _, cx| {
                        this.dispatch_simple_agent_home_op(
                            format!("deny-{proposal_id}"),
                            AgentHomeOp::DenyHandoff { proposal_id },
                            cx,
                        );
                    }),
                ));
            }
        }
        ProposalActionKind::SiwaGrant {
            proposal_id,
            proposal_hash,
            policy_epoch,
            agent_name,
            can_approve,
            can_deny,
        } => {
            let short = proposal_id.simple().to_string();
            if can_approve {
                let name = agent_name.clone();
                right = right.child(btn(
                    format!("ah-siwa-approve-{short}"),
                    "Approve",
                    Btn::Primary,
                    !can_mutate,
                    cx.listener(move |this, _, _, cx| {
                        this.start_verified_agent_home_op(
                            VerifiedAgentHomeOp::ApproveSiwaGrant {
                                proposal_id,
                                expected_proposal_hash: proposal_hash.clone(),
                                expected_policy_epoch: policy_epoch,
                                agent_name: name.clone(),
                            },
                            format!("siwa-{proposal_id}"),
                            cx,
                        );
                    }),
                ));
            }
            if can_deny {
                right = right.child(btn(
                    format!("ah-siwa-decline-{short}"),
                    "Decline",
                    Btn::Danger,
                    !can_mutate,
                    cx.listener(move |this, _, _, cx| {
                        this.dispatch_simple_agent_home_op(
                            format!("siwa-deny-{proposal_id}"),
                            AgentHomeOp::DenySiwaGrant { proposal_id },
                            cx,
                        );
                    }),
                ));
            }
        }
        ProposalActionKind::CrossDomainRoute {
            dest,
            target_id,
            label,
        } => {
            right = right.child(act_btn(
                format!("ah-open-domain-{ix}"),
                label,
                Btn::Ghost,
                cx.listener(move |this, _, window, cx| {
                    if matches!(
                        dest,
                        CloakDestination::Local {
                            sub: LocalSubRoute::Notebooks
                        }
                    ) {
                        this.stage_pending_notebook_target(target_id.clone(), cx);
                    }
                    this.navigate_destination(dest.clone(), window, cx);
                }),
            ));
        }
        ProposalActionKind::ReadOnly => {}
    }

    vlist_row(
        ("ah-prop-row", ix),
        58.0,
        cx.theme().border,
        format!(
            "[{}] {} ({})",
            prop.domain_title,
            end_truncate(&prop.title, 42),
            middle_truncate(&prop.id, 14)
        ),
        Some(
            format!(
                "{} · {}",
                end_truncate(&prop.proposed_by, 20),
                end_truncate(sub, 50)
            )
            .into(),
        ),
        right,
        cx,
    )
    .into_any_element()
}

fn job_state_label(state: JobState) -> &'static str {
    match state {
        JobState::Drafted => "Drafted",
        JobState::Rehearsing => "Rehearsing",
        JobState::AwaitingApproval => "Awaiting approval",
        JobState::Queued => "Queued",
        JobState::Running => "Running",
        JobState::StopRequested => "Stopping",
        JobState::Stopped => "Stopped",
        JobState::StopUnconfirmed => "Stop unconfirmed",
        JobState::SuspendedOnSleep => "Suspended on sleep",
        JobState::Reconciling => "Needs recovery",
        JobState::Completed => "Completed",
        JobState::PartialCompleted => "Partial (recoverable)",
        JobState::Failed => "Failed",
        JobState::Cancelled => "Cancelled",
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

fn render_receipts_group(receipts: &[AgentHomeReceiptRow], cx: &App) -> impl IntoElement {
    let rows = receipts
        .iter()
        .map(|r| {
            let badge = if r.verified {
                "Verified"
            } else {
                "Invalid signature"
            };
            kv_sub(
                format!("{} · {}", middle_truncate(&r.receipt_id, 16), r.op_id),
                format!("PolicyEpoch {} · {}", r.policy_epoch, badge),
                r.recorded_label.clone(),
                cx,
            )
        })
        .collect();
    maybe_group_rows(
        "agent-home-receipts",
        "No execution receipts recorded yet.",
        rows,
        cx,
    )
}
