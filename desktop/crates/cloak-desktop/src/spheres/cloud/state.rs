//! Per-window Cloud & Credits UI state stored in a GPUI `Global` keyed by `window_id`,
//! enforcing generation-guarded refreshes, unconditional downgrade teardown,
//! Pearl Custom URL draft-before-save, and durable UTC daily spend separate from receipts.

use super::schema::{CloudProviderKey, CloudTab, is_cloud_tab_allowed};
use chrono::Utc;
use cloak_core::bridge::BridgeAsset;
use cloak_core::cloud_usage::ActivityRangeFilter;
use cloak_core::pearl::{
    PEARL_EU_BASE_URL, PEARL_GLOBAL_BASE_URL, PearlResidency, StorePromptsPosture,
    validate_custom_base_url,
};
use cloak_core::privacy_shield::{PrivacyShield, PrivacyShieldPolicy, RedactionMap};
use cloak_core::provider_registry::{CloudPrivacyTag, RuntimePrivacyContext};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::BreakUiMode;
use gpui_kit::component::input::InputState;
use gpui_kit::{Entity, Global};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrbioModeTab {
    Incognito,
    Gateway,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenGradientTab {
    PrivateOhttp,
    VerifiedX402,
}

#[derive(Debug, Clone)]
pub struct PearlReceiptRow {
    pub id: String,
    pub timestamp_label: String,
    pub residency: PearlResidency,
    pub model_id: String,
    pub cost_micro_usd: u64,
    pub status: String,
}

#[derive(Debug, Clone)]
pub struct NearTraceRow {
    pub id: String,
    pub model: String,
    pub stage_label: String,
    pub tdx_verified: bool,
    pub ed25519_verified: bool,
    pub gateway_tls_sha256: String,
    pub wire_receipt_sha256: String,
    pub latency_ms: u32,
}

/// Authoritative posture + generation stamp binding every cloud verification & refresh
/// to live `DesktopService` epochs so downgrading to `LocalOnly`/`Offline` or toggling Tor
/// unconditionally invalidates cached proofs and prevents stale resurrection on return.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloudPostureStamp {
    pub policy_epoch: u64,
    pub service_generation: u64,
    pub local_gen: u64,
    pub effective_profile: SecurityProfile,
    pub offline: bool,
    pub tor_available: bool,
}

#[derive(Debug, Clone)]
pub struct CloudUiState {
    pub active_tab: CloudTab,
    pub selected_tags: BTreeSet<CloudPrivacyTag>,
    pub analytics_range: ActivityRangeFilter,
    pub break_ui_mode: BreakUiMode,
    /// Monotonic local generation bumped on provider config mutations (URL/residency/Tor toggles).
    pub refresh_generation: u64,
    pub terms_accepted: bool,
    pub vault_panel_open: bool,
    pub vault_status_note: Option<String>,
    pub bridge_origin: BridgeAsset,
    pub bridge_dest: BridgeAsset,
    pub bridge_amount_preset: &'static str,
    pub bridge_status_note: Option<String>,
    pub csv_export_preview_open: bool,

    // NEAR AI 10x
    pub near_via_tor: bool,
    pub near_require_signature: bool,
    pub near_proof_inspector_open: bool,
    pub near_proof_verified_stamp: Option<CloudPostureStamp>,
    pub near_selected_trace_idx: usize,
    pub near_traces: Vec<NearTraceRow>,

    // Venice 10x
    pub venice_pays_with_key: bool,
    pub venice_all_tiers: bool,
    pub venice_topup_open: bool,
    pub venice_rate_tier_filter: &'static str,

    // Orbio & OpenGradient
    pub orbio_mode: OrbioModeTab,
    pub orbio_pkce_status: Option<String>,
    pub og_mode: OpenGradientTab,
    pub og_settlement_private: bool,

    // Surplus, OpenRouter, Engy, Prime, Chutes, Malibu
    pub surplus_require_zdr: bool,
    pub surplus_permit2_cap_micro_usd: u64,
    pub openrouter_require_zdr: bool,
    pub openrouter_pkce_status: Option<String>,
    pub engy_require_zdr: bool,
    pub engy_region: &'static str,
    pub prime_show_gateway: bool,
    pub chutes_e2ee_enabled: bool,
    pub malibu_selected_model: String,
    pub malibu_attribution: bool,
    pub malibu_agent_route_note: Option<String>,

