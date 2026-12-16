//! Dev-only `/break-ui` preview fixtures for Connected Apps, Agent Home (19 MCP domains),
//! Project Context Packs, side-effect-free Job Journal, and Virtualized Live Activity.
//!
//! Honesty contract: `BreakUiMode::Normal` NEVER fabricates proposals, packs, jobs, leases,
//! grants, or activity events. Synthetic fixtures appear strictly in explicit preview modes
//! (`BreakUiMode::One`, `WorstCase`, `Huge`).

use super::state::{PermissionGrantUiRow, RemoteLeaseUiRow};
use cloak_core::agent_home::JobState;
use cloak_core::app_platform::PendingProposalStatus;
use cloak_core::permissions::{ContextPermissionScope, PermissionDuration};
use cloak_ui_kit::BreakUiMode;
use std::collections::BTreeSet;

/// All 19 canonical Agent Home MCP domains (17 core + Zama + Arcium Blackthorn).
pub const ALL_MCP_DOMAINS: &[(&str, &str)] = &[
    ("core_context", "Core Context"),
    ("taskmarket", "Taskmarket"),
    ("science_bio_mol", "Bio & Molecule"),
    ("notebooks", "Notebooks"),
    ("local_ai", "Local AI"),
    ("agent_home_packs", "Agent Home Packs"),
    ("imd", "IMD Swarm"),
    ("arkhai", "Arkhai SCM"),
    ("pearl", "Pearl"),
    ("regents_work", "Regents Work"),
    ("malibu", "Malibu"),
    ("yukon", "Yukon"),
    ("poidh", "POIDH"),
    ("darkbloom", "Darkbloom"),
    ("model_swarm", "Model Swarm"),
    ("antseed", "Antseed"),
    ("aztec_zkmoney", "Aztec zk.money"),
    ("zama", "Zama"),
    ("blackthorn", "Blackthorn"),
];

#[derive(Debug, Clone)]
pub struct UnifiedProposalRow {
    pub id: String,
    pub domain_id: String,
    pub domain_title: String,
    pub title: String,
    pub exact_effect: String,
    pub proposed_by: String,
    pub status: PendingProposalStatus,
    pub stale_reason: Option<String>,
    pub cost_micro_usd: Option<u64>,
    pub wallet_proposal_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ContextPackUiRow {
    pub id: String,
    pub title: String,
    pub version: u64,
    pub sha256: String,
    pub handoff_count: usize,
    pub scopes_summary: String,
}

#[derive(Debug, Clone)]
pub struct JobJournalUiRow {
    pub job_id: String,
    pub op_id: String,
    pub state: JobState,
    pub summary: String,
    pub updated_label: String,
}

#[derive(Debug, Clone)]
pub struct LiveActivityRow {
    pub seq: u64,
    pub category: &'static str,
    pub source: String,
    pub title: String,
    pub detail: String,
    pub outcome: &'static str,
    pub timestamp_label: String,
}

pub fn preview_remote_leases(
    mode: BreakUiMode,
    dismissed: &BTreeSet<String>,
) -> Vec<RemoteLeaseUiRow> {
    let items = match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![RemoteLeaseUiRow {
            id: "rmcp-preview-01".into(),
            label: "Preview Cloud Hermes Runner".into(),
            token_prefix: "cloak-rmcp-7f2a…".into(),
            remaining_minutes: 42,
            allowed_tool_count: 5,
            call_count: 19,
            secrets_redacted: 2,
        }],
        BreakUiMode::WorstCase | BreakUiMode::Huge => vec![
            RemoteLeaseUiRow {
                id: "rmcp-worst-01".into(),
                label: "enterprise-eu-automated-release-orchestrator-unbreakable-runner-01".into(),
                token_prefix: "cloak-rmcp-ffff9999…".into(),
                remaining_minutes: 5,
                allowed_tool_count: 14,
                call_count: 9_842,
                secrets_redacted: 47,
            },
            RemoteLeaseUiRow {
                id: "rmcp-preview-01".into(),
                label: "Preview Cloud Hermes Runner".into(),
                token_prefix: "cloak-rmcp-7f2a…".into(),
                remaining_minutes: 42,
                allowed_tool_count: 5,
                call_count: 19,
                secrets_redacted: 2,
            },
        ],
    };
    items
        .into_iter()
        .filter(|l| !dismissed.contains(&l.id))
        .collect()
}

