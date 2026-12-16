//! Per-window Private Funds UI state stored in a GPUI `Global` registry keyed by `window_id`,
//! enforcing monotonic generation tokens, edge-triggered unconditional teardown, and durable accounting.

use std::collections::{BTreeMap, BTreeSet};

use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    AllowanceBadgeState, MONERIUM_DEFAULT_DAILY_CAP_CENTS, MoneriumDailyCapLedger,
    PrivateClearSignPlan, PrivateFundsRailId, SealBackupGate, contains_banking_pii_or_secret,
};
use cloak_ui_kit::BreakUiMode;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use crate::state::AppSession;
use crate::workspace::WorkspaceWindow;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActivePrivateModal {
    #[default]
    None,
    ClearSign,
    HardwareSigner,
    AllowanceManager,
    PrivacyAudit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NativeSignerSubTab {
    #[default]
    Allowances,
    SafeZodiac,
    LocalDeFi,
    HardwareClearSign,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LocalDefiModule {
    #[default]
    LadderCowTwap,
    AllowanceTools,
    Morpho,
    Ens,
}

impl LocalDefiModule {
    pub const fn label(self) -> &'static str {
        match self {
            Self::LadderCowTwap => "Ladder / CoW TWAP",
            Self::AllowanceTools => "Allowance",
            Self::Morpho => "Morpho",
            Self::Ens => "ENS",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::LadderCowTwap => "CoW TWAP / Ladder standing orders (requires Safe ERC-1271).",
            Self::AllowanceTools => "Exact-amount ERC-20 approve / zero-allowance revoke.",
            Self::Morpho => "Morpho Vault Earn deposit/withdraw with exact atomic units.",
            Self::Ens => "ENS primary reverse name, forward address, and text records over Tor.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PqaiDevnetChoice {
    #[default]
    HegotaDevnet0,
    DaisugiArchived,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AztecNetworkChoice {
    #[default]
    TestnetAlpha,
    LocalSandbox,
}

impl AztecNetworkChoice {
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::TestnetAlpha => "aztec-testnet",
            Self::LocalSandbox => "aztec-sandbox",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::TestnetAlpha => "Testnet Alpha",
            Self::LocalSandbox => "Local Sandbox",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MoneriumEnvChoice {
    #[default]
    Sandbox,
    Production,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowanceItem {
    pub id: String,
    pub token_symbol: String,
    pub token_address: String,
    pub spender_label: String,
    pub spender_address: String,
    pub amount_display: String,
    pub state: AllowanceBadgeState,
}

#[derive(Debug, Clone)]
pub struct SharedInputs {
    pub filter: Entity<InputState>,
    pub amount: Entity<InputState>,
    pub recipient: Entity<InputState>,
    pub memo: Entity<InputState>,
    pub safe_addr: Entity<InputState>,
}

#[derive(Clone)]
pub struct PrivateFundsUiState {
    pub terms_accepted: bool,
    pub active_rail: PrivateFundsRailId,
    pub rail_sidebar_open: bool,
    pub privacy_shield_hidden: bool,
    pub active_modal: ActivePrivateModal,
    pub break_ui_mode: BreakUiMode,
    pub ui_generation: u64,
    pub last_service_generation: u64,
    pub last_policy_epoch: u64,
    pub last_profile: Option<SecurityProfile>,
    pub last_offline: bool,
    pub last_locked: bool,
    pub last_tor_available: bool,
    pub status_banner: Option<String>,
    pub error_banner: Option<String>,
    pub clear_sign_plan: Option<PrivateClearSignPlan>,
    pub clear_sign_acks: BTreeSet<String>,
    pub clear_sign_mutated_banner: Option<String>,
    pub clear_sign_dry_run_confirmed: bool,
    pub clear_sign_revision: u64,
    pub monerium_staged_order: Option<(String, u64, u64)>,
    pub staged_revoke_allowance_id: Option<String>,
    pub filter_query: String,
    pub amount_draft: String,
    pub recipient_draft: String,
    pub memo_draft: String,
    pub safe_address_draft: String,
    pub inputs: Option<SharedInputs>,
    pub rail_list_scroll: UniformListScrollHandle,
    pub modal_allowance_scroll: UniformListScrollHandle,
    pub ppv2_chain: &'static str,
    pub ppv2_pack_installed: bool,
    pub ppv2_ens_resolved: Option<(String, String)>,
    pub ppv2_unknown_outcome_pending: bool,
    pub railgun_viewing_key_revealed: Option<String>,
    pub railgun_self_link_warning: Option<String>,
    pub zcash_pack_installed: bool,
    pub zcash_synced_height: u64,
    pub zcash_tip_height: u64,
    pub zcash_unknown_outcome_txs: Vec<String>,
    pub pqai_devnet: PqaiDevnetChoice,
    pub pqai_dry_run_note: Option<String>,
    pub tacit_vanity_running: bool,
    pub tacit_vanity_gen: u64,
    pub tacit_vanity_iterations: u64,
    pub tacit_prover_running: bool,
    pub tacit_prover_binary_verified: bool,
    pub tacit_pool_mining_opt_in: bool,
    pub seal_binary_sha256: Option<String>,
    pub seal_backup_gate: SealBackupGate,
    pub seal_quote_ready: Option<String>,
    pub seal_quote_amount_snapshot: String,
    pub aztec_network: AztecNetworkChoice,
    pub aztec_pack_installed: bool,
    pub aztec_backup_exported: bool,
    pub aztec_revolut_step: u8,
    pub aztec_fiat_currency: &'static str,
    pub aztec_target_asset: &'static str,
    pub aztec_zktls_scheme: &'static str,
    pub aztec_revtag: String,
    pub aztec_handoff_qr: Option<String>,
    pub aztec_needs_reconcile: bool,
    pub zama_wrapper_valid: bool,
    pub zama_wrapper_revoked: bool,
    pub zama_unwrap_ready_to_finish: bool,
    pub zama_interrupted_reconcile_count: usize,
    pub zama_auditor_grant_active: bool,
    pub monerium_env: MoneriumEnvChoice,
    pub monerium_prod_opted_in: bool,
    pub monerium_oauth_connected: bool,
    pub monerium_iban_draft: String,
    pub monerium_eur_draft: String,
    pub monerium_ledger: MoneriumDailyCapLedger,
    pub gnosis_selected_dest: String,
    pub gnosis_connected: bool,
    pub gnosis_connecting_gen: Option<u64>,
    pub gnosis_binaries_verified: bool,
    pub signer_sub_tab: NativeSignerSubTab,
    pub defi_module: LocalDefiModule,
    pub safe_use_mode: bool,
    pub safe_zodiac_cap_micro_usd: u64,
    pub allowances: Vec<AllowanceItem>,
}

impl Default for PrivateFundsUiState {
    fn default() -> Self {
        Self {
            terms_accepted: false,
            active_rail: PrivateFundsRailId::Overview,
            rail_sidebar_open: true,
            privacy_shield_hidden: false,
            active_modal: ActivePrivateModal::None,
            break_ui_mode: BreakUiMode::Normal,
            ui_generation: 1,
            last_service_generation: 0,
            last_policy_epoch: 0,
            last_profile: None,
            last_offline: false,
            last_locked: false,
            last_tor_available: true,
            status_banner: None,
            error_banner: None,
            clear_sign_plan: None,
            clear_sign_acks: BTreeSet::new(),
            clear_sign_mutated_banner: None,
            clear_sign_dry_run_confirmed: false,
            clear_sign_revision: 1,
            monerium_staged_order: None,
            staged_revoke_allowance_id: None,
            filter_query: String::new(),
            amount_draft: "25.00".into(),
            recipient_draft: "DE89370400440532013000".into(),
            memo_draft: String::new(),
            safe_address_draft: "0x29fcB43b46531BcA003ddC8FCB67FFE91900C762".into(),
            inputs: None,
            rail_list_scroll: UniformListScrollHandle::new(),
            modal_allowance_scroll: UniformListScrollHandle::new(),
            ppv2_chain: "Base",
            ppv2_pack_installed: false,
            ppv2_ens_resolved: None,
            ppv2_unknown_outcome_pending: true,
            railgun_viewing_key_revealed: None,
            railgun_self_link_warning: None,
            zcash_pack_installed: false,
            zcash_synced_height: 3_184_220,
            zcash_tip_height: 3_184_500,
            zcash_unknown_outcome_txs: vec![
                "0x9d41e3b81f2a7091c5d6e4a8b0f2134567890abcdef1234567890abcdef12345".into(),
            ],
            pqai_devnet: PqaiDevnetChoice::HegotaDevnet0,
            pqai_dry_run_note: None,
            tacit_vanity_running: false,
            tacit_vanity_gen: 0,
            tacit_vanity_iterations: 0,
            tacit_prover_running: false,
            tacit_prover_binary_verified: false,
            tacit_pool_mining_opt_in: false,
            seal_binary_sha256: None,
            seal_backup_gate: SealBackupGate::NotExported,
            seal_quote_ready: None,
            seal_quote_amount_snapshot: String::new(),
            aztec_network: AztecNetworkChoice::TestnetAlpha,
            aztec_pack_installed: false,
            aztec_backup_exported: false,
            aztec_revolut_step: 1,
            aztec_fiat_currency: "EUR",
            aztec_target_asset: "OXDAI",
            aztec_zktls_scheme: "peer_tee_nitro_v3",
            aztec_revtag: "alice.regents".into(),
            aztec_handoff_qr: None,
            aztec_needs_reconcile: false,
            zama_wrapper_valid: true,
            zama_wrapper_revoked: false,
            zama_unwrap_ready_to_finish: true,
            zama_interrupted_reconcile_count: 1,
            zama_auditor_grant_active: true,
            monerium_env: MoneriumEnvChoice::Sandbox,
            monerium_prod_opted_in: false,
            monerium_oauth_connected: false,
            monerium_iban_draft: "DE89 3704 0044 0532 0130 00".into(),
            monerium_eur_draft: "125.50".into(),
            monerium_ledger: MoneriumDailyCapLedger {
                daily_cap_cents: MONERIUM_DEFAULT_DAILY_CAP_CENTS,
                ..MoneriumDailyCapLedger::default()
            },
            gnosis_selected_dest: "ch-zurich-hopr-01".into(),
            gnosis_connected: false,
            gnosis_connecting_gen: None,
            gnosis_binaries_verified: false,
            signer_sub_tab: NativeSignerSubTab::Allowances,
            defi_module: LocalDefiModule::LadderCowTwap,
            safe_use_mode: true,
            safe_zodiac_cap_micro_usd: 500_000_000,
            allowances: [
                (
                    "allow-permit2-usdc",
                    "USDC",
                    "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48",
                    "Uniswap Permit2",
                    "0x000000000022D473030F116dDEE9F6B43aC78BA3",
                    "Unlimited USDC",
                    AllowanceBadgeState::UnlimitedRisk,
                ),
                (
                    "allow-cow-weth",
                    "WETH",
                    "0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2",
                    "CoW VaultRelayer",
                    "0xC92E8bdf79f0507f65a392b0ab4667716BFE0110",
                    "1.5000 WETH",
                    AllowanceBadgeState::BoundedActive,
                ),
                (
                    "allow-morpho-usdc",
                    "USDC",
                    "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913",
                    "Morpho Blue Base",
                    "0xBBBBBbbBBb9cC5e90e3b3Af64bdAF62C37EEFFCb",
                    "0 USDC (pending)",
                    AllowanceBadgeState::RevokePending,
                ),
                (
                    "allow-legacy-router",
                    "DAI",
                    "0x6B175474E89094C44Da98b954EedeAC495271d0F",
                    "Legacy Router v2",
                    "0x7a250d5630B4cF539739dF2C5dAcb4c659F2488D",
                    "0 DAI",
                    AllowanceBadgeState::RevokedVerified,
                ),
            ]
            .into_iter()
            .map(|(id, sym, tok, lbl, sp, amt, state)| AllowanceItem {
                id: id.into(),
                token_symbol: sym.into(),
                token_address: tok.into(),
                spender_label: lbl.into(),
                spender_address: sp.into(),
                amount_display: amt.into(),
                state,
            })
            .collect(),
        }
    }
}

impl PrivateFundsUiState {
    pub fn bump_generation(&mut self) -> u64 {
        self.ui_generation = self.ui_generation.saturating_add(1);
        self.ui_generation
    }

    pub fn sync_with_session(&mut self, sess: &AppSession) {
        let initial = self.last_profile.is_none();
        let restricted =
            sess.security_profile == SecurityProfile::LocalOnly || sess.offline_session_enforced;
        let was_restricted =
            self.last_offline || self.last_profile == Some(SecurityProfile::LocalOnly);
        let became_restricted = restricted && (initial || !was_restricted);
        let gen_changed = !initial && self.last_service_generation != sess.service_generation;
        let epoch_changed = !initial && self.last_policy_epoch != sess.policy_epoch;
        let became_locked = sess.locked && !self.last_locked;
        let profile_changed = !initial && self.last_profile != Some(sess.security_profile);
        let tor_dropped = !initial && self.last_tor_available && !sess.tor_available;

        if became_restricted || became_locked || gen_changed || epoch_changed || profile_changed {
            let notice = if sess.offline_session_enforced {
                Some("Offline Session enforced: rails, HOPR tunnel, and previews cleared.")
            } else if sess.security_profile == SecurityProfile::LocalOnly {
                Some("Local only active: rails, HOPR tunnel, and previews cleared.")
            } else if became_locked {
                Some("Private Funds locked: viewing keys, previews, and approvals cleared.")
            } else if epoch_changed || gen_changed {
                Some("Security posture or generation changed: prior approvals invalidated.")
            } else {
                None
            };
            self.force_volatile_teardown(notice, restricted || became_locked);
            if !(restricted || became_locked)
                && let Some(ref p) = self.clear_sign_plan
                && (p.service_generation != sess.service_generation
                    || p.policy_epoch != sess.policy_epoch)
            {
                self.clear_sign_mutated_banner =
                    Some("Posture or generation changed — acknowledgments cleared.".into());
            }
        } else if tor_dropped {
            self.bump_generation();
            self.seal_quote_ready = None;
            self.ppv2_ens_resolved = None;
            self.tacit_prover_running = false;
            self.clear_sign_acks.clear();
            self.clear_sign_dry_run_confirmed = false;
            self.status_banner = Some("Tor circuit dropped: pending quotes paused.".into());
        } else if restricted || sess.locked {
            self.railgun_viewing_key_revealed = None;
            self.gnosis_connected = false;
            self.tacit_prover_running = false;
            self.tacit_vanity_running = false;
            self.clear_sign_acks.clear();
            self.monerium_staged_order = None;
        }
        if sess.security_profile != SecurityProfile::PrivateCloud {
            self.tacit_pool_mining_opt_in = false;
        }
        self.last_service_generation = sess.service_generation;
        self.last_policy_epoch = sess.policy_epoch;
        self.last_profile = Some(sess.security_profile);
        self.last_offline = sess.offline_session_enforced;
        self.last_locked = sess.locked;
        self.last_tor_available = sess.tor_available;
    }

    pub fn force_volatile_teardown(&mut self, notice: Option<&str>, hard_disconnect: bool) {
        self.bump_generation();
        self.railgun_viewing_key_revealed = None;
        self.clear_sign_acks.clear();
        self.clear_sign_dry_run_confirmed = false;
        self.monerium_staged_order = None;
        self.staged_revoke_allowance_id = None;
        self.seal_quote_ready = None;
        self.tacit_vanity_running = false;
        self.tacit_prover_running = false;
        self.gnosis_connecting_gen = None;
        if hard_disconnect {
            self.gnosis_connected = false;
            self.clear_sign_plan = None;
            if self.active_modal == ActivePrivateModal::ClearSign {
                self.active_modal = ActivePrivateModal::None;
            }
        } else if let Some(ref p) = self.clear_sign_plan
            && (p.service_generation != self.last_service_generation
                || p.policy_epoch != self.last_policy_epoch)
        {
            self.clear_sign_mutated_banner =
                Some("Posture or generation changed — acknowledgments cleared.".into());
        }
        if let Some(msg) = notice {
            self.status_banner = Some(msg.to_owned());
        }
    }

    fn create_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut App,
        wid: String,
        weak_win: WeakEntity<WorkspaceWindow>,
    ) -> Vec<Subscription> {
        let mk = |ph: &'static str, init: &str, w: &mut Window, cx: &mut App| {
            let val = init.to_owned();
            cx.new(|cx| {
                let mut st = InputState::new(w, cx).placeholder(ph);
                if !val.is_empty() {
                    st.set_value(val, w, cx);
                }
                st
            })
        };
        let filter = mk(
            "Filter rows, hashes, or exits…",
            &self.filter_query,
            window,
            cx,
        );
        let amount = mk("Exact amount (e.g. 25.00)", &self.amount_draft, window, cx);
        let recipient = mk(
            "0x, .eth, IBAN, or @revtag…",
            &self.recipient_draft,
            window,
            cx,
        );
        let memo = mk("Memo (banking PII blocked)…", &self.memo_draft, window, cx);
        let safe_addr = mk(
            "Safe v1.4.1 address (0x…)",
            &self.safe_address_draft,
            window,
            cx,
        );

        let sub = |ent: &Entity<InputState>,
                   wid: &str,
                   weak: WeakEntity<WorkspaceWindow>,
                   cx: &mut App,
                   f: fn(&mut PrivateFundsUiState, String)| {
            let w = wid.to_owned();
            cx.subscribe(ent, move |st, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = st.read(cx).value().to_string();
                    update_window_state(cx, &w, |s| f(s, v));
                    let _ = weak.update(cx, |_, cx| cx.notify());
                }
            })
        };
        let subs = vec![
            sub(&filter, &wid, weak_win.clone(), cx, |s, v| {
                s.filter_query = v.chars().take(120).collect()
            }),
            sub(&amount, &wid, weak_win.clone(), cx, |s, v| {
                s.amount_draft = v.clone();
                s.monerium_eur_draft = v;
                s.monerium_staged_order = None;
                if s.seal_quote_ready.is_some() && s.seal_quote_amount_snapshot != s.amount_draft {
                    s.seal_quote_ready = None;
                }
                if s.clear_sign_plan.is_some() {
                    s.clear_sign_acks.clear();
                    s.clear_sign_dry_run_confirmed = false;
                    s.clear_sign_mutated_banner = Some(
                        "Amount edited — re-stage clear-sign preview before confirming.".into(),
                    );
                }
            }),
            sub(&recipient, &wid, weak_win.clone(), cx, |s, v| {
                s.recipient_draft = v.clone();
                s.monerium_iban_draft = v;
                s.monerium_staged_order = None;
                s.railgun_self_link_warning = None;
                if s.clear_sign_plan.is_some() {
                    s.clear_sign_acks.clear();
                    s.clear_sign_dry_run_confirmed = false;
                    s.clear_sign_mutated_banner = Some(
                        "Recipient edited — re-stage clear-sign preview before confirming.".into(),
                    );
                }
            }),
            sub(&memo, &wid, weak_win.clone(), cx, |s, v| {
                s.memo_draft = v.chars().take(128).collect();
                if contains_banking_pii_or_secret(&s.memo_draft) {
                    s.aztec_handoff_qr = None;
                    s.aztec_revolut_step = 1;
                }
            }),
            sub(&safe_addr, &wid, weak_win, cx, |s, v| {
                s.safe_address_draft = v;
                if s.clear_sign_plan.is_some() {
                    s.clear_sign_acks.clear();
                    s.clear_sign_dry_run_confirmed = false;
                    s.clear_sign_mutated_banner = Some(
                        "Safe address edited — re-stage clear-sign preview before confirming."
                            .into(),
                    );
                }
            }),
        ];
        self.inputs = Some(SharedInputs {
            filter,
            amount,
            recipient,
            memo,
            safe_addr,
        });
        subs
    }
}

#[derive(Default)]
pub struct PrivateFundsUiRegistry {
    windows: BTreeMap<String, PrivateFundsUiState>,
    input_subs: BTreeMap<String, Vec<Subscription>>,
}

impl Global for PrivateFundsUiRegistry {}

pub fn with_window_state<R>(
    cx: &mut App,
    window_id: &str,
    f: impl FnOnce(&mut PrivateFundsUiState) -> R,
) -> R {
    if !cx.has_global::<PrivateFundsUiRegistry>() {
        cx.set_global(PrivateFundsUiRegistry::default());
    }
    cx.update_global::<PrivateFundsUiRegistry, R>(|reg, _| {
        f(reg.windows.entry(window_id.to_owned()).or_default())
    })
}

pub fn update_window_state(
    cx: &mut App,
    window_id: &str,
    f: impl FnOnce(&mut PrivateFundsUiState),
) {
    with_window_state(cx, window_id, f);
}

pub fn ensure_window_inputs(
    window: &mut Window,
    cx: &mut Context<WorkspaceWindow>,
    window_id: &str,
) {
    if !with_window_state(cx, window_id, |s| s.inputs.is_none()) {
        return;
    }
    let weak_win = cx.weak_entity();
    let mut snap = with_window_state(cx, window_id, |s| s.clone());
    let subs = snap.create_inputs(window, cx, window_id.to_owned(), weak_win);
    let created = snap.inputs;
    cx.update_global::<PrivateFundsUiRegistry, ()>(|reg, _| {
        if let Some(st) = reg.windows.get_mut(window_id)
            && st.inputs.is_none()
        {
            st.inputs = created;
            reg.input_subs.insert(window_id.to_owned(), subs);
        }
    });
}