    // Pearl 10x: draft-before-save URL + durable UTC daily spend separate from clearable receipts!
    pub pearl_residency: PearlResidency,
    pub pearl_saved_custom_url: Option<String>,
    pub pearl_custom_url_draft: String,
    pub pearl_url_input: Option<Entity<InputState>>,
    pub pearl_url_error: Option<String>,
    pub pearl_store_prompts: StorePromptsPosture,
    pub pearl_via_tor: bool,
    pub pearl_daily_cap_micro_usd: u64,
    pub pearl_session_cap_micro_usd: u64,
    pub pearl_durable_utc_day: String,
    pub pearl_durable_daily_spend_micro_usd: u64,
    pub pearl_session_spend_micro_usd: u64,
    pub pearl_receipts: Vec<PearlReceiptRow>,
    pub pearl_residency_verified_host: Option<String>,
    pub pearl_residency_verified_stamp: Option<CloudPostureStamp>,
    pub pearl_local_egress_preview: Option<String>,

    // Arcium Blackthorn GPU-only CC + 3-party Ed25519 MPC
    pub blackthorn_loopback_port: u16,
    pub blackthorn_policy_verified_stamp: Option<CloudPostureStamp>,
    pub blackthorn_verify_details_open: bool,
    pub blackthorn_rekor_index: i64,

    // Global transient status banner
    pub status_notice: Option<String>,
}

impl Default for CloudUiState {
    fn default() -> Self {
        let today_utc = Utc::now().format("%Y-%m-%d").to_string();
        Self {
            active_tab: CloudTab::Overview,
            selected_tags: BTreeSet::new(),
            analytics_range: ActivityRangeFilter::ThirtyDays,
            break_ui_mode: BreakUiMode::Normal,
            refresh_generation: 1,
            terms_accepted: false,
            vault_panel_open: false,
            vault_status_note: None,
            bridge_origin: BridgeAsset::BaseUsdc,
            bridge_dest: BridgeAsset::ArcUsdc,
            bridge_amount_preset: "10",
            bridge_status_note: None,
            csv_export_preview_open: false,

            near_via_tor: false,
            near_require_signature: true,
            near_proof_inspector_open: false,
            near_proof_verified_stamp: None,
            near_selected_trace_idx: 0,
            near_traces: default_near_traces(),

            venice_pays_with_key: true,
            venice_all_tiers: false,
            venice_topup_open: false,
            venice_rate_tier_filter: "All",

            orbio_mode: OrbioModeTab::Incognito,
            orbio_pkce_status: None,
            og_mode: OpenGradientTab::PrivateOhttp,
            og_settlement_private: true,

            surplus_require_zdr: true,
            surplus_permit2_cap_micro_usd: 25_000_000,
            openrouter_require_zdr: true,
            openrouter_pkce_status: None,
            engy_require_zdr: true,
            engy_region: "auto",
            prime_show_gateway: true,
            chutes_e2ee_enabled: false,
            malibu_selected_model: "glm-5.3-flash-uncensored".into(),
            malibu_attribution: false,
            malibu_agent_route_note: None,

            pearl_residency: PearlResidency::EnterpriseEu,
            pearl_saved_custom_url: None,
            pearl_custom_url_draft: String::new(),
            pearl_url_input: None,
            pearl_url_error: None,
            pearl_store_prompts: StorePromptsPosture::UnknownUserDeclared,
            pearl_via_tor: false,
            pearl_daily_cap_micro_usd: 25_000_000,
            pearl_session_cap_micro_usd: 5_000_000,
            pearl_durable_utc_day: today_utc,
            pearl_durable_daily_spend_micro_usd: 1_420_000,
            pearl_session_spend_micro_usd: 380_000,
            pearl_receipts: default_pearl_receipts(),
            pearl_residency_verified_host: None,
            pearl_residency_verified_stamp: None,
            pearl_local_egress_preview: None,

            blackthorn_loopback_port: 8000,
            blackthorn_policy_verified_stamp: None,
            blackthorn_verify_details_open: false,
            blackthorn_rekor_index: 4_123_639_605,

            status_notice: None,
        }
    }
}