pub fn preview_perm_grants(
    mode: BreakUiMode,
    dismissed: &BTreeSet<String>,
) -> Vec<PermissionGrantUiRow> {
    let items = match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![PermissionGrantUiRow {
            id: "grant-preview-01".into(),
            app_name: "Claude Code".into(),
            scope: ContextPermissionScope::ReadLibraryFiles,
            duration: PermissionDuration::OneHour,
            remaining_uses: Some(12),
            budget_label: "$2.50 remaining".into(),
        }],
        BreakUiMode::WorstCase | BreakUiMode::Huge => vec![
            PermissionGrantUiRow {
                id: "grant-worst-01".into(),
                app_name: "UnbreakableLongThirdPartyCodingAgentWorkspaceRunnerApp-v2026.12".into(),
                scope: ContextPermissionScope::ReadLibraryFiles,
                duration: PermissionDuration::Once,
                remaining_uses: Some(1),
                budget_label: "$999,999.99 remaining".into(),
            },
            PermissionGrantUiRow {
                id: "grant-preview-02".into(),
                app_name: "Hermes".into(),
                scope: ContextPermissionScope::ReadProjects,
                duration: PermissionDuration::UntilRevoked,
                remaining_uses: None,
                budget_label: "Local $0".into(),
            },
        ],
    };
    items
        .into_iter()
        .filter(|g| !dismissed.contains(&g.id))
        .collect()
}

/// Synthetic cross-domain proposals strictly for explicit dev preview modes (`Normal`/`Empty` = empty).
pub fn build_unified_proposals(
    mode: BreakUiMode,
    policy_epoch: u64,
    offline: bool,
) -> Vec<UnifiedProposalRow> {
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![UnifiedProposalRow {
            id: "prop-one-1".into(),
            domain_id: "agent_home_packs".into(),
            domain_title: "Agent Home Packs".into(),
            title: "Commit handoff summary to Juniper Pottery pack".into(),
            exact_effect: "Write 1 owner-only markdown handoff (0600, no overwrites).".into(),
            proposed_by: "Claude Code".into(),
            status: PendingProposalStatus::Pending,
            stale_reason: None,
            cost_micro_usd: None,
            wallet_proposal_id: None,
        }],
        BreakUiMode::WorstCase => vec![
            UnifiedProposalRow {
                id: "prop-wc-1".into(),
                domain_id: "taskmarket".into(),
                domain_title: "Taskmarket".into(),
                title: "Aleksandra Wiśniewska-Kowalczyk · Submit benchmark verification bundle #9948271".into(),
                exact_effect: concat!(
                    "Upload redacted archive ",
                    "(sha256:9f4e2a8c7d10b4c6f891a2e554d0c7e138b6a192e5f0d8a3c4b712e904a6c11f) ",
                    "to Taskmarket"
                )
                .into(),
                proposed_by: "bartholomew.fitzgerald@northwind-industries-holdings.example.com".into(),
                status: if offline { PendingProposalStatus::Stale } else { PendingProposalStatus::Pending },
                stale_reason: offline.then(|| "Strict Offline Session active — external submission blocked.".into()),
                cost_micro_usd: Some(4_950_000),
                wallet_proposal_id: None,
            },
            UnifiedProposalRow {
                id: "prop-wc-2".into(),
                domain_id: "aztec_zkmoney".into(),
                domain_title: "Aztec zk.money".into(),
                title: "Jo · Shielded note reconciliation (PolicyEpoch mismatch)".into(),
                exact_effect: "Re-prepare shielded approval under current policy epoch.".into(),
                proposed_by: "Hermes (Remote MCP Lease)".into(),
                status: PendingProposalStatus::Stale,
                stale_reason: Some(format!("Prepared under stale policy epoch; current epoch is {policy_epoch}.")),
                cost_micro_usd: Some(25_000_001),
                wallet_proposal_id: None,
            },
            UnifiedProposalRow {
                id: "prop-wc-3".into(),
                domain_id: "science_bio_mol".into(),
                domain_title: "Bio & Molecule".into(),
                title: "Stage BioEmu2-MLX conformational ensemble to local draft room (日本語ラボ)".into(),
                exact_effect: "Local draft room only · Rights interpretation not computed by Cloak.".into(),
                proposed_by: "marimo Notebook Agent".into(),
                status: PendingProposalStatus::Pending,
                stale_reason: None,
                cost_micro_usd: None,
                wallet_proposal_id: None,
            },
        ],
        BreakUiMode::Huge => (0..1_020usize)
            .map(|i| {
                let (dom_id, dom_title) = ALL_MCP_DOMAINS[i % ALL_MCP_DOMAINS.len()];
                let stale = offline || (i % 19 == 0);
                UnifiedProposalRow {
                    id: format!("prop-huge-{i:04}"),
                    domain_id: dom_id.into(),
                    domain_title: dom_title.into(),
                    title: format!("{dom_title} proposal #{:04} · review staged effect", i + 1),
                    exact_effect: format!(
                        "Canonical JCS digest bound to policy epoch {policy_epoch} (0 unapproved writes)."
                    ),
                    proposed_by: if i % 2 == 0 { "Claude Code" } else { "Hermes" }.into(),
                    status: if stale {
                        PendingProposalStatus::Stale
                    } else {
                        PendingProposalStatus::Pending
                    },
                    stale_reason: stale.then(|| "Policy epoch or offline posture requires re-check.".into()),
                    cost_micro_usd: (i % 4 == 0).then_some(((i as u64 % 25) + 1) * 50_000),
                    wallet_proposal_id: None,
                }
            })
            .collect(),
    }
}

