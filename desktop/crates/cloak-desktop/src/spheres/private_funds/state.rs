//! Per-window Private Funds UI state backed by shared `WindowStateStore` (`cx.on_window_closed`
//! eviction from first mount), monotonic generation tokens, edge-triggered unconditional teardown,
//! and durable accounting.

use std::collections::BTreeSet;

use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    AllowanceBadgeState, MONERIUM_DEFAULT_DAILY_CAP_CENTS, MoneriumDailyCapLedger,
    PrivateClearSignPlan, PrivateFundsRailId, SealBackupGate, contains_banking_pii_or_secret,
};
use cloak_ui_kit::{
    BreakUiMode, WindowStateStore, WindowStoreGlobal, ensure_global_window_eviction,
};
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
    pub token_decimals: u8,
    pub token_address: String,
    pub spender_label: String,
    pub spender_address: String,
    pub amount_display: String,
    pub state: AllowanceBadgeState,
}

/// Side effect strictly bound to one Clear-Sign `revision` — never fires on unrelated plans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StagedConfirmEffect {
    MoneriumOrder {
        idem: String,
        cents: u64,
        is_prod: bool,
        iban_display: String,
    },
    AllowanceRevoke {
        allowance_id: String,
    },
    ZamaFinalizeUnwrap,
    ZamaSetAclGrant {
        active: bool,
    },
    GnosisConnect {
        dest: String,
        connect_gen: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalDryRunRecord {
    pub id: String,
    pub rail: PrivateFundsRailId,
    pub headline: String,
    pub detail: String,
    pub amount_display: String,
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
    pub staged_effect: Option<(u64, StagedConfirmEffect)>,
    pub dry_run_records: Vec<LocalDryRunRecord>,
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
    pub tacit_vanity_gen: u64,
    pub tacit_vanity_iterations: u64,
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
    pub monerium_sandbox_ledger: MoneriumDailyCapLedger,
    pub monerium_prod_ledger: MoneriumDailyCapLedger,
    pub gnosis_selected_dest: String,
    pub gnosis_connected: bool,
    pub gnosis_connecting_gen: Option<u64>,
    pub gnosis_binaries_verified: bool,
    pub signer_sub_tab: NativeSignerSubTab,
    pub defi_module: LocalDefiModule,
    pub safe_use_mode: bool,
    pub safe_zodiac_cap_micro_usd: u64,
    pub allowances: Vec<AllowanceItem>,
    pub selected_item_id: Option<String>,
    pub pending_input_sync: Option<PrivateFundsRailId>,
}

impl Default for PrivateFundsUiState {
    fn default() -> Self {
        let mk_ledger = || MoneriumDailyCapLedger {
            daily_cap_cents: MONERIUM_DEFAULT_DAILY_CAP_CENTS,
            ..MoneriumDailyCapLedger::default()
        };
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
            staged_effect: None,
            dry_run_records: Vec::new(),
            filter_query: String::new(),
            amount_draft: "25.00".into(),
            recipient_draft: String::new(),
            memo_draft: String::new(),
            safe_address_draft: "0x29fcB43b46531BcA003ddC8FCB67FFE91900C762".into(),
            inputs: None,
            rail_list_scroll: UniformListScrollHandle::new(),
            modal_allowance_scroll: UniformListScrollHandle::new(),
            ppv2_chain: "Base",
            ppv2_pack_installed: false,
            ppv2_ens_resolved: None,
            ppv2_unknown_outcome_pending: false,
            railgun_viewing_key_revealed: None,
            railgun_self_link_warning: None,
            zcash_pack_installed: false,
            zcash_synced_height: 0,
            zcash_tip_height: 0,
            zcash_unknown_outcome_txs: Vec::new(),
            pqai_devnet: PqaiDevnetChoice::HegotaDevnet0,
            pqai_dry_run_note: None,
            tacit_vanity_gen: 0,
            tacit_vanity_iterations: 0,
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
            aztec_revtag: String::new(),
            aztec_handoff_qr: None,
            aztec_needs_reconcile: false,
            zama_wrapper_valid: true,
            zama_wrapper_revoked: false,
            zama_unwrap_ready_to_finish: false,
            zama_interrupted_reconcile_count: 0,
            zama_auditor_grant_active: false,
            monerium_env: MoneriumEnvChoice::Sandbox,
            monerium_prod_opted_in: false,
            monerium_oauth_connected: false,
            monerium_iban_draft: "DE89 3704 0044 0532 0130 00".into(),
            monerium_eur_draft: "125.50".into(),
            monerium_sandbox_ledger: mk_ledger(),
            monerium_prod_ledger: mk_ledger(),
            gnosis_selected_dest: "ch-zurich-hopr-01".into(),
            gnosis_connected: false,
            gnosis_connecting_gen: None,
            gnosis_binaries_verified: false,
            signer_sub_tab: NativeSignerSubTab::Allowances,
            defi_module: LocalDefiModule::LadderCowTwap,
            safe_use_mode: true,
            safe_zodiac_cap_micro_usd: 500_000_000,
            allowances: Vec::new(),
            selected_item_id: None,
            pending_input_sync: None,
        }
    }
}