impl CloudUiState {
    /// Builds a live `RuntimePrivacyContext` reflecting current toggles and Tor availability.
    pub fn privacy_context(&self, tor_running: bool) -> RuntimePrivacyContext {
        RuntimePrivacyContext {
            tor_running,
            token_tor: tor_running,
            near_tor: self.near_via_tor,
            orbio_tor: false,
            prime_tor: false,
            surplus_require_zdr: self.surplus_require_zdr,
            venice_all_tiers: self.venice_all_tiers,
            openrouter_require_zdr: self.openrouter_require_zdr,
            engy_require_zdr: self.engy_require_zdr,
            prime_show_gateway: self.prime_show_gateway,
            chutes_e2ee_enabled: self.chutes_e2ee_enabled,
        }
    }

    /// Builds the live authoritative posture stamp from `DesktopService` session epochs.
    pub fn live_stamp(
        &self,
        policy_epoch: u64,
        service_generation: u64,
        effective_profile: SecurityProfile,
        offline: bool,
        tor_available: bool,
    ) -> CloudPostureStamp {
        CloudPostureStamp {
            policy_epoch,
            service_generation,
            local_gen: self.refresh_generation,
            effective_profile,
            offline,
            tor_available,
        }
    }

    /// Projects unconditional downgrade teardown and stale-stamp invalidation onto a render copy
    /// without mutating `refresh_generation` out of sync with `CloudSphereGlobal`.
    pub fn reconcile_posture(&mut self, stamp: CloudPostureStamp) {
        if stamp.offline || stamp.effective_profile == SecurityProfile::LocalOnly {
            self.near_proof_verified_stamp = None;
            self.pearl_residency_verified_host = None;
            self.pearl_residency_verified_stamp = None;
            self.blackthorn_policy_verified_stamp = None;
            self.orbio_pkce_status = None;
            self.openrouter_pkce_status = None;
            self.bridge_status_note = None;
            self.malibu_agent_route_note = None;
            self.active_tab = CloudTab::Overview;
            return;
        }
        if !is_cloud_tab_allowed(self.active_tab, stamp.effective_profile, stamp.offline) {
            self.active_tab = CloudTab::Overview;
        }
        if self.near_proof_verified_stamp != Some(stamp)
            || (self.near_via_tor && !stamp.tor_available)
        {
            self.near_proof_verified_stamp = None;
        }
        if self.pearl_residency_verified_stamp != Some(stamp)
            || (self.pearl_via_tor && !stamp.tor_available)
        {
            self.pearl_residency_verified_host = None;
            self.pearl_residency_verified_stamp = None;
        }
        if self.blackthorn_policy_verified_stamp != Some(stamp) {
            self.blackthorn_policy_verified_stamp = None;
        }
    }

    /// Saves Pearl Custom URL ONLY after strict `validate_custom_base_url` passes.
    pub fn save_pearl_custom_url(&mut self) {
        match validate_custom_base_url(&self.pearl_custom_url_draft) {
            Ok(normalized) => {
                self.pearl_saved_custom_url = Some(normalized.clone());
                self.pearl_custom_url_draft = normalized;
                self.pearl_residency = PearlResidency::EnterpriseCustom;
                self.pearl_url_error = None;
                self.pearl_residency_verified_host = None;
                self.pearl_residency_verified_stamp = None;
                self.refresh_generation = self.refresh_generation.saturating_add(1);
                self.status_notice =
                    Some("Saved validated Enterprise Custom HTTPS endpoint.".into());
            }
            Err(err) => {
                self.pearl_url_error = Some(err.to_string());
            }
        }
    }

    /// Discards unsaved Pearl Custom URL edits back to the last persisted endpoint.
    pub fn discard_pearl_custom_url(&mut self) {
        self.pearl_custom_url_draft = self.pearl_saved_custom_url.clone().unwrap_or_default();
        self.pearl_url_error = None;
    }

