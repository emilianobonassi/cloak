//! Declarative schema for all 12 Local Work tabs, Action-Graph readiness engine,
//! `ApprovalBindingV3` review model, isolated Taskmarket chat drafts, Visa Tempo
//! collision guard, Pearl durable UTC spend ledger, and dev-only `/break-ui` datasets.

use cloak_core::security_profile::SecurityProfile;
use cloak_core::taskmarket::{
    RichTaskDetail, RichTaskSummary, network_spec_for_chain, task_link_target,
};
use cloak_platform::PlatformCapabilities;
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, WORST_CJK_RTL, WORST_EMAIL, WORST_NAME, format_usd_micros,
    human_plural, pick,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum WorkTabId {
    #[default]
    Overview,
    Darkbloom,
    Antseed,
    Malibu,
    Taskmarket,
    Poidh,
    Arkhai,
    Yukon,
    Bio,
    Pearl,
    Imd,
    Visa,
}

impl WorkTabId {
    pub const ALL: &'static [Self] = &[
        Self::Overview,
        Self::Darkbloom,
        Self::Antseed,
        Self::Malibu,
        Self::Taskmarket,
        Self::Poidh,
        Self::Arkhai,
        Self::Yukon,
        Self::Bio,
        Self::Pearl,
        Self::Imd,
        Self::Visa,
    ];
    pub const fn slug(self) -> &'static str {
        WORK_TAB_SPECS[self as usize].slug
    }
    pub const fn spec(self) -> &'static WorkTabSpec {
        &WORK_TAB_SPECS[self as usize]
    }
    pub fn from_slug(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "darkbloom" => Self::Darkbloom,
            "antseed" => Self::Antseed,
            "malibu" => Self::Malibu,
            "taskmarket" => Self::Taskmarket,
            "poidh" => Self::Poidh,
            "arkhai" | "arkhai-scm" => Self::Arkhai,
            "yukon" => Self::Yukon,
            "bio" | "molecule" | "bio-molecule" => Self::Bio,
            "pearl" => Self::Pearl,
            "imd" => Self::Imd,
            "visa" | "visa-cli" => Self::Visa,
            _ => Self::Overview,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkCategory {
    Summary,
    EarnCompute,
    MarketsBounties,
    ScienceBio,
    MonitoringQuotes,
}

impl WorkCategory {
    pub const ALL: &'static [Self] = &[
        Self::Summary,
        Self::EarnCompute,
        Self::MarketsBounties,
        Self::ScienceBio,
        Self::MonitoringQuotes,
    ];
    pub const fn label(self) -> &'static str {
        match self {
            Self::Summary => "Summary",
            Self::EarnCompute => "Earn & Compute",
            Self::MarketsBounties => "Markets & Bounties",
            Self::ScienceBio => "Science & Bio",
            Self::MonitoringQuotes => "Monitoring & Quotes",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformSupportKind {
    CrossPlatform,
    MacOsAppleSiliconHostOnly,
    ClientAllOsHostMacSilicon,
}

#[derive(Debug, Clone, Copy)]
pub struct WorkTabSpec {
    pub id: WorkTabId,
    pub slug: &'static str,
    pub label: &'static str,
    pub subtitle: &'static str,
    pub category: WorkCategory,
    pub support: PlatformSupportKind,
    pub requires_private_cloud_online: bool,
    pub requires_tor_for_shielded_step: bool,
    pub mcp_domain: &'static str,
    pub mcp_tools_csv: &'static str,
    pub filter_hint: &'static str,
    pub item_nouns: (&'static str, &'static str),
    pub facets_pipe: &'static str,
}

use PlatformSupportKind::{
    ClientAllOsHostMacSilicon as ClientMac, CrossPlatform as AllOs,
    MacOsAppleSiliconHostOnly as MacHost,
};
use WorkCategory::{
    EarnCompute as Earn, MarketsBounties as Mkt, MonitoringQuotes as Mon, ScienceBio as Sci,
    Summary as Sum,
};

const fn tab(
    id: WorkTabId,
    slug: &'static str,
    label: &'static str,
    subtitle: &'static str,
    posture: (WorkCategory, PlatformSupportKind, u8),
    mcp: (&'static str, &'static str),
    ux: (&'static str, (&'static str, &'static str), &'static str),
) -> WorkTabSpec {
    WorkTabSpec {
        id,
        slug,
        label,
        subtitle,
        category: posture.0,
        support: posture.1,
        requires_private_cloud_online: (posture.2 & 1) != 0,
        requires_tor_for_shielded_step: (posture.2 & 2) != 0,
        mcp_domain: mcp.0,
        mcp_tools_csv: mcp.1,
        filter_hint: ux.0,
        item_nouns: ux.1,
        facets_pipe: ux.2,
    }
}

pub const WORK_TAB_SPECS: [WorkTabSpec; 12] = [
    tab(
        WorkTabId::Overview,
        "overview",
        "Overview",
        "Cross-Work activity, earnings, capabilities, and quick launch.",
        (Sum, AllOs, 0),
        ("work.overview", ""),
        (
            "activity or integration",
            ("activity record", "activity records"),
            "All|Ready|Needs Review|Local",
        ),
    ),
    tab(
        WorkTabId::Darkbloom,
        "darkbloom",
        "Darkbloom",
        "Apple Silicon host console, MemoryGovernor lease, loopback MCP.",
        (Earn, MacHost, 1),
        (
            "darkbloom",
            "cloak_darkbloom_status, cloak_darkbloom_models, cloak_darkbloom_hardware, cloak_darkbloom_earnings",
        ),
        (
            "model or telemetry",
            ("serving model", "serving models"),
            "All|Downloaded|Autopilot|Hardware",
        ),
    ),
    tab(
        WorkTabId::Antseed,
        "antseed",
        "Antseed",
        "Buyer offer compare (peerId@service), Colony Serve/Use, Plane-A.",
        (Earn, AllOs, 1),
        (
            "antseed",
            "cloak_antseed_health, cloak_antseed_market_search, cloak_antseed_job_status, cloak_antseed_propose_action",
        ),
        (
            "peerId@service or model",
            ("peer offer", "peer offers"),
            "All|Lowest Cost|Reuse Ready|Colony",
        ),
    ),
    tab(
        WorkTabId::Malibu,
        "malibu",
        "Malibu",
        "Live pool status, HF-repo alias bridge, Incognito route, MLX host.",
        (Earn, ClientMac, 1),
        (
            "malibu",
            "cloak_malibu_pool_status, cloak_malibu_models, cloak_malibu_route_plan",
        ),
        (
            "pool model or HF alias",
            ("pool model", "pool models"),
            "All|Online|HF Aliased|MLX Host",
        ),
    ),
    tab(
        WorkTabId::Taskmarket,
        "taskmarket",
        "Taskmarket",
        "Unlisted task lookup, isolated Local Chat drafts, holdout staging.",
        (Mkt, AllOs, 1),
        (
            "taskmarket",
            "cloak_taskmarket_list_tasks, cloak_taskmarket_stage_artifact, cloak_taskmarket_prepare_op, cloak_taskmarket_reconcile",
        ),
        (
            "task ID, link, or chain",
            ("task", "tasks"),
            "All|Base 8453|Tempo 4217|Holdout|Reconcile",
        ),
    ),
    tab(
        WorkTabId::Poidh,
        "poidh",
        "POIDH",
        "Multi-chain proof bounties, EXIF preflight, IPFS pin, Tor Step-1.",
        (Mkt, AllOs, 3),
        (
            "poidh",
            "cloak_poidh_feed, cloak_poidh_preflight_proof, cloak_poidh_pin_proof, cloak_poidh_prepare_tx",
        ),
        (
            "bounty, claim, or chain",
            ("bounty claim", "bounty claims"),
            "All|Open|Voting|Withdrawable",
        ),
    ),
    tab(
        WorkTabId::Arkhai,
        "arkhai",
        "Arkhai SCM",
        "Dedicated wallet, SCM inventory, Local LLM diff, ERC-7730 lock.",
        (Mkt, AllOs, 1),
        (
            "arkhai",
            "cloak_arkhai_inventory, cloak_arkhai_compare_local, cloak_arkhai_prepare_lock, cloak_arkhai_reconcile_all_pending",
        ),
        (
            "escrow hash or counterparty",
            ("SCM deal", "SCM deals"),
            "All|Lockable|Pending Reconcile|Reclaimable",
        ),
    ),
    tab(
        WorkTabId::Yukon,
        "yukon",
        "Yukon",
        "Research Workbench, frontier/Pareto, O_NOFOLLOW inspector.",
        (Mkt, AllOs, 1),
        (
            "yukon",
            "cloak_yukon_challenges, cloak_yukon_inspect_checkout, cloak_yukon_preflight_scan, cloak_yukon_ops",
        ),
        (
            "track, receipt, or run",
            ("research run", "research runs"),
            "All|Frontier|Pareto|Staged Op",
        ),
    ),
    tab(
        WorkTabId::Bio,
        "bio",
        "Bio & Molecule",
        "3-OS local-first evidence, IP X-Ray airlock, Molecule, BioEmu2.",
        (Sci, AllOs, 0),
        (
            "science_bio_mol",
            "cloak_bio_preview_research, cloak_mol_list_files, cloak_mol_stage_upload, cloak_notebooks_create_bioemu2",
        ),
        (
            "claim, lab file, or notebook",
            ("science record", "science records"),
            "All|IP X-Ray|Evidence|Molecule Lab|BioEmu2",
        ),
    ),
    tab(
        WorkTabId::Pearl,
        "pearl",
        "Pearl",
        "8 flagship coding agents, residency telemetry, $0 preview, UTC cap.",
        (Earn, AllOs, 1),
        (
            "pearl",
            "cloak_pearl_status, cloak_pearl_models, cloak_pearl_spend_summary, cloak_pearl_gate_tool_call",
        ),
        (
            "model, agent, or residency",
            ("Pearl entry", "Pearl entries"),
            "All|Coding Agents|EU Residency|Verified",
        ),
    ),
    tab(
        WorkTabId::Imd,
        "imd",
        "IMD",
        "Offline disk cache, quarantine preview, Permit2 cap, checkout.",
        (Mon, AllOs, 1),
        (
            "imd",
            "cloak_imd_state, cloak_imd_quarantine_preview, cloak_imd_quote, cloak_imd_reconcile_order",
        ),
        (
            "worker, quote, or draft",
            ("IMD item", "IMD items"),
            "All|Cached|Quarantined|Quote Ready",
        ),
    ),
    tab(
        WorkTabId::Visa,
        "visa",
        "Visa CLI Work",
        "Workspace inspector, zero-fee ApprovalBindingV3, Tempo guard.",
        (Mkt, AllOs, 1),
        (
            "visa",
            "cloak_visa_status, cloak_visa_list_tasks, cloak_visa_draft_save, cloak_visa_review_draft, cloak_visa_propose_submission",
        ),
        (
            "zero-fee bounty or draft",
            ("Visa bounty", "Visa bounties"),
            "All|Zero-Fee Eligible|Local Draft|Tempo Guard",
        ),
    ),
];

pub const PEARL_FLAGSHIP_AGENTS: &[(&str, &str, &str)] = &[
    ("claude-code", "Claude Code", "Anthropic CLI via Cloak Door"),
    ("codex", "Codex CLI", "OpenAI CLI via Cloak Door"),
    ("hermes", "Hermes", "Autonomous agent via Cloak Door"),
    (
        "grok-build",
        "Cursor / Grok Build",
        "Editor agent via Cloak Door",
    ),
    (
        "opencode",
        "OpenCode",
        "OpenAI-compat localhost coding agent",
    ),
    ("aider", "Aider", "Terminal pair programmer over 127.0.0.1"),
    (
        "continue",
        "Continue",
        "IDE assistant routed via Cloak Door",
    ),
    (
        "cline",
        "Cline",
        "Autonomous editor agent with local approval",
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockerSeverity {
    Blocking,
    Advisory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadinessActionKind {
    OpenSettings,
    ReviewProposal,
    ReconcileAll,
    ClearCollision,
    None,
}

#[derive(Debug, Clone)]
pub struct ActionBlocker {
    pub code: &'static str,
    pub severity: BlockerSeverity,
    pub title: String,
    pub detail: String,
    pub cta_label: Option<&'static str>,
    pub cta_kind: ReadinessActionKind,
    pub tone: NoticeTone,
}

#[derive(Debug, Clone, Copy)]
pub struct ActionGraphInput {
    pub tab: WorkTabId,
    pub profile: SecurityProfile,
    pub offline: bool,
    pub tor_available: bool,
    pub locked: bool,
    pub caps: PlatformCapabilities,
    pub pending_reconcile_count: usize,
    pub has_tempo_collision: bool,
    pub pearl_cap_reached: bool,
    pub has_open_proposal: bool,
}

#[derive(Debug, Clone)]
pub struct WorkItemRow {
    pub id: String,
    pub tab: WorkTabId,
    pub title: String,
    pub subtitle: String,
    pub identifier: String,
    pub facet: String,
    pub status_label: String,
    pub amount_micro_usd: Option<u64>,
    pub amount_display: Option<String>,
    pub chain_id: Option<u64>,
    pub needs_reconcile: bool,
    pub flagged_untrusted: bool,
    pub supports_isolated_draft: bool,
    pub proposal_operation_id: Option<String>,
    pub detail_notes: Vec<(String, String)>,
}

impl WorkItemRow {
    pub fn formatted_value(&self) -> Option<String> {
        self.amount_display
            .clone()
            .or_else(|| self.amount_micro_usd.map(format_usd_micros))
    }

    pub fn matches_filter(&self, query: &str, facet: &str) -> bool {
        if facet != "All" && !self.facet.eq_ignore_ascii_case(facet) {
            return false;
        }
        let q = query.trim();
        if q.is_empty() {
            return true;
        }
        if let Some((_, tid)) = task_link_target(q)
            && self.id.eq_ignore_ascii_case(&tid)
        {
            return true;
        }
        let ql = q.to_ascii_lowercase();
        [
            &self.id,
            &self.title,
            &self.subtitle,
            &self.identifier,
            &self.status_label,
            &self.facet,
        ]
        .iter()
        .any(|f| f.to_ascii_lowercase().contains(&ql))
    }

    pub fn from_taskmarket_summary(
        sum: &RichTaskSummary,
        extra_body: &str,
        source_label: &str,
    ) -> Self {
        let clean_title: String =
            cloak_core::PrivacyShield::strip_invisible_smuggling_chars(&sum.title)
                .trim()
                .chars()
                .take(160)
                .collect();
        let body_src = if extra_body.is_empty() {
            &sum.description_preview
        } else {
            extra_body
        };
        let combined = format!(
            "{clean_title}\n{}",
            cloak_core::PrivacyShield::strip_invisible_smuggling_chars(body_src)
        );
        let secrets = cloak_core::PrivacyShield::detect_secrets(&combined);
        let inj = cloak_core::taskmarket::scan_brief_for_prompt_injection(&combined);
        let flagged = sum.brief_safety.flagged || inj.flagged || !secrets.is_empty();
        let chain_id = sum.chain_id.unwrap_or(8453);
        let net_name =
            network_spec_for_chain(chain_id).map_or("Taskmarket Chain", |n| n.display_name);
        let mut notes = vec![
            ("Source".into(), source_label.to_owned()),
            ("Network".into(), format!("{net_name} ({chain_id})")),
        ];
        if flagged {
            let mut reasons = sum.brief_safety.reasons.clone();
            for r in inj.reasons {
                if !reasons.contains(&r) {
                    reasons.push(r);
                }
            }
            if !secrets.is_empty() {
                reasons.push(format!(
                    "{} detected in brief",
                    human_plural(secrets.len(), "secret pattern", "secret patterns")
                ));
            }
            notes.push((
                "Safety Gate".into(),
                format!("Blocked from isolated Chat: {}", reasons.join("; ")),
            ));
        } else {
            notes.push((
                "Safety Scan".into(),
                "Prompt-injection & secret scan clean; personal context excluded in Chat".into(),
            ));
        }
        Self {
            id: sum.id.clone(),
            tab: WorkTabId::Taskmarket,
            title: if clean_title.is_empty() {
                sum.id.clone()
            } else {
                clean_title
            },
            subtitle: sum.description_preview.clone(),
            identifier: sum.settlement.web_url.clone(),
            facet: pick(matches!(chain_id, 4217 | 42431), "Tempo 4217", "Base 8453").into(),
            status_label: if flagged {
                "Flagged (Untrusted)".into()
            } else {
                sum.status.clone().unwrap_or_else(|| "Live Task".into())
            },
            amount_micro_usd: (!sum.net_reward_unknown
                && (sum.net_reward_micro_usd > 0 || sum.reward_micro_usd > 0))
                .then_some(if sum.net_reward_micro_usd > 0 {
                    sum.net_reward_micro_usd
                } else {
                    sum.reward_micro_usd
                }),
            amount_display: sum.net_reward_unknown.then(|| "Open auction".into()),
            chain_id: Some(chain_id),
            needs_reconcile: false,
            flagged_untrusted: flagged,
            supports_isolated_draft: !flagged,
            proposal_operation_id: (!flagged).then(|| "taskmarket.claim_and_stage.v3".into()),
            detail_notes: notes,
        }
    }

    pub fn from_taskmarket_detail(detail: &RichTaskDetail, api_base: &str) -> Self {
        let extra = match &detail.feedback {
            Some(fb) => format!("{}\n{fb}", detail.description),
            None => detail.description.clone(),
        };
        Self::from_taskmarket_summary(&detail.summary, &extra, api_base)
    }
}

#[derive(Debug, Clone)]
pub struct WorkProposalDrawer {
    pub proposal_id: String,
    pub row_id: String,
    pub tab: WorkTabId,
    pub chain_id: Option<u64>,
    pub operation_id: String,
    pub title: String,
    pub summary: String,
    pub clear_sign_lines: Vec<(String, String)>,
    pub required_ack_text: String,
    pub ack_checked: bool,
    pub bound_policy_epoch: u64,
    pub bound_service_generation: u64,
    pub bound_revision: u64,
    pub bound_profile: SecurityProfile,
    pub bound_offline: bool,
    pub bound_tor_available: bool,
    pub posture_hash: String,
    pub effect_digest_sha256: String,
    pub stale_reason: Option<String>,
    pub outcome_status: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct LivePosture {
    pub policy_epoch: u64,
    pub service_generation: u64,
    pub revision: u64,
    pub profile: SecurityProfile,
    pub offline: bool,
    pub tor_available: bool,
}

impl WorkProposalDrawer {
    pub fn revalidate(&mut self, live: LivePosture) -> bool {
        let same = self.bound_policy_epoch == live.policy_epoch
            && self.bound_service_generation == live.service_generation
            && self.bound_revision == live.revision
            && self.bound_profile == live.profile
            && self.bound_offline == live.offline
            && self.bound_tor_available == live.tor_available;
        if !same {
            self.ack_checked = false;
            self.stale_reason = Some(format!(
                "Posture drifted (epoch {}->{}, gen {}->{}, rev {}->{}, tor {}->{}). Re-review required.",
                self.bound_policy_epoch,
                live.policy_epoch,
                self.bound_service_generation,
                live.service_generation,
                self.bound_revision,
                live.revision,
                self.bound_tor_available,
                live.tor_available
            ));
        }
        same
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IsolatedTaskmarketDraft {
    pub task_id: String,
    pub task_title: String,
    pub chain_id: u64,
    pub return_tab: String,
    pub exclude_personal_ai_profile: bool,
    pub exclude_memory_and_projects: bool,
    pub exclude_private_terms: bool,
    pub prompt_body: String,
}

impl IsolatedTaskmarketDraft {
    pub fn build(task_id: &str, task_title: &str, chain_id: u64) -> Result<Self, String> {
        let clean: String = cloak_core::PrivacyShield::strip_invisible_smuggling_chars(task_title)
            .trim()
            .chars()
            .take(240)
            .collect();
        if !cloak_core::PrivacyShield::detect_secrets(&clean).is_empty() {
            return Err("Task title contains secret-like text and was blocked from Chat.".into());
        }
        if !cloak_core::taskmarket::scan_brief_for_prompt_injection(&clean)
            .reasons
            .is_empty()
        {
            return Err("Task brief triggered prompt-injection checks and was blocked.".into());
        }
        Ok(Self {
            task_id: task_id.to_owned(),
            task_title: clean.clone(),
            chain_id,
            return_tab: "work/taskmarket".into(),
            exclude_personal_ai_profile: true,
            exclude_memory_and_projects: true,
            exclude_private_terms: true,
            prompt_body: format!(
                "[Isolated Taskmarket Draft · Return ID: {task_id} · Chain {chain_id}]\n\
                 Personal AI Profile, Memory & Projects, and private terms are excluded.\n\
                 Task: {clean}\n\nDraft a deliverable using only the public brief below."
            ),
        })
    }

    pub fn invariants_hold(&self) -> bool {
        self.exclude_personal_ai_profile
            && self.exclude_memory_and_projects
            && self.exclude_private_terms
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PearlDurableSpendLedger {
    pub utc_day: String,
    pub daily_cap_micro_usd: u64,
    pub session_cap_micro_usd: u64,
    pub durable_daily_spent_micro_usd: u64,
    pub durable_session_spent_micro_usd: u64,
    pub in_flight_reserved_micro_usd: u64,
    pub ui_receipt_count: usize,
}

impl Default for PearlDurableSpendLedger {
    fn default() -> Self {
        Self {
            utc_day: chrono::Utc::now().format("%Y-%m-%d").to_string(),
            daily_cap_micro_usd: 5_000_000,
            session_cap_micro_usd: 1_500_000,
            durable_daily_spent_micro_usd: 0,
            durable_session_spent_micro_usd: 0,
            in_flight_reserved_micro_usd: 0,
            ui_receipt_count: 0,
        }
    }
}

impl PearlDurableSpendLedger {
    pub fn record_preview_usage(&mut self, micro_usd: u64) {
        self.durable_daily_spent_micro_usd =
            self.durable_daily_spent_micro_usd.saturating_add(micro_usd);
        self.durable_session_spent_micro_usd = self
            .durable_session_spent_micro_usd
            .saturating_add(micro_usd);
        self.ui_receipt_count = self.ui_receipt_count.saturating_add(1);
    }
    pub fn clear_ui_receipts_preserving_spend(&mut self) {
        self.ui_receipt_count = 0;
    }
    pub fn is_cap_reached(&self) -> bool {
        self.durable_daily_spent_micro_usd
            .saturating_add(self.in_flight_reserved_micro_usd)
            >= self.daily_cap_micro_usd
            || self
                .durable_session_spent_micro_usd
                .saturating_add(self.in_flight_reserved_micro_usd)
                >= self.session_cap_micro_usd
    }
}

pub fn check_visa_tempo_collision(
    chain_id: u64,
    task_id: &str,
    visa_active_tempo_tasks: &BTreeSet<String>,
) -> Option<String> {
    (chain_id == 4217 && visa_active_tempo_tasks.contains(task_id)).then(|| {
        format!("Tempo (4217) collision guard: '{task_id}' has an active Visa CLI submission. Resolve in Visa CLI Work first.")
    })
}

pub fn platform_honesty_notice(
    tab: WorkTabId,
    caps: PlatformCapabilities,
) -> Option<(&'static str, String)> {
    let mac_silicon = caps.os == "macos" && caps.arch == "aarch64";
    match tab.spec().support {
        MacHost if !mac_silicon => Some((
            "macOS Apple Silicon host required",
            format!(
                "Darkbloom hosting requires macOS Apple Silicon (host: {}/{}). Read-only status remains visible.",
                caps.os, caps.arch
            ),
        )),
        ClientMac if !mac_silicon => Some((
            "Client mode on this OS (MLX host is macOS Apple Silicon only)",
            format!(
                "Malibu pool works on {}/{}. Local MLX hosting requires macOS Apple Silicon.",
                caps.os, caps.arch
            ),
        )),
        _ => None,
    }
}

pub fn evaluate_action_graph(i: ActionGraphInput) -> Vec<ActionBlocker> {
    use BlockerSeverity::{Advisory as Adv, Blocking as Blk};
    use NoticeTone as N;
    use ReadinessActionKind as A;
    let spec = i.tab.spec();
    let mut out = Vec::new();
    let mut add =
        |code, severity, title: String, detail: String, cta: Option<(&'static str, A)>, tone| {
            out.push(ActionBlocker {
                code,
                severity,
                title,
                detail,
                cta_label: cta.map(|x| x.0),
                cta_kind: cta.map_or(A::None, |x| x.1),
                tone,
            });
        };
    if i.locked {
        add(
            "WORK_SURFACE_LOCKED",
            Blk,
            "Session locked".into(),
            "Unlock Cloak with fresh owner presence before authorizing Work actions.".into(),
            None,
            N::SecurityOrange,
        );
    }
    if spec.requires_private_cloud_online
        && (i.offline || i.profile != SecurityProfile::PrivateCloud)
    {
        let d = if i.offline {
            format!(
                "Strict Offline Session active — {} network reads/writes paused.",
                spec.label
            )
        } else {
            format!(
                "{} needs Cloud allowed in Settings. Local data stays readable.",
                spec.label
            )
        };
        add(
            "WORK_NETWORK_PAUSED",
            Blk,
            "Network actions paused by global privacy mode".into(),
            d,
            Some(("Open Settings", A::OpenSettings)),
            N::SecurityOrange,
        );
    }
    if spec.requires_tor_for_shielded_step && !i.tor_available {
        add(
            "WORK_TOR_REQUIRED_STEP1",
            Adv,
            "Tor required for Step-1 shield transfer".into(),
            "POIDH Step-1 shield routes strictly over Tor with zero clearnet fallback.".into(),
            Some(("Open Settings", A::OpenSettings)),
            N::SecurityOrange,
        );
    }
    if let Some((t, d)) = platform_honesty_notice(i.tab, i.caps) {
        add(
            "WORK_OS_CAPABILITY_BOUNDARY",
            Adv,
            t.into(),
            d,
            None,
            N::Neutral,
        );
    }
    if i.has_tempo_collision && matches!(i.tab, WorkTabId::Taskmarket | WorkTabId::Visa) {
        add(
            "WORK_TEMPO_COLLISION",
            Blk,
            "Active Tempo (4217) submission guard".into(),
            "Visa CLI Work owns an active Tempo (4217) op. Taskmarket Tempo writes stay blocked."
                .into(),
            Some(("Release Tempo Guard", A::ClearCollision)),
            N::SecurityOrange,
        );
    }
    if i.pearl_cap_reached && i.tab == WorkTabId::Pearl {
        add(
            "WORK_PEARL_CAP_REACHED",
            Blk,
            "Pearl durable UTC spend cap reached".into(),
            "Durable UTC daily/session cap reached. Clearing UI receipts never resets this cap."
                .into(),
            None,
            N::ErrorRed,
        );
    }
    if i.pending_reconcile_count > 0 {
        add(
            "WORK_PENDING_RECONCILE",
            Adv,
            format!(
                "{} pending reconciliation",
                human_plural(i.pending_reconcile_count, "operation", "operations")
            ),
            "Inspect pending outcomes before preparing duplicate writes.".into(),
            Some(("Inspect Reconcile", A::ReconcileAll)),
            N::InfoBlue,
        );
    }
    if i.has_open_proposal {
        add(
            "WORK_PROPOSAL_OPEN",
            Adv,
            "ApprovalBindingV3 proposal open".into(),
            "Review the bound digest, posture, and risk acknowledgment before staging.".into(),
            Some(("Focus Review", A::ReviewProposal)),
            N::InfoBlue,
        );
    }
    out
}

/// Dev-only BreakUI `One` preview row per tab — strictly excluded from `BreakUiMode::Normal`.
fn preview_one_row(tab: WorkTabId) -> WorkItemRow {
    let sp = tab.spec();
    let facet = sp.facets_pipe.split('|').nth(1).unwrap_or("All").to_owned();
    let (id, title, ident, status, micros, disp, chain, flags, op) = match tab {
        WorkTabId::Taskmarket => (
            "tm-base-8453-042",
            "Highlighted Base 8453 task · RFC 8785 JCS audit",
            "https://taskmarket.dev/tasks/0xfea6e38bafdd556e898c68eeae96668d506dcd87",
            "Highlighted",
            Some(18_500_000),
            None,
            Some(8453),
            4u8,
            Some("taskmarket.claim_and_stage.v3"),
        ),
        WorkTabId::Visa => (
            "tm-tempo-4217-01",
            "Summarize changelog (0.000000 OUSD stake)",
            "visa:tempo:4217:tm-tempo-4217-01",
            "0 OUSD Stake",
            Some(4_250_000),
            Some("4.25 OUSD"),
            Some(4217),
            0,
            Some("visa.submit_free_bounty.v3"),
        ),
        WorkTabId::Arkhai => (
            "ark-deal-01",
            "SCM Escrow #91e4 · GPU eval fulfillment",
            "0x91e4f2b8c04d3a7f6100a9e2b3c4d5e6f7a8b9c0",
            "Preview",
            Some(42_000_000),
            Some("42.00 USDC"),
            Some(8453),
            1,
            Some("arkhai.erc7730_lock.v3"),
        ),
        WorkTabId::Imd => (
            "imd-quote-01",
            "IMD Worker Report · Offline quote #imd-8841",
            "imd:order:8841:permit2",
            "Quote Ready",
            Some(1_250_000),
            None,
            Some(8453),
            1,
            Some("imd.checkout_paid_order.v3"),
        ),
        _ => (
            "preview-01",
            sp.label,
            sp.mcp_domain,
            "Preview",
            None,
            None,
            None,
            0,
            None,
        ),
    };
    let row_id = if id == "preview-01" {
        format!("{}-{id}", sp.slug)
    } else {
        id.to_owned()
    };
    WorkItemRow {
        id: row_id,
        tab,
        title: title.into(),
        subtitle: sp.subtitle.into(),
        identifier: ident.into(),
        facet,
        status_label: status.into(),
        amount_micro_usd: micros,
        amount_display: disp.map(str::to_owned),
        chain_id: chain,
        needs_reconcile: (flags & 1) != 0,
        flagged_untrusted: (flags & 2) != 0,
        supports_isolated_draft: (flags & 4) != 0,
        proposal_operation_id: op.map(str::to_owned),
        detail_notes: vec![("Preview".into(), "Dev /break-ui single-row fixture".into())],
    }
}

pub fn build_work_rows(tab: WorkTabId, mode: BreakUiMode) -> Vec<WorkItemRow> {
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![preview_one_row(tab)],
        BreakUiMode::WorstCase => worst_case_rows(tab),
        BreakUiMode::Huge => huge_rows(tab, 1_048),
    }
}

fn worst_case_rows(tab: WorkTabId) -> Vec<WorkItemRow> {
    let mut fs = tab.spec().facets_pipe.split('|').skip(1);
    let (f1, f2, s) = (
        fs.next().unwrap_or("All"),
        fs.next().unwrap_or("All"),
        tab.slug(),
    );
    vec![
        WorkItemRow {
            id: if matches!(tab, WorkTabId::Taskmarket | WorkTabId::Visa) {
                "tm-tempo-4217-01".into()
            } else {
                format!("{s}-wc-1")
            },
            tab,
            title: format!("{WORST_NAME} · Verification (Phase 2C+2D)"),
            subtitle: format!("{WORST_EMAIL} · https://registry.arkhai.io/escrows/0x91e4"),
            identifier: "0x91e4f2b8c04d3a7f6100a9e2b3c4d5e6f7a8b9c0ff112233".into(),
            facet: f1.into(),
            status_label: "Awaiting Approval".into(),
            amount_micro_usd: Some(999_999_990_000),
            amount_display: None,
            chain_id: Some(4217),
            needs_reconcile: true,
            flagged_untrusted: false,
            supports_isolated_draft: tab == WorkTabId::Taskmarket,
            proposal_operation_id: Some(format!("{s}.worst_case_review.v3")),
            detail_notes: vec![("Literal Escaping".into(), "<b>raw-markup</b>".into())],
        },
        WorkItemRow {
            id: format!("{s}-wc-2"),
            tab,
            title: "Jo".into(),
            subtitle: String::new(),
            identifier: "id-1".into(),
            facet: f2.into(),
            status_label: "1 item".into(),
            amount_micro_usd: Some(1),
            amount_display: None,
            chain_id: Some(8453),
            needs_reconcile: false,
            flagged_untrusted: false,
            supports_isolated_draft: false,
            proposal_operation_id: None,
            detail_notes: Vec::new(),
        },
        WorkItemRow {
            id: format!("{s}-wc-3"),
            tab,
            title: WORST_CJK_RTL.into(),
            subtitle: "12D3KooWR8f4mK9xQ2vP7nL3LongPeerId@qwen3-235b".into(),
            identifier: "peer:non-latin:rtl-03".into(),
            facet: f1.into(),
            status_label: "Quarantined".into(),
            amount_micro_usd: Some(0),
            amount_display: Some("$0.00".into()),
            chain_id: None,
            needs_reconcile: false,
            flagged_untrusted: true,
            supports_isolated_draft: false,
            proposal_operation_id: None,
            detail_notes: vec![("Script Safety".into(), "Tall diacritics & RTL".into())],
        },
    ]
}

fn huge_rows(tab: WorkTabId, count: usize) -> Vec<WorkItemRow> {
    let spec = tab.spec();
    let facets: Vec<&str> = spec.facets_pipe.split('|').skip(1).collect();
    (0..count)
        .map(|idx| {
            let facet = if facets.is_empty() {
                "All"
            } else {
                facets[idx % facets.len()]
            };
            WorkItemRow {
                id: format!("{}-row-{:04}", tab.slug(), idx + 1),
                tab,
                title: format!("{} #{:04} · {facet} verification job", spec.label, idx + 1),
                subtitle: format!("Virtualized entry {} of {count}", idx + 1),
                identifier: format!("0x{:08x}a4f9{:08x}c21e", idx + 1, (idx + 1) * 7919),
                facet: facet.into(),
                status_label: pick(idx.is_multiple_of(17), "Needs Reconcile", "Ready").into(),
                amount_micro_usd: Some(((idx as u64 % 500) + 1) * 250_000),
                amount_display: None,
                chain_id: Some([8453, 4217, 42161][idx % 3]),
                needs_reconcile: idx.is_multiple_of(17),
                flagged_untrusted: idx.is_multiple_of(43),
                supports_isolated_draft: tab == WorkTabId::Taskmarket,
                proposal_operation_id: idx
                    .is_multiple_of(11)
                    .then(|| format!("{}.op_{:04}.v3", tab.slug(), idx + 1)),
                detail_notes: vec![("Virtualization".into(), "GPUI v_virtual_list".into())],
            }
        })
        .collect()
}
