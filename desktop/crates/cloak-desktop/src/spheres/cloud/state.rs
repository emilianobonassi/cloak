//! Per-window Cloud & Credits UI state backed by `cloak_ui_kit::WindowStateStore`,
//! with automatic `on_window_closed` eviction, posture-stamped notices, Pearl draft-before-save
//! URL validation, and durable UTC daily spend.

use super::schema::{CloudProviderKey, CloudTab, is_cloud_tab_allowed};
use chrono::Utc;
use cloak_core::bridge::{BridgeAsset, RelayBridgeQuote};
use cloak_core::cloud_usage::ActivityRangeFilter;
use cloak_core::credentials::WalletSigningKey as SecretBuf;
use cloak_core::pearl::{
    PEARL_EU_BASE_URL, PEARL_GLOBAL_BASE_URL, PearlResidency, StorePromptsPosture,
    validate_custom_base_url,
};
use cloak_core::privacy_shield::{PrivacyShield, PrivacyShieldPolicy, RedactionMap};
use cloak_core::provider_registry::{CloudPrivacyTag, RuntimePrivacyContext};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{WindowStateStore, WindowStoreGlobal, ensure_global_window_eviction};
use gpui_kit::component::input::InputState;
use gpui_kit::{App, Entity, Global, Subscription, Window};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex};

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

type CloudAbortFn = Box<dyn FnOnce() + Send>;

struct CloudAbortInner(Mutex<Option<CloudAbortFn>>);

impl Drop for CloudAbortInner {
    fn drop(&mut self) {
        if let Some(cancel) = self.0.lock().unwrap_or_else(|e| e.into_inner()).take() {
            cancel();
        }
    }
}

/// Cloneable RAII-style abort slot for cancelling in-flight background Tokio HTTP tasks
/// immediately on privacy downgrade, lock, Tor drop, route change, or window eviction.
#[derive(Clone, Default)]
pub struct CloudAbortSlot(Arc<CloudAbortInner>);

impl Default for CloudAbortInner {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

impl fmt::Debug for CloudAbortSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let active = self.0.0.lock().map(|g| g.is_some()).unwrap_or(false);
        f.debug_struct("CloudAbortSlot")
            .field("active", &active)
            .finish()
    }
}

impl CloudAbortSlot {
    pub fn arm(&self, cancel: impl FnOnce() + Send + 'static) {
        let prev = self
            .0
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(Box::new(cancel));
        if let Some(old) = prev {
            old();
        }
    }

    pub fn abort_now(&self) {
        let prev = self.0.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(old) = prev {
            old();
        }
    }

    pub fn disarm(&self) {
        self.0.0.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}

/// In-memory single-use OpenRouter PKCE session with redacted Debug and explicit clear.
#[derive(Clone)]
pub struct OpenRouterPendingPkce {
    pub auth_url: String,
    pub state: String,
    pub expires_at_unix: i64,
    verifier: Arc<Mutex<Option<SecretBuf>>>,
}

impl fmt::Debug for OpenRouterPendingPkce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenRouterPendingPkce")
            .field("auth_url", &self.auth_url)
            .field("state", &"<redacted>")
            .field("expires_at_unix", &self.expires_at_unix)
            .field("verifier", &"<redacted>")
            .finish()
    }
}

impl OpenRouterPendingPkce {
    pub fn new(auth_url: String, state: String, expires_at_unix: i64, verifier: SecretBuf) -> Self {
        Self {
            auth_url,
            state,
            expires_at_unix,
            verifier: Arc::new(Mutex::new(Some(verifier))),
        }
    }