/// Preview Context Packs strictly for explicit dev preview modes (`Normal`/`Empty` = empty).
pub fn build_context_packs(mode: BreakUiMode) -> Vec<ContextPackUiRow> {
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![ContextPackUiRow {
            id: "pack-juniper".into(),
            title: "Juniper Pottery".into(),
            version: 3,
            sha256: "sha256:4a9c71e2b8f014c9d3a108f2e6b7c5412a8e910f4c3d7b21a5e8f01c2d4a9b10"
                .into(),
            handoff_count: 1,
            scopes_summary: "ReadProjects · WritePackHandoffs".into(),
        }],
        BreakUiMode::WorstCase | BreakUiMode::Huge => vec![
            ContextPackUiRow {
                id: "pack-juniper".into(),
                title: "Juniper Pottery Workshop · Aleksandra Wiśniewska-Kowalczyk".into(),
                version: 4,
                sha256: "sha256:4a9c71e2b8f014c9d3a108f2e6b7c5412a8e910f4c3d7b21a5e8f01c2d4a9b10"
                    .into(),
                handoff_count: 3,
                scopes_summary: "ReadProjects · ReadPackHandoffs · WritePackHandoffs".into(),
            },
            ContextPackUiRow {
                id: "pack-gpui".into(),
                title: "Regents Cloak Desktop Rebuild".into(),
                version: 11,
                sha256: "sha256:9c18d4e07f5a3b2c1d8e6f4a0921b3c7d5e8f1a203b4c6d8e9f0123456789abc"
                    .into(),
                handoff_count: 7,
                scopes_summary: "ReadLibraryFiles · ReadProjects · OperateLocalAi".into(),
            },
        ],
    }
}

