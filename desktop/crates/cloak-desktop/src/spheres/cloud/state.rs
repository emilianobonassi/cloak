//! Per-window Cloud & Credits UI state backed by `cloak_ui_kit::WindowStateStore`,
//! with automatic `on_window_closed` eviction, posture-stamped notices, Pearl draft-before-save
//! URL validation, and durable UTC daily spend.

use super::schema::{CloudProviderKey, CloudTab, is_cloud_tab_allowed};
use chrono::Utc;
use cloak_core::bridge::BridgeAsset;
use cloak_core::cloud_usage::ActivityRangeFilter;
use cloak_core::gray::{
    GRAY_DEFAULT_MODEL, GrayCatalogSnapshot, GrayKeyStatus, GrayRoutingHeaderConfig,
    GrayRoutingMode,
};
use cloak_core::pearl::{
    PEARL_EU_BASE_URL, PEARL_GLOBAL_BASE_URL, PearlResidency, StorePromptsPosture,
    validate_custom_base_url,
};
use cloak_core::privacy_shield::{PrivacyShield, PrivacyShieldPolicy, RedactionMap};
use cloak_core::provider_registry::{CloudPrivacyTag, RuntimePrivacyContext};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{
    BreakUiMode, WindowStateStore, WindowStoreGlobal, ensure_global_window_eviction,
};
use gpui_kit::component::input::InputState;
use gpui_kit::{App, Entity, Global, Subscription, Window};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OrbioModeTab {
    #[default]
    Incognito,
    Gateway,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OpenGradientTab {
    #[default]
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
pub struct StampedNote {
    pub text: String,
    pub stamp: CloudPostureStamp,
}

impl StampedNote {
    pub fn current(&self, live: CloudPostureStamp) -> Option<&str> {
        (self.stamp == live).then_some(self.text.as_str())
    }
}

#[derive(Debug, Clone)]
pub struct CloudUiState {
    pub active_tab: CloudTab,
    pub selected_tags: BTreeSet<CloudPrivacyTag>,
    pub analytics_range: ActivityRangeFilter,
    pub break_ui_mode: BreakUiMode,
    pub refresh_generation: u64,
    pub last_observed_tor: Option<bool>,
    pub terms_accepted: bool,
    pub vault_panel_open: bool,
    pub vault_status_note: Option<String>,
    pub bridge_origin: BridgeAsset,
    pub bridge_dest: BridgeAsset,
    pub bridge_amount_preset: &'static str,
    pub bridge_status_note: Option<StampedNote>,
    pub csv_export_preview_open: bool,
    pub token_tor: bool,
    pub orbio_tor: bool,
    pub prime_tor: bool,
    pub near_via_tor: bool,
    pub near_require_signature: bool,
    pub near_proof_inspector_open: bool,
    pub near_proof_verified_stamp: Option<CloudPostureStamp>,
    pub near_selected_trace_idx: usize,
    pub venice_pays_with_key: bool,
    pub venice_all_tiers: bool,
    pub venice_topup_open: bool,
    pub venice_rate_tier_filter: &'static str,
    pub orbio_mode: OrbioModeTab,
    pub orbio_pkce_status: Option<StampedNote>,
    pub og_mode: OpenGradientTab,
    pub og_settlement_private: bool,
    pub surplus_require_zdr: bool,
    pub surplus_permit2_cap_micro_usd: u64,
    pub openrouter_require_zdr: bool,
    pub openrouter_pkce_status: Option<StampedNote>,
    pub engy_require_zdr: bool,
    pub engy_region: &'static str,
    pub prime_show_gateway: bool,
    pub chutes_e2ee_enabled: bool,
    pub malibu_selected_model: String,
    pub malibu_attribution: bool,
    pub malibu_agent_route_note: Option<StampedNote>,
    pub gray_selected_model: String,
    pub gray_routing_mode: GrayRoutingMode,
    pub gray_trusted_hosts: bool,
    pub gray_exclude_relay_changes: bool,
    pub gray_via_tor: bool,
    pub gray_pin_ref_draft: String,
    pub gray_pin_ref_input: Option<Entity<InputState>>,
    pub gray_model_filter: String,
    pub gray_model_filter_input: Option<Entity<InputState>>,
    pub gray_catalog: Option<GrayCatalogSnapshot>,
    pub gray_catalog_loading: bool,
    pub gray_catalog_error: Option<String>,
    pub gray_key_status: Option<GrayKeyStatus>,
    pub gray_key_loading: bool,
    pub gray_key_error: Option<String>,
    pub gray_agent_route_note: Option<StampedNote>,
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
    pub blackthorn_loopback_port: u16,
    pub blackthorn_via_tor: bool,
    pub blackthorn_policy_verified_stamp: Option<CloudPostureStamp>,
    pub blackthorn_verify_details_open: bool,
    pub blackthorn_rekor_index: i64,
    pub selected_item_id: Option<String>,
    pub status_notice: Option<StampedNote>,
}

impl Default for CloudUiState {
    fn default() -> Self {
        Self {
            active_tab: CloudTab::Overview,
            selected_tags: BTreeSet::new(),
            analytics_range: ActivityRangeFilter::ThirtyDays,
            break_ui_mode: BreakUiMode::Normal,
            refresh_generation: 1,
            last_observed_tor: None,
            terms_accepted: false,
            vault_panel_open: false,
            vault_status_note: None,
            bridge_origin: BridgeAsset::BaseUsdc,
            bridge_dest: BridgeAsset::ArcUsdc,
            bridge_amount_preset: BridgeAsset::BaseUsdc.presets()[2],
            bridge_status_note: None,
            csv_export_preview_open: false,
            token_tor: false,
            orbio_tor: false,
            prime_tor: false,
            near_via_tor: false,
            near_require_signature: true,
            near_proof_inspector_open: false,
            near_proof_verified_stamp: None,
            near_selected_trace_idx: 0,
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
            gray_selected_model: GRAY_DEFAULT_MODEL.into(),
            gray_routing_mode: GrayRoutingMode::Standard,
            gray_trusted_hosts: true,
            gray_exclude_relay_changes: false,
            gray_via_tor: false,
            gray_pin_ref_draft: String::new(),
            gray_pin_ref_input: None,
            gray_model_filter: String::new(),
            gray_model_filter_input: None,
            gray_catalog: None,
            gray_catalog_loading: false,
            gray_catalog_error: None,
            gray_key_status: None,
            gray_key_loading: false,
            gray_key_error: None,
            gray_agent_route_note: None,
            pearl_residency: PearlResidency::EnterpriseEu,
            pearl_saved_custom_url: None,
            pearl_custom_url_draft: String::new(),
            pearl_url_input: None,
            pearl_url_error: None,
            pearl_store_prompts: StorePromptsPosture::UnknownUserDeclared,
            pearl_via_tor: false,
            pearl_daily_cap_micro_usd: 25_000_000,
            pearl_session_cap_micro_usd: 5_000_000,
            pearl_durable_utc_day: Utc::now().format("%Y-%m-%d").to_string(),
            pearl_durable_daily_spend_micro_usd: 0,
            pearl_session_spend_micro_usd: 0,
            pearl_receipts: Vec::new(),
            pearl_residency_verified_host: None,
            pearl_residency_verified_stamp: None,
            pearl_local_egress_preview: None,
            blackthorn_loopback_port: 8000,
            blackthorn_via_tor: false,
            blackthorn_policy_verified_stamp: None,
            blackthorn_verify_details_open: false,
            blackthorn_rekor_index: 4_123_639_605,
            selected_item_id: None,
            status_notice: None,
        }
    }
}

impl CloudUiState {
    /// Typed sub-route entry selecting the exact Cloud tab/provider & sub-mode while preserving
    /// case-sensitive `item_id`.
    pub fn apply_sub_route(&mut self, sub: Option<&str>, item_id: Option<&str>) {
        use CloudProviderKey as P;
        let norm = sub.map(|s| s.trim().to_ascii_lowercase());
        match norm.as_deref() {
            Some("orbio_incognito") => self.orbio_mode = OrbioModeTab::Incognito,
            Some("orbio_gateway") => self.orbio_mode = OrbioModeTab::Gateway,
            Some("opengradient_private") => self.og_mode = OpenGradientTab::PrivateOhttp,
            Some("opengradient_verified") => self.og_mode = OpenGradientTab::VerifiedX402,
            _ => {}
        }
        let target = match norm.as_deref() {
            Some("overview" | "wallets" | "") => CloudTab::Overview,
            Some("activity" | "usage" | "ledger") => CloudTab::Activity,
            Some("zkapi") => CloudTab::Provider(P::Zkapi),
            Some("near" | "near-ai") => CloudTab::Provider(P::Near),
            Some("phala") => CloudTab::Provider(P::Phala),
            Some("orbio" | "orbio_incognito" | "orbio_gateway") => CloudTab::Provider(P::Orbio),
            Some("opengradient" | "opengradient_private" | "opengradient_verified" | "og") => {
                CloudTab::Provider(P::OpenGradient)
            }
            Some("venice") => CloudTab::Provider(P::Venice),
            Some("surplus") => CloudTab::Provider(P::Surplus),
            Some("pearl" | "pearl-enterprise") => CloudTab::Provider(P::Pearl),
            Some("boundless" | "tempo") => CloudTab::Provider(P::Boundless),
            Some("prime" | "prime_inference" | "prime-inference") => {
                CloudTab::Provider(P::PrimeInference)
            }
            Some("openrouter") => CloudTab::Provider(P::OpenRouter),
            Some("engy" | "sn53") => CloudTab::Provider(P::Engy),
            Some("deepinfra") => CloudTab::Provider(P::DeepInfra),
            Some("akash" | "akashml" | "akash_ml") => CloudTab::Provider(P::AkashMl),
            Some("malibu") => CloudTab::Provider(P::Malibu),
            Some("gray" | "gray-ai" | "gray_ai" | "megaeth-gray" | "megaeth_gray") => {
                CloudTab::Provider(P::Gray)
            }
            Some("antseed" | "antseed_buyer") => CloudTab::Provider(P::Antseed),
            Some("chutes") => CloudTab::Provider(P::Chutes),
            Some("blackthorn" | "arcium") => CloudTab::Provider(P::Blackthorn),
            _ => self.active_tab,
        };
        let tab_changed = self.active_tab != target;
        self.active_tab = target;
        if let Some(id) = item_id.filter(|s| !s.is_empty()) {
            self.selected_item_id = Some(id.to_owned());
        } else if tab_changed {
            self.selected_item_id = None;
        }
    }

    pub fn privacy_context(&self, tor_running: bool) -> RuntimePrivacyContext {
        RuntimePrivacyContext {
            tor_running,
            token_tor: self.token_tor,
            near_tor: self.near_via_tor,
            orbio_tor: self.orbio_tor,
            prime_tor: self.prime_tor,
            surplus_require_zdr: self.surplus_require_zdr,
            venice_all_tiers: self.venice_all_tiers,
            openrouter_require_zdr: self.openrouter_require_zdr,
            engy_require_zdr: self.engy_require_zdr,
            prime_show_gateway: self.prime_show_gateway,
            chutes_e2ee_enabled: self.chutes_e2ee_enabled,
            gray_tor: self.gray_via_tor,
            gray_trusted_hosts: self.gray_trusted_hosts,
        }
    }

    pub fn gray_routing_config(&self) -> GrayRoutingHeaderConfig {
        let pin = self.gray_pin_ref_draft.trim();
        GrayRoutingHeaderConfig {
            mode: self.gray_routing_mode,
            trusted_hosts: self.gray_trusted_hosts,
            exclude_relay_changes: self.gray_exclude_relay_changes,
            allow_fallbacks: pin.is_empty(),
            session_affinity: true,
            only_refs: if pin.is_empty() {
                Vec::new()
            } else {
                vec![pin.to_owned()]
            },
            max_input_microusd_per_million: None,
            max_output_microusd_per_million: None,
        }
    }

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

    pub fn set_notice(&mut self, text: impl Into<String>, stamp: CloudPostureStamp) {
        self.status_notice = Some(StampedNote {
            text: text.into(),
            stamp,
        });
    }

    fn note_slots(&self) -> [&Option<StampedNote>; 6] {
        [
            &self.orbio_pkce_status,
            &self.openrouter_pkce_status,
            &self.bridge_status_note,
            &self.malibu_agent_route_note,
            &self.gray_agent_route_note,
            &self.status_notice,
        ]
    }

    pub fn needs_reconcile(
        &self,
        epoch: u64,
        gen_id: u64,
        profile: SecurityProfile,
        offline: bool,
        tor: bool,
    ) -> bool {
        if self.last_observed_tor != Some(tor) {
            return true;
        }
        let stamp = self.live_stamp(epoch, gen_id, profile, offline, tor);
        let clear = offline || profile == SecurityProfile::LocalOnly;
        let stale = |s: Option<CloudPostureStamp>, via_tor: bool| {
            s.is_some() && (clear || s != Some(stamp) || (via_tor && !tor))
        };
        if (clear && self.active_tab != CloudTab::Overview)
            || (!clear && !is_cloud_tab_allowed(self.active_tab, profile, offline))
        {
            return true;
        }
        stale(self.near_proof_verified_stamp, self.near_via_tor)
            || stale(self.pearl_residency_verified_stamp, self.pearl_via_tor)
            || (self.pearl_residency_verified_host.is_some()
                && (clear
                    || self.pearl_residency_verified_stamp != Some(stamp)
                    || (self.pearl_via_tor && !tor)))
            || stale(
                self.blackthorn_policy_verified_stamp,
                self.blackthorn_via_tor,
            )
            || self
                .note_slots()
                .iter()
                .any(|n| n.as_ref().is_some_and(|s| clear || s.stamp != stamp))
    }

    pub fn reconcile_posture_persistent(
        &mut self,
        epoch: u64,
        gen_id: u64,
        profile: SecurityProfile,
        offline: bool,
        tor: bool,
    ) -> CloudPostureStamp {
        if self.last_observed_tor.is_some_and(|prev| prev != tor) {
            self.refresh_generation = self.refresh_generation.saturating_add(1);
        }
        self.last_observed_tor = Some(tor);
        let stamp = self.live_stamp(epoch, gen_id, profile, offline, tor);
        let clear = offline || profile == SecurityProfile::LocalOnly;
        if clear || !is_cloud_tab_allowed(self.active_tab, profile, offline) {
            self.active_tab = CloudTab::Overview;
            self.selected_item_id = None;
        }
        if clear || self.near_proof_verified_stamp != Some(stamp) || (self.near_via_tor && !tor) {
            self.near_proof_verified_stamp = None;
        }
        if clear
            || self.pearl_residency_verified_stamp != Some(stamp)
            || (self.pearl_via_tor && !tor)
        {
            self.pearl_residency_verified_host = None;
            self.pearl_residency_verified_stamp = None;
        }
        if clear
            || self.blackthorn_policy_verified_stamp != Some(stamp)
            || (self.blackthorn_via_tor && !tor)
        {
            self.blackthorn_policy_verified_stamp = None;
        }
        for slot in [
            &mut self.orbio_pkce_status,
            &mut self.openrouter_pkce_status,
            &mut self.bridge_status_note,
            &mut self.malibu_agent_route_note,
            &mut self.gray_agent_route_note,
            &mut self.status_notice,
        ] {
            if clear || slot.as_ref().is_some_and(|n| n.stamp != stamp) {
                *slot = None;
            }
        }
        if clear || (self.gray_via_tor && !tor) {
            self.gray_catalog_loading = false;
            self.gray_key_loading = false;
            self.gray_key_status = None;
            self.gray_key_error = None;
        }
        stamp
    }

    pub fn save_pearl_custom_url(
        &mut self,
        raw_draft: &str,
        live_stamp: CloudPostureStamp,
    ) -> Option<String> {
        self.pearl_custom_url_draft = raw_draft.to_owned();
        match validate_custom_base_url(raw_draft) {
            Ok(norm) => {
                self.pearl_saved_custom_url = Some(norm.clone());
                self.pearl_custom_url_draft = norm.clone();
                self.pearl_residency = PearlResidency::EnterpriseCustom;
                self.pearl_url_error = None;
                self.pearl_residency_verified_host = None;
                self.pearl_residency_verified_stamp = None;
                self.refresh_generation = self.refresh_generation.saturating_add(1);
                let next = CloudPostureStamp {
                    local_gen: self.refresh_generation,
                    ..live_stamp
                };
                self.set_notice(
                    format!("Saved validated Enterprise Custom HTTPS endpoint: {norm}"),
                    next,
                );
                Some(norm)
            }
            Err(err) => {
                self.pearl_url_error = Some(err.to_string());
                None
            }
        }
    }

    pub fn discard_pearl_custom_url(&mut self) -> String {
        let saved = self.pearl_saved_custom_url.clone().unwrap_or_default();
        self.pearl_custom_url_draft = saved.clone();
        self.pearl_url_error = None;
        saved
    }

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

    pub fn verify_pearl_residency(
        &mut self,
        expected: CloudPostureStamp,
        live: CloudPostureStamp,
        live_draft: &str,
    ) {
        if expected != live
            || !is_cloud_tab_allowed(
                CloudTab::Provider(CloudProviderKey::Pearl),
                live.effective_profile,
                live.offline,
            )
        {
            return;
        }
        if self.pearl_via_tor && !live.tor_available {
            self.pearl_residency_verified_host = None;
            self.pearl_residency_verified_stamp = None;
            return self.set_notice(
                "Pearl Tor routing is enabled, but Tor is stopped — stopped instead of falling back to direct HTTPS.",
                live,
            );
        }
        if self.pearl_residency == PearlResidency::EnterpriseCustom
            && live_draft.trim() != self.pearl_saved_custom_url.as_deref().unwrap_or("")
        {
            self.pearl_url_error = Some(
                "Save or discard your Custom HTTPS URL draft before verifying residency.".into(),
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
                self.pearl_residency_verified_stamp = Some(live);
                self.pearl_url_error = None;
                self.set_notice(
                    format!("Residency verified: requests pin strictly to {host} (no fallback)."),
                    live,
                );
            }
            Err(msg) => self.pearl_url_error = Some(msg),
        }
    }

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
        self.pearl_local_egress_preview = Some(
            match PrivacyShield::protect_request_json(sample.as_bytes(), &mut map, &policy) {
                Ok(p) => format!(
                    "$0 Local Preview (0 bytes sent) · {} item(s) masked before leaving device: {}",
                    p.masked_count,
                    String::from_utf8_lossy(&p.data)
                ),
                Err(e) => format!("$0 Local Preview blocked payload before send: {e}"),
            },
        );
    }

    pub fn clear_pearl_receipts_preserving_durable_spend(&mut self, live: CloudPostureStamp) {
        self.pearl_receipts.clear();
        self.set_notice(
            "Cleared presentation receipt history. Durable UTC daily spend and session caps remain enforced.",
            live,
        );
    }

    pub fn record_pearl_test_turn(
        &mut self,
        cost_micro_usd: u64,
        model_id: &str,
        live: CloudPostureStamp,
    ) {
        if !is_cloud_tab_allowed(
            CloudTab::Provider(CloudProviderKey::Pearl),
            live.effective_profile,
            live.offline,
        ) {
            return;
        }
        if self.pearl_via_tor && !live.tor_available {
            return self.set_notice(
                "Blocked: Pearl Tor routing is enabled while Tor is stopped.",
                live,
            );
        }
        if let Err(msg) = self.pearl_active_endpoint() {
            self.pearl_url_error = Some(msg);
            return;
        }
        let today = Utc::now().format("%Y-%m-%d").to_string();
        if self.pearl_durable_utc_day != today {
            self.pearl_durable_utc_day = today;
            self.pearl_durable_daily_spend_micro_usd = 0;
        }
        let next_daily = self
            .pearl_durable_daily_spend_micro_usd
            .saturating_add(cost_micro_usd);
        if next_daily > self.pearl_daily_cap_micro_usd {
            return self.set_notice(
                "Blocked by Pearl Durable Daily Spend Cap (UTC). Clearing receipts never resets this cap.",
                live,
            );
        }
        let next_sess = self
            .pearl_session_spend_micro_usd
            .saturating_add(cost_micro_usd);
        if next_sess > self.pearl_session_cap_micro_usd {
            return self.set_notice(
                "Blocked by Pearl Session Spend Cap. Increase cap or start a new session to continue.",
                live,
            );
        }
        self.pearl_durable_daily_spend_micro_usd = next_daily;
        self.pearl_session_spend_micro_usd = next_sess;
        self.pearl_receipts.insert(
            0,
            PearlReceiptRow {
                id: format!("prl-{}", self.pearl_receipts.len() + 1),
                timestamp_label: Utc::now().format("%H:%M UTC").to_string(),
                residency: self.pearl_residency,
                model_id: model_id.to_owned(),
                cost_micro_usd,
                status: "Settled (test)".into(),
            },
        );
    }
}

/// GPUI global map holding per-window `CloudUiState` + eviction subscriptions.
#[derive(Default)]
pub struct CloudSphereGlobal(pub WindowStateStore<CloudUiState>);

impl Global for CloudSphereGlobal {}

impl WindowStoreGlobal<CloudUiState> for CloudSphereGlobal {
    fn store(&self) -> &WindowStateStore<CloudUiState> {
        &self.0
    }
    fn store_mut(&mut self) -> &mut WindowStateStore<CloudUiState> {
        &mut self.0
    }
}

impl CloudSphereGlobal {
    pub fn read_for(&self, window_id: &str) -> CloudUiState {
        self.0.read_for(window_id)
    }
    pub fn entry_mut(&mut self, window_id: &str) -> &mut CloudUiState {
        self.0.entry_mut(window_id)
    }
    pub fn add_subscription(&mut self, window_id: &str, sub: Subscription) {
        self.0.add_subscription(window_id, sub);
    }
    pub fn ensure_window_eviction(window_id: &str, window: &mut Window, cx: &mut App) {
        ensure_global_window_eviction::<CloudUiState, Self>(window_id, window, cx);
    }
}