    pub fn take_verifier(&self) -> Option<SecretBuf> {
        self.verifier
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    pub fn clear(&self) {
        drop(
            self.verifier
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take(),
        );
    }
}

/// Safe secret-free snapshot of `EncryptedCredentialStore` and Orbio OAuth state on disk.
#[derive(Debug, Clone, Default)]
pub struct ProviderVaultSnapshot {
    pub loaded: bool,
    pub configured_keys: BTreeMap<String, String>,
    pub wallet_addresses: BTreeMap<String, String>,
    pub backing_label: String,
    pub orbio_oauth_state: Option<String>,
    pub orbio_balance_label: Option<String>,
    pub opengradient_auth_present: bool,
    pub vault_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProviderHealthReport {
    pub ok: bool,
    pub summary: String,
    pub detail: Option<String>,
    pub stamp: CloudPostureStamp,
}

#[derive(Debug, Clone)]
pub struct VeniceLiveRateRow {
    pub model_id: String,
    pub tier: String,
    pub rpm: Option<u64>,
    pub tpm: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct VeniceLiveSnapshot {
    pub diem_balance: Option<String>,
    pub usd_balance: Option<String>,
    pub rates: Vec<VeniceLiveRateRow>,
    pub stamp: CloudPostureStamp,
}

#[derive(Debug, Clone)]
pub struct LiveBridgeQuoteView {
    pub quote: RelayBridgeQuote,
    pub circle_cctp_fee_bps: Option<u64>,
    pub policy_violation: Option<String>,
    pub wallet_ready: bool,
    pub via_tor: bool,
    pub stamp: CloudPostureStamp,
}

#[derive(Debug, Clone)]
pub struct VaultDiskReport {
    pub scanned_dir: String,
    pub valid_envelopes: usize,
    pub corrupt_envelopes: usize,
    pub symlink_refused: usize,
    pub keystore_status: String,
    pub keystore_corrupt: bool,
    pub local_wallet_count: usize,
    pub configured_key_count: usize,
    pub corrupt_details: Vec<String>,
}

#[cfg(unix)]
fn is_valid_owned_tor_socket(path: &Path) -> bool {
    use std::os::unix::fs::FileTypeExt as _;
    cloak_core::storage::reject_symlink_path(path).is_ok()
        && cloak_core::storage::unix_socket_owned_by_self(path)
        && std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket())
}

/// Discovers a live managed Tor SOCKS5 proxy without ever hardcoding port 9050.
pub(super) fn discover_live_tor_proxy_in(data_dir: &Path, tor_available: bool) -> Option<String> {
    if !tor_available {
        return None;
    }
    if let Some(port) = std::env::var("CLOAK_TOR_SOCKS_PORT")
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|&p| p > 0)
    {
        return Some(format!("socks5h://127.0.0.1:{port}"));
    }
    #[cfg(unix)]
    {
        if let Some(unix) = std::env::var("CLOAK_TOR_SOCKS_UNIX")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty() && is_valid_owned_tor_socket(Path::new(s)))
        {
            return Some(unix);
        }
        let mut candidates = vec![
            cloak_core::tor::default_tor_unix_socket_path(&data_dir.join("run")),
            cloak_core::tor::default_tor_unix_socket_path(data_dir),
            cloak_core::tor::default_tor_unix_socket_path(&data_dir.join("tor")),
        ];
        if data_dir == cloak_core::storage::default_data_dir() {
            candidates.push(cloak_core::tor::default_tor_unix_socket_path(
                &cloak_core::storage::default_runtime_dir(),
            ));
        }
        for sock in candidates {
            if is_valid_owned_tor_socket(&sock)
                && let Some(s) = sock.to_str()
            {
                return Some(s.to_owned());
            }
        }
    }
    #[cfg(not(unix))]
    let _ = data_dir;
    None
}

/// Masks a stored secret so raw API key characters never appear in UI, logs, or notices.
pub(super) fn mask_secret_hint(raw: &str) -> String {
    let trimmed = raw.trim();
    let count = trimmed.chars().count();
    if count < 12 {
        return "•••••• (saved)".into();
    }
    let prefix: String = trimmed.chars().take(3).collect();
    let suffix: String = trimmed
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{prefix}••••{suffix}")
}