/// Preview Job Journal rows strictly for explicit dev preview modes (`Normal`/`Empty` = empty).
pub fn build_job_journal_rows(mode: BreakUiMode) -> Vec<JobJournalUiRow> {
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![JobJournalUiRow {
            job_id: "job-9a01c4".into(),
            op_id: "agent_home.handoff.commit".into(),
            state: JobState::Completed,
            summary: "Handoff committed + Ed25519 receipt sealed (verified on disk).".into(),
            updated_label: "10m ago".into(),
        }],
        BreakUiMode::WorstCase | BreakUiMode::Huge => vec![
            JobJournalUiRow {
                job_id: "job-9a01c4".into(),
                op_id: "agent_home.handoff.commit".into(),
                state: JobState::Completed,
                summary: "Handoff committed + Ed25519 receipt sealed (verified on disk).".into(),
                updated_label: "10m ago".into(),
            },
            JobJournalUiRow {
                job_id: "job-7b22f0".into(),
                op_id: "agent_home.handoff.commit".into(),
                state: JobState::PartialCompleted,
                summary: "Artifact written on disk; receipt seal ready for idempotent recovery."
                    .into(),
                updated_label: "1h ago".into(),
            },
            JobJournalUiRow {
                job_id: "job-4e88d1".into(),
                op_id: "local_ai.lora.plan".into(),
                state: JobState::Queued,
                summary: "Awaiting owner review before starting local MLX run.".into(),
                updated_label: "2h ago".into(),
            },
        ],
    }
}

/// Synthetic Live Activity rows strictly for explicit dev preview modes (`Normal`/`Empty` = empty).
pub fn build_extra_activity_rows(mode: BreakUiMode, base_seq: u64) -> Vec<LiveActivityRow> {
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![LiveActivityRow {
            seq: base_seq + 1,
            category: "Firewall",
            source: "Claude Code".into(),
            title: "Privacy Shield rewrote 2 personal details before upstream send".into(),
            detail: "Rehydrated locally on reply; 0 secrets exposed.".into(),
            outcome: "Masked",
            timestamp_label: "Just now".into(),
        }],
        BreakUiMode::WorstCase => vec![
            LiveActivityRow {
                seq: base_seq + 1,
                category: "Firewall",
                source:
                    "Aleksandra Wiśniewska-Kowalczyk · bartholomew.fitzgerald@northwind.example"
                        .into(),
                title: "Blocked Stripe live key + AWS access key before leaving localhost:8742"
                    .into(),
                detail: "0 bytes transmitted upstream · Automatic secret blocking active.".into(),
                outcome: "Blocked",
                timestamp_label: "2m ago".into(),
            },
            LiveActivityRow {
                seq: base_seq + 2,
                category: "MCP",
                source: "Hermes (Remote MCP Lease cloak-rmcp-7f2a…)".into(),
                title: "Denied cloak_tm_propose_action (not in remote explicit allowlist)".into(),
                detail: "MCP Authz matrix enforces remoteAllowedByDefault=false.".into(),
                outcome: "Denied",
                timestamp_label: "14m ago".into(),
            },
            LiveActivityRow {
                seq: base_seq + 3,
                category: "Lifecycle",
                source: "Cloak Host".into(),
                title: "Hard-locked review session and cleared owned clipboard secret on sleep"
                    .into(),
                detail: "Fresh presence snapshot required before resuming custody actions.".into(),
                outcome: "Locked",
                timestamp_label: "1h ago".into(),
            },
        ],
        BreakUiMode::Huge => {
            let cats = ["Firewall", "MCP", "Proposals", "Lifecycle"];
            let sources = [
                "Claude Code",
                "Hermes",
                "OpenCode",
                "Codex",
                "Aider",
                "Zed",
                "Cloak Host",
            ];
            let outcomes = ["Allowed", "Masked", "Blocked", "Logged"];
            (0..1_080usize)
                .map(|i| LiveActivityRow {
                    seq: base_seq + (i as u64) + 1,
                    category: cats[i % cats.len()],
                    source: sources[i % sources.len()].into(),
                    title: format!(
                        "Virtualized ledger event #{:04} · {} inspection",
                        i + 1,
                        cats[i % cats.len()]
                    ),
                    detail: format!(
                        "127.0.0.1:8742 · redaction verified · policy seq {}",
                        base_seq + i as u64 + 1
                    ),
                    outcome: outcomes[i % outcomes.len()],
                    timestamp_label: format!("{}m ago", i + 1),
                })
                .collect()
        }
    }
}