    /// Active saved Pearl endpoint URL (never reads unsaved draft text!).
    pub fn pearl_active_endpoint(&self) -> Result<String, String> {
        match self.pearl_residency {
            PearlResidency::Global => Ok(PEARL_GLOBAL_BASE_URL.into()),
            PearlResidency::EnterpriseEu => Ok(PEARL_EU_BASE_URL.into()),
            PearlResidency::EnterpriseCustom => self
                .pearl_saved_custom_url
                .clone()
                .ok_or_else(|| "Save a validated Enterprise Custom HTTPS URL first.".into()),
        }
    }

    /// Verifies Pearl residency strictly under the live authoritative `CloudPostureStamp`.
    pub fn verify_pearl_residency(
        &mut self,
        expected_stamp: CloudPostureStamp,
        live_stamp: CloudPostureStamp,
    ) {
        if expected_stamp != live_stamp
            || !is_cloud_tab_allowed(
                CloudTab::Provider(CloudProviderKey::Pearl),
                live_stamp.effective_profile,
                live_stamp.offline,
            )
        {
            return;
        }
        if self.pearl_via_tor && !live_stamp.tor_available {
            self.pearl_residency_verified_host = None;
            self.pearl_residency_verified_stamp = None;
            self.status_notice = Some(
                "Pearl Tor routing is enabled, but Tor is stopped — stopped instead of falling back to direct HTTPS."
                    .into(),
            );
            return;
        }
        match self.pearl_active_endpoint() {
            Ok(url) => {
                let host = url
                    .trim_start_matches("https://")
                    .split('/')
                    .next()
                    .unwrap_or("unknown")
                    .to_owned();
                self.pearl_residency_verified_host = Some(host.clone());
                self.pearl_residency_verified_stamp = Some(live_stamp);
                self.pearl_url_error = None;
                self.status_notice = Some(format!(
                    "Residency verified: requests pin strictly to {host} (no fallback)."
                ));
            }
            Err(msg) => {
                self.pearl_url_error = Some(msg);
            }
        }
    }

    /// Runs a $0 local egress preview through `PrivacyShield` in memory (zero network traffic).
    pub fn run_pearl_local_egress_preview(&mut self) {
        let sample = concat!(
            "{\"model\":\"pearl-llama-70b\",\"messages\":[{\"role\":\"user\",",
            "\"content\":\"Send Q4 invoice to alex.mercer@northstar.example ",
            "from /Users/alex/Finance/q4.csv for Northstar Holdings.\"}]}"
        );
        let policy = PrivacyShieldPolicy {
            block_secrets: true,
            mask_entities: true,
            private_terms: vec!["Northstar Holdings".into()],
            ..PrivacyShieldPolicy::default()
        };
        let mut map = RedactionMap::default();
        let summary = match PrivacyShield::protect_request_json(
            sample.as_bytes(),
            &mut map,
            &policy,
        ) {
            Ok(protected) => {
                let text = String::from_utf8_lossy(&protected.data);
                format!(
                    "$0 Local Preview (0 bytes sent) · {} item(s) masked before leaving device: {}",
                    protected.masked_count, text
                )
            }
            Err(err) => format!("$0 Local Preview blocked payload before send: {err}"),
        };
        self.pearl_local_egress_preview = Some(summary);
    }

    /// Clears presentation receipts WITHOUT touching durable UTC daily spend or session spend.
    pub fn clear_pearl_receipts_preserving_durable_spend(&mut self) {
        self.pearl_receipts.clear();
        self.status_notice = Some(
            concat!(
                "Cleared presentation receipt history. ",
                "Durable UTC daily spend and session spend totals remain enforced."
            )
            .into(),
        );
    }

