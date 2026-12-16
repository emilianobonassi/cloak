//! Dev-only `/break-ui` worst-case fixtures for Connected Apps, Agent Home (17+ MCP domains),
//! Project Context Packs, side-effect-free Job Journal, and Virtualized Live Activity.

use cloak_core::agent_home::JobState;
use cloak_core::app_platform::PendingProposalStatus;
use cloak_ui_kit::BreakUiMode;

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

pub fn build_unified_proposals(
    mode: BreakUiMode,
    policy_epoch: u64,
    offline: bool,
) -> Vec<UnifiedProposalRow> {
    match mode {
        BreakUiMode::Empty => Vec::new(),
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
                title: "Aleksandra Wiśniewska-Kowalczyk · Submit benchmark verification bundle for task #9948271".into(),
                exact_effect: concat!(
                    "Upload redacted deliverable archive ",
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
        BreakUiMode::Normal => vec![
            UnifiedProposalRow {
                id: "prop-tm-1".into(),
                domain_id: "taskmarket".into(),
                domain_title: "Taskmarket".into(),
                title: "Stage clean-room submission for Rust parser task".into(),
                exact_effect: "Run narrow checks & prepare redacted submission zip (0 secrets found).".into(),
                proposed_by: "Claude Code".into(),
                status: if offline { PendingProposalStatus::Stale } else { PendingProposalStatus::Pending },
                stale_reason: offline.then(|| "Strict Offline Session active.".into()),
                cost_micro_usd: Some(750_000),
                wallet_proposal_id: None,
            },
            UnifiedProposalRow {
                id: "prop-pack-1".into(),
                domain_id: "agent_home_packs".into(),
                domain_title: "Agent Home Packs".into(),
                title: "Commit handoff artifact to Juniper Pottery pack".into(),
                exact_effect: "Write non-overwriting 0600 handoff file + Ed25519 signed receipt.".into(),
                proposed_by: "Hermes".into(),
                status: PendingProposalStatus::Pending,
                stale_reason: None,
                cost_micro_usd: None,
                wallet_proposal_id: None,
            },
            UnifiedProposalRow {
                id: "prop-nb-1".into(),
                domain_id: "notebooks".into(),
                domain_title: "Notebooks".into(),
                title: "Cell edit in q4-forecast.py (local reversible)".into(),
                exact_effect: "Update cell #4 rolling median calculation; source-only default kept.".into(),
                proposed_by: "OpenCode".into(),
                status: PendingProposalStatus::Pending,
                stale_reason: None,
                cost_micro_usd: None,
                wallet_proposal_id: None,
            },
            UnifiedProposalRow {
                id: "prop-pearl-1".into(),
                domain_id: "pearl".into(),
                domain_title: "Pearl".into(),
                title: "Enterprise EU batch evaluation (8 prompts)".into(),
                exact_effect: "Pin strictly to inference-eu.pearlresearch.ai; cap $0.40.".into(),
                proposed_by: "Codex".into(),
                status: if offline { PendingProposalStatus::Stale } else { PendingProposalStatus::Pending },
                stale_reason: offline.then(|| "Strict Offline Session active.".into()),
                cost_micro_usd: Some(400_000),
                wallet_proposal_id: None,
            },
            UnifiedProposalRow {
                id: "prop-bt-1".into(),
                domain_id: "blackthorn".into(),
                domain_title: "Blackthorn".into(),
                title: "Verify Arcium 3-party MPC policy refresh".into(),
                exact_effect: "Cross-check policy SHA-256 against Sigstore Rekor log #4123639605.".into(),
                proposed_by: "Cloak Agent".into(),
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

pub fn build_context_packs(mode: BreakUiMode) -> Vec<ContextPackUiRow> {
    match mode {
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![ContextPackUiRow {
            id: "pack-juniper".into(),
            title: "Juniper Pottery".into(),
            version: 3,
            sha256: "sha256:4a9c71e2b8f014c9d3a108f2e6b7c5412a8e910f4c3d7b21a5e8f01c2d4a9b10"
                .into(),
            handoff_count: 1,
            scopes_summary: "ReadProjects · WritePackHandoffs".into(),
        }],
        _ => vec![
            ContextPackUiRow {
                id: "pack-juniper".into(),
                title: "Juniper Pottery Workshop".into(),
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

pub fn build_job_journal_rows(mode: BreakUiMode) -> Vec<JobJournalUiRow> {
    match mode {
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![JobJournalUiRow {
            job_id: "job-9a01c4".into(),
            op_id: "agent_home.handoff.commit".into(),
            state: JobState::Completed,
            summary: "Handoff committed + Ed25519 receipt sealed (verified on disk).".into(),
            updated_label: "10m ago".into(),
        }],
        _ => vec![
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

pub fn build_extra_activity_rows(mode: BreakUiMode, base_seq: u64) -> Vec<LiveActivityRow> {
    match mode {
        BreakUiMode::Empty => Vec::new(),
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
                source: "Aleksandra Wiśniewska-Kowalczyk · bartholomew.fitzgerald@northwind-industries-holdings.example.com".into(),
                title: "Blocked Stripe live key + AWS access key before leaving localhost:8742".into(),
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
                title: "Hard-locked review session and cleared owned clipboard secret on sleep".into(),
                detail: "Fresh presence snapshot required before resuming custody actions.".into(),
                outcome: "Locked",
                timestamp_label: "1h ago".into(),
            },
        ],
        BreakUiMode::Normal => vec![
            LiveActivityRow {
                seq: base_seq + 1,
                category: "Firewall",
                source: "Claude Code".into(),
                title: "Masked 3 personal items ([EMAIL_1], [PATH_1], [ORG_1])".into(),
                detail: "Rehydrated cleanly on response · 0 secrets leaked.".into(),
                outcome: "Masked",
                timestamp_label: "4m ago".into(),
            },
            LiveActivityRow {
                seq: base_seq + 2,
                category: "MCP",
                source: "Hermes".into(),
                title: "cloak_get_projects (read-only grant #grant-hermes-proj)".into(),
                detail: "Returned 2 scoped projects over localhost Context MCP.".into(),
                outcome: "Allowed",
                timestamp_label: "11m ago".into(),
            },
            LiveActivityRow {
                seq: base_seq + 3,
                category: "Firewall",
                source: "OpenCode".into(),
                title: "Blocked AWS credential pattern before leaving device".into(),
                detail: "Stopped at 127.0.0.1:8742 · 0 bytes sent upstream.".into(),
                outcome: "Blocked",
                timestamp_label: "29m ago".into(),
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