impl PrivateFundsUiState {
    pub fn apply_sub_route(
        &mut self,
        sub: Option<&str>,
        item_id: Option<&str>,
    ) -> Option<PrivateFundsRailId> {
        let lower = sub.map(|s| s.trim().to_ascii_lowercase());
        let target_rail = match lower.as_deref() {
            Some("overview" | "summary" | "") => Some(PrivateFundsRailId::Overview),
            Some("ppv2" | "privacy-pools" | "privacypools" | "privacy_pools_v2") => {
                Some(PrivateFundsRailId::PrivacyPoolsV2)
            }
            Some("railgun") => Some(PrivateFundsRailId::Railgun),
            Some("zcash" | "zec") => Some(PrivateFundsRailId::Zcash),
            Some("pqai" | "pqai-ethereum" | "pqai_ethereum" | "hegota") => {
                Some(PrivateFundsRailId::PqaiEthereum)
            }
            Some("tacit" | "starfish") => Some(PrivateFundsRailId::Tacit),
            Some("seal") => Some(PrivateFundsRailId::Seal),
            Some("aztec" | "zkmoney" | "aztec-zkmoney") => Some(PrivateFundsRailId::Aztec),
            Some("zama") => Some(PrivateFundsRailId::Zama),
            Some("monerium" | "sepa") => Some(PrivateFundsRailId::Monerium),
            Some("gnosis-vpn" | "gnosis_vpn" | "gnosisvpn" | "hopr" | "vpn") => {
                Some(PrivateFundsRailId::GnosisVpn)
            }
            Some("signer" | "defi" | "native-signer" | "native_signer_defi" | "safe") => {
                Some(PrivateFundsRailId::NativeSignerDefi)
            }
            Some("allowances") => {
                self.active_modal = ActivePrivateModal::AllowanceManager;
                None
            }
            Some("hardware") => {
                self.active_modal = ActivePrivateModal::HardwareSigner;
                None
            }
            Some("audit") => {
                self.active_modal = ActivePrivateModal::PrivacyAudit;
                None
            }
            Some("clear-sign" | "clearsign") => {
                self.active_modal = ActivePrivateModal::ClearSign;
                None
            }
            _ => None,
        };
        let mut switched_to = None;
        if let Some(target) = target_rail
            && self.active_rail != target
        {
            switched_to = Some(target);
            self.force_volatile_teardown(None, false);
            self.filter_query.clear();
            self.active_modal = ActivePrivateModal::None;
            self.error_banner = None;
            self.active_rail = target;
            self.pending_input_sync = Some(target);
        }
        if let Some(id) = item_id.filter(|s| !s.is_empty()) {
            self.selected_item_id = Some(id.to_owned());
        } else if switched_to.is_some() {
            self.selected_item_id = None;
        }
        switched_to
    }

    pub fn bump_generation(&mut self) -> u64 {
        self.ui_generation = self.ui_generation.saturating_add(1);
        self.ui_generation
    }

    pub fn active_monerium_ledger(&self) -> &MoneriumDailyCapLedger {
        if self.monerium_env == MoneriumEnvChoice::Production {
            &self.monerium_prod_ledger
        } else {
            &self.monerium_sandbox_ledger
        }
    }

    pub fn active_monerium_ledger_mut(&mut self, is_prod: bool) -> &mut MoneriumDailyCapLedger {
        if is_prod {
            &mut self.monerium_prod_ledger
        } else {
            &mut self.monerium_sandbox_ledger
        }
    }