#[derive(Debug, Clone)]
pub struct CloudUiState {
    pub active_tab: CloudTab,
    pub providers_menu_open: bool,
    pub selected_tags: BTreeSet<CloudPrivacyTag>,
    pub analytics_range: ActivityRangeFilter,
    pub refresh_generation: u64,
    pub last_observed_tor: Option<bool>,
    pub last_observed_posture: Option<(u64, u64, SecurityProfile, bool, bool)>,
    pub terms_accepted: bool,
    pub vault_panel_open: bool,
    pub vault_status_note: Option<String>,
    pub vault_snapshot: ProviderVaultSnapshot,
    pub vault_scan_gen: u64,
    pub vault_scan_busy: bool,
    pub vault_op_gen: u64,
    pub vault_busy: bool,
    pub session_observer_bound: bool,
    pub last_observed_locked: Option<bool>,
    pub vault_disk_report: Option<VaultDiskReport>,
    pub vault_passphrase_input: Option<Entity<InputState>>,
    pub vault_confirm_input: Option<Entity<InputState>>,
    pub pending_vault_passphrase: Option<Arc<Mutex<Option<SecretBuf>>>>,
    pub provider_key_inputs: BTreeMap<String, Entity<InputState>>,
    pub provider_key_busy: bool,
    pub provider_key_gen: u64,
    pub provider_health_gen: u64,
    pub provider_health_busy: Option<CloudProviderKey>,
    pub provider_health: HashMap<CloudProviderKey, ProviderHealthReport>,
    pub provider_health_abort: CloudAbortSlot,
    pub venice_live: Option<VeniceLiveSnapshot>,
    pub orbio_auth_url: Option<StampedNote>,
    pub openrouter_pending_pkce: Option<OpenRouterPendingPkce>,
    pub bridge_origin: BridgeAsset,
    pub bridge_dest: BridgeAsset,
    pub bridge_amount_preset: &'static str,
    pub bridge_status_note: Option<StampedNote>,
    pub bridge_quote_gen: u64,
    pub bridge_quote_busy: bool,
    pub bridge_live_quote: Option<LiveBridgeQuoteView>,
    pub bridge_quote_abort: CloudAbortSlot,
    pub bridge_journal_loaded: bool,
    pub bridge_journal_gen: u64,
    pub bridge_pending_burns_count: usize,
    pub bridge_journal_note: Option<String>,
    pub csv_export_preview_open: bool,
    pub hydrated_from_config: bool,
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
            providers_menu_open: false,
            selected_tags: BTreeSet::new(),
            analytics_range: ActivityRangeFilter::ThirtyDays,
            refresh_generation: 1,
            last_observed_tor: None,
            last_observed_posture: None,
            terms_accepted: false,
            vault_panel_open: false,
            vault_status_note: None,
            vault_snapshot: ProviderVaultSnapshot::default(),
            vault_scan_gen: 1,
            vault_scan_busy: false,
            vault_op_gen: 1,
            vault_busy: false,
            session_observer_bound: false,
            last_observed_locked: None,
            vault_disk_report: None,
            vault_passphrase_input: None,
            vault_confirm_input: None,
            pending_vault_passphrase: None,
            provider_key_inputs: BTreeMap::new(),
            provider_key_busy: false,
            provider_key_gen: 1,
            provider_health_gen: 1,
            provider_health_busy: None,
            provider_health: HashMap::new(),
            provider_health_abort: CloudAbortSlot::default(),
            venice_live: None,
            orbio_auth_url: None,
            openrouter_pending_pkce: None,
            bridge_origin: BridgeAsset::BaseUsdc,
            bridge_dest: BridgeAsset::ArcUsdc,
            bridge_amount_preset: BridgeAsset::BaseUsdc.presets()[2],
            bridge_status_note: None,
            bridge_quote_gen: 1,
            bridge_quote_busy: false,
            bridge_live_quote: None,
            bridge_quote_abort: CloudAbortSlot::default(),
            bridge_journal_loaded: false,
            bridge_journal_gen: 1,
            bridge_pending_burns_count: 0,
            bridge_journal_note: None,
            csv_export_preview_open: false,
            hydrated_from_config: false,
            token_tor: true,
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
            Some("antseed" | "antseed_buyer") => CloudTab::Provider(P::Antseed),
            Some("chutes") => CloudTab::Provider(P::Chutes),
            Some("blackthorn" | "arcium") => CloudTab::Provider(P::Blackthorn),
            _ => self.active_tab,
        };
        let tab_changed = self.active_tab != target;
        self.active_tab = target;
        self.providers_menu_open = false;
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

    pub fn provider_uses_tor(&self, key: CloudProviderKey, profile: SecurityProfile) -> bool {
        if profile == SecurityProfile::AnonCloud || key == CloudProviderKey::Zkapi {
            return true;
        }
        match key {
            CloudProviderKey::Near => self.near_via_tor,
            CloudProviderKey::Venice | CloudProviderKey::Surplus | CloudProviderKey::Boundless => {
                self.token_tor
            }
            CloudProviderKey::Orbio => self.orbio_tor,
            CloudProviderKey::PrimeInference => self.prime_tor,
            CloudProviderKey::Pearl => self.pearl_via_tor,
            CloudProviderKey::Blackthorn => self.blackthorn_via_tor,
            CloudProviderKey::Antseed => false,
            _ => self.token_tor,
        }
    }

    pub fn abort_in_flight_network_ops(&mut self) {
        self.provider_health_abort.abort_now();
        self.bridge_quote_abort.abort_now();
        self.provider_health_gen = self.provider_health_gen.saturating_add(1);
        self.bridge_quote_gen = self.bridge_quote_gen.saturating_add(1);
        self.provider_health_busy = None;
        self.bridge_quote_busy = false;
    }

    /// Immediately drops masked secret inputs, clears ephemeral PKCE material, aborts in-flight
    /// remote tasks, and fences pending vault/key operations whenever Cloak locks.
    pub fn hydrate_from_route_settings(&mut self, rs: &cloak_desktop_service::CloudRouteSettings) {
        self.token_tor = rs.token_tor;
        self.near_via_tor = rs.near_tor;
        self.orbio_tor = rs.orbio_tor;
        self.prime_tor = rs.prime_tor;
        self.near_require_signature = rs.near_require_signature;
        self.venice_all_tiers = rs.venice_all_tiers;
        self.surplus_require_zdr = rs.surplus_require_zdr;
        self.openrouter_require_zdr = rs.openrouter_require_zdr;
        self.engy_require_zdr = rs.engy_require_zdr;
        self.prime_show_gateway = rs.prime_show_gateway_models;
        self.chutes_e2ee_enabled = rs.chutes_e2ee_enabled;
        self.malibu_attribution = rs.malibu_attribution;
        self.pearl_residency = rs.pearl_residency;
        self.hydrated_from_config = true;
    }

    pub fn on_session_locked(&mut self) {
        self.hydrated_from_config = false;
        self.last_observed_locked = Some(true);
        self.abort_in_flight_network_ops();
        self.provider_key_inputs.clear();
        self.vault_passphrase_input = None;
        self.vault_confirm_input = None;
        if let Some(slot) = self.pending_vault_passphrase.take()
            && let Ok(mut guard) = slot.lock()
        {
            *guard = None;
        }
        if let Some(pkce) = self.openrouter_pending_pkce.take() {
            pkce.clear();
        }
        self.orbio_auth_url = None;
        self.provider_key_gen = self.provider_key_gen.saturating_add(1);
        self.provider_key_busy = false;
        self.vault_op_gen = self.vault_op_gen.saturating_add(1);
        self.vault_busy = false;
        self.vault_scan_gen = self.vault_scan_gen.saturating_add(1);
        self.vault_scan_busy = false;
        self.vault_snapshot = ProviderVaultSnapshot::default();
        self.venice_live = None;
        self.provider_health.clear();
        self.vault_status_note = None;
        self.vault_disk_report = None;
        self.bridge_live_quote = None;
        self.bridge_status_note = None;
        self.bridge_journal_gen = self.bridge_journal_gen.saturating_add(1);
        self.bridge_journal_loaded = false;
        self.bridge_pending_burns_count = 0;
        self.bridge_journal_note = None;
    }

    fn note_slots(&self) -> [&Option<StampedNote>; 6] {
        [
            &self.orbio_pkce_status,
            &self.orbio_auth_url,
            &self.openrouter_pkce_status,
            &self.bridge_status_note,
            &self.malibu_agent_route_note,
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
        if self.last_observed_tor != Some(tor)
            || self.last_observed_posture != Some((epoch, gen_id, profile, offline, tor))
        {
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
        let has_stale_health = self
            .provider_health
            .values()
            .any(|r| clear || r.stamp != stamp);
        let has_stale_bridge = self
            .bridge_live_quote
            .as_ref()
            .is_some_and(|q| clear || q.stamp != stamp);
        let has_stale_venice = self
            .venice_live
            .as_ref()
            .is_some_and(|v| clear || v.stamp != stamp);
        has_stale_health
            || has_stale_bridge
            || has_stale_venice
            || (clear && (self.provider_health_busy.is_some() || self.bridge_quote_busy))
            || (clear && self.openrouter_pending_pkce.is_some())
            || stale(self.near_proof_verified_stamp, self.near_via_tor)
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
        let posture_tuple = (epoch, gen_id, profile, offline, tor);
        let posture_changed = self
            .last_observed_posture
            .is_some_and(|prev| prev != posture_tuple);
        if self.last_observed_tor.is_some_and(|prev| prev != tor) {
            self.refresh_generation = self.refresh_generation.saturating_add(1);
        }
        self.last_observed_tor = Some(tor);
        self.last_observed_posture = Some(posture_tuple);
        let stamp = self.live_stamp(epoch, gen_id, profile, offline, tor);
        let clear = offline || profile == SecurityProfile::LocalOnly;
        if clear || posture_changed {
            self.abort_in_flight_network_ops();
        }
        if clear || !is_cloud_tab_allowed(self.active_tab, profile, offline) {
            self.active_tab = CloudTab::Overview;
            self.providers_menu_open = false;
            self.selected_item_id = None;
        }
        if clear {
            self.provider_health.clear();
            self.venice_live = None;
            self.bridge_live_quote = None;
            if let Some(pkce) = self.openrouter_pending_pkce.take() {
                pkce.clear();
            }
        } else {
            self.provider_health.retain(|_, r| r.stamp == stamp);
            if self.venice_live.as_ref().is_some_and(|v| v.stamp != stamp) {
                self.venice_live = None;
            }
            if self
                .bridge_live_quote
                .as_ref()
                .is_some_and(|q| q.stamp != stamp)
            {
                self.bridge_live_quote = None;
            }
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
            &mut self.orbio_auth_url,
            &mut self.openrouter_pkce_status,
            &mut self.bridge_status_note,
            &mut self.malibu_agent_route_note,
            &mut self.status_notice,
        ] {
            if clear || slot.as_ref().is_some_and(|n| n.stamp != stamp) {
                *slot = None;
            }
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