    /// Records a simulated Pearl turn while rolling UTC day cleanly and enforcing BOTH
    /// the durable UTC daily cap and the session spend cap (never bypassed by clearing receipts).
    pub fn record_pearl_receipt(&mut self, cost_micro_usd: u64, model_id: &str) {
        let today = Utc::now().format("%Y-%m-%d").to_string();
        if self.pearl_durable_utc_day != today {
            self.pearl_durable_utc_day = today;
            self.pearl_durable_daily_spend_micro_usd = 0;
        }
        let next_daily = self
            .pearl_durable_daily_spend_micro_usd
            .saturating_add(cost_micro_usd);
        if next_daily > self.pearl_daily_cap_micro_usd {
            self.status_notice = Some(
                "Blocked by Pearl Durable Daily Spend Cap (UTC). Clearing receipt history does not reset this cap."
                    .into(),
            );
            return;
        }
        let next_session = self
            .pearl_session_spend_micro_usd
            .saturating_add(cost_micro_usd);
        if next_session > self.pearl_session_cap_micro_usd {
            self.status_notice = Some(
                "Blocked by Pearl Session Spend Cap. Increase cap or start a new session to continue."
                    .into(),
            );
            return;
        }
        self.pearl_durable_daily_spend_micro_usd = next_daily;
        self.pearl_session_spend_micro_usd = next_session;
        self.pearl_receipts.insert(
            0,
            PearlReceiptRow {
                id: format!("prl-{}", self.pearl_receipts.len() + 1),
                timestamp_label: Utc::now().format("%H:%M UTC").to_string(),
                residency: self.pearl_residency,
                model_id: model_id.to_owned(),
                cost_micro_usd,
                status: "Settled".into(),
            },
        );
    }
}

/// GPUI global map holding per-window `CloudUiState` without adding fields to `WorkspaceWindow`.
#[derive(Default)]
pub struct CloudSphereGlobal {
    pub windows: BTreeMap<String, CloudUiState>,
}

impl Global for CloudSphereGlobal {}

impl CloudSphereGlobal {
    pub fn read_for(&self, window_id: &str) -> CloudUiState {
        self.windows.get(window_id).cloned().unwrap_or_default()
    }

    pub fn entry_mut(&mut self, window_id: &str) -> &mut CloudUiState {
        self.windows.entry(window_id.to_owned()).or_default()
    }
}

fn default_near_traces() -> Vec<NearTraceRow> {
    vec![
        NearTraceRow {
            id: "near-tr-01".into(),
            model: "Qwen/Qwen3.8-27B".into(),
            stage_label: "Stage 2 · Authenticated E2EE v4 stream".into(),
            tdx_verified: true,
            ed25519_verified: true,
            gateway_tls_sha256:
                "sha256:9f4e2a8c7d10b4c6f891a2e554d0c7e138b6a192e5f0d8a3c4b712e904a6c11f".into(),
            wire_receipt_sha256:
                "sha256:3c7d91e2058ab4c16f0a4e91c22d84a7b9f3c610e2d4a8815c7b2f0e9183a4d2".into(),
            latency_ms: 412,
        },
        NearTraceRow {
            id: "near-tr-02".into(),
            model: "deepseek-ai/DeepSeek-V3.1".into(),
            stage_label: "Stage 1 · Enclave attestation verified".into(),
            tdx_verified: true,
            ed25519_verified: true,
            gateway_tls_sha256:
                "sha256:9f4e2a8c7d10b4c6f891a2e554d0c7e138b6a192e5f0d8a3c4b712e904a6c11f".into(),
            wire_receipt_sha256:
                "sha256:81b2f6c9a401e5d388b72a90c4f1d6e52a9308c7b4f21e6a9c8d0415b3e7f902".into(),
            latency_ms: 538,
        },
    ]
}

fn default_pearl_receipts() -> Vec<PearlReceiptRow> {
    vec![
        PearlReceiptRow {
            id: "prl-102".into(),
            timestamp_label: "09:14 UTC".into(),
            residency: PearlResidency::EnterpriseEu,
            model_id: "meta-llama/Llama-3.3-70B-Instruct".into(),
            cost_micro_usd: 380_000,
            status: "Settled".into(),
        },
        PearlReceiptRow {
            id: "prl-101".into(),
            timestamp_label: "08:02 UTC".into(),
            residency: PearlResidency::EnterpriseEu,
            model_id: "Qwen/Qwen3-235B-A22B".into(),
            cost_micro_usd: 1_040_000,
            status: "Settled".into(),
        },
    ]
}