    pub fn reset_aztec_handoff(&mut self) {
        self.aztec_handoff_qr = None;
        self.aztec_revolut_step = 1;
    }

    pub fn toggle_aztec_network(&mut self) {
        self.aztec_network = if self.aztec_network == AztecNetworkChoice::TestnetAlpha {
            AztecNetworkChoice::LocalSandbox
        } else {
            AztecNetworkChoice::TestnetAlpha
        };
        self.reset_aztec_handoff();
    }

    pub fn advance_aztec_stepper(&mut self) {
        self.aztec_revolut_step = if self.aztec_revolut_step >= 4 {
            1
        } else {
            self.aztec_revolut_step + 1
        };
        let net = self.aztec_network.wire_name();
        self.aztec_handoff_qr = (self.aztec_revolut_step > 1).then(|| {
            format!(
                "regentsmobile://aztec-handoff?v=1&action=fund&network={net}&fp=9a8b7c6d5e4f3a2b"
            )
        });
    }

    pub fn toggle_monerium_env(&mut self) {
        self.monerium_env = if self.monerium_env == MoneriumEnvChoice::Sandbox {
            MoneriumEnvChoice::Production
        } else {
            self.monerium_prod_opted_in = false;
            MoneriumEnvChoice::Sandbox
        };
        self.invalidate_clear_sign("Monerium environment changed — re-stage order.");
    }

    pub fn verify_seal_backup_on_disk(&mut self) {
        match SealBackupGate::verify_files_on_disk(
            std::path::Path::new("/nonexistent/seal-pinned-binary"),
            self.seal_binary_sha256.as_deref().unwrap_or(""),
            std::path::Path::new("/nonexistent/seal-sepolia.cloakseal"),
        ) {
            Ok(v) => {
                self.seal_backup_gate = v;
                self.error_banner = None;
            }
            Err(e) => {
                self.error_banner = Some(format!(
                    "{e} Attach real pinned SEAL binary & 0600 backup (never simulated)."
                ));
            }
        }
    }

    pub fn invalidate_clear_sign(&mut self, reason: &str) {
        self.staged_effect = None;
        if self.clear_sign_plan.is_some() {
            self.clear_sign_acks.clear();
            self.clear_sign_dry_run_confirmed = false;
            self.clear_sign_mutated_banner = Some(reason.to_owned());
        }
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
            self.clear_sign_acks.clear();
            self.clear_sign_dry_run_confirmed = false;
            self.status_banner = Some("Tor circuit dropped: pending quotes paused.".into());
        } else if restricted || sess.locked {
            self.railgun_viewing_key_revealed = None;
            self.gnosis_connected = false;
            self.clear_sign_acks.clear();
            self.staged_effect = None;
        }
        if sess.security_profile != SecurityProfile::PrivateCloud || sess.offline_session_enforced {
            self.tacit_pool_mining_opt_in = false;
            self.gnosis_connected = false;
            self.gnosis_connecting_gen = None;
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
        self.staged_effect = None;
        self.seal_quote_ready = None;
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
        let init_amt = if self.active_rail == PrivateFundsRailId::Monerium {
            self.monerium_eur_draft.as_str()
        } else {
            self.amount_draft.as_str()
        };
        let init_rec = match self.active_rail {
            PrivateFundsRailId::Monerium => self.monerium_iban_draft.as_str(),
            PrivateFundsRailId::Aztec => self.aztec_revtag.as_str(),
            _ => self.recipient_draft.as_str(),
        };
        let filter = mk(
            "Filter rows, hashes, or exits…",
            &self.filter_query,
            window,
            cx,
        );
        let amount = mk("Exact amount (e.g. 25.00)", init_amt, window, cx);
        let recipient = mk("IBAN, @revtag, 0x, or .eth…", init_rec, window, cx);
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
                s.filter_query = v.chars().take(120).collect();
            }),
            sub(&amount, &wid, weak_win.clone(), cx, |s, v| {
                match s.active_rail {
                    PrivateFundsRailId::Monerium => s.monerium_eur_draft = v,
                    PrivateFundsRailId::Aztec => {
                        s.amount_draft = v;
                        s.reset_aztec_handoff();
                    }
                    _ => s.amount_draft = v,
                }
                if s.seal_quote_ready.is_some() && s.seal_quote_amount_snapshot != s.amount_draft {
                    s.seal_quote_ready = None;
                }
                s.invalidate_clear_sign(
                    "Amount edited — re-stage clear-sign preview before confirming.",
                );
            }),
            sub(&recipient, &wid, weak_win.clone(), cx, |s, v| {
                match s.active_rail {
                    PrivateFundsRailId::Monerium => s.monerium_iban_draft = v,
                    PrivateFundsRailId::Aztec => {
                        s.aztec_revtag = v.chars().take(64).collect();
                        s.reset_aztec_handoff();
                    }
                    _ => s.recipient_draft = v,
                }
                s.railgun_self_link_warning = None;
                s.invalidate_clear_sign(
                    "Recipient edited — re-stage clear-sign preview before confirming.",
                );
            }),
            sub(&memo, &wid, weak_win.clone(), cx, |s, v| {
                s.memo_draft = v.chars().take(128).collect();
                if s.active_rail == PrivateFundsRailId::Aztec
                    || contains_banking_pii_or_secret(&s.memo_draft)
                {
                    s.reset_aztec_handoff();
                }
            }),
            sub(&safe_addr, &wid, weak_win, cx, |s, v| {
                s.safe_address_draft = v;
                s.invalidate_clear_sign(
                    "Safe address edited — re-stage clear-sign preview before confirming.",
                );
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
pub struct PrivateFundsUiRegistry(pub WindowStateStore<PrivateFundsUiState>);

impl Global for PrivateFundsUiRegistry {}

impl WindowStoreGlobal<PrivateFundsUiState> for PrivateFundsUiRegistry {
    fn store(&self) -> &WindowStateStore<PrivateFundsUiState> {
        &self.0
    }
    fn store_mut(&mut self) -> &mut WindowStateStore<PrivateFundsUiState> {
        &mut self.0
    }
}

pub fn ensure_window_eviction(window_id: &str, window: &mut Window, cx: &mut App) {
    ensure_global_window_eviction::<PrivateFundsUiState, PrivateFundsUiRegistry>(
        window_id, window, cx,
    );
}

pub fn with_window_state<R>(
    cx: &mut App,
    window_id: &str,
    f: impl FnOnce(&mut PrivateFundsUiState) -> R,
) -> R {
    if !cx.has_global::<PrivateFundsUiRegistry>() {
        cx.set_global(PrivateFundsUiRegistry::default());
    }
    cx.update_global::<PrivateFundsUiRegistry, R>(|reg, _| f(reg.0.entry_mut(window_id)))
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
    ensure_window_eviction(window_id, window, cx);
    if !with_window_state(cx, window_id, |s| s.inputs.is_none()) {
        return;
    }
    let weak_win = cx.weak_entity();
    let mut snap = with_window_state(cx, window_id, |s| s.clone());
    let subs = snap.create_inputs(window, cx, window_id.to_owned(), weak_win);
    let created = snap.inputs;
    cx.update_global::<PrivateFundsUiRegistry, ()>(|reg, _| {
        if let Some(st) = reg.0.windows.get_mut(window_id)
            && st.inputs.is_none()
        {
            st.inputs = created;
            reg.0.extend_subscriptions(window_id, subs);
        }
    });
}

pub fn sync_inputs_for_rail(
    window: &mut Window,
    cx: &mut Context<WorkspaceWindow>,
    window_id: &str,
    rail: PrivateFundsRailId,
) {
    let payload = with_window_state(cx, window_id, |s| {
        let inp = s.inputs.clone()?;
        let amt = if rail == PrivateFundsRailId::Monerium {
            s.monerium_eur_draft.clone()
        } else {
            s.amount_draft.clone()
        };
        let rec = match rail {
            PrivateFundsRailId::Monerium => s.monerium_iban_draft.clone(),
            PrivateFundsRailId::Aztec => s.aztec_revtag.clone(),
            _ => s.recipient_draft.clone(),
        };
        Some((inp, amt, rec))
    });
    if let Some((inp, amt, rec)) = payload {
        inp.filter
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        inp.amount.update(cx, |i, cx| i.set_value(amt, window, cx));
        inp.recipient
            .update(cx, |i, cx| i.set_value(rec, window, cx));
    }
}
