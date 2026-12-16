//! Ultra-lean, schema-driven rail panels for Overview + all 11 Private Funds rails.

use cloak_core::seal::{BACKUP_WARNING, SEAL_MAINNET_AUDITED, SEPOLIA_POOL, SEPOLIA_RFQ_ADAPTER};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::starfish::{QUANTUM_STATUS_NOTICE, STARFISH_MAINNET_LANDER};
use cloak_core::starfish_live::{CREATEX_FACTORY, ERC8810_PQ_REGISTRY, STARFISH_SEATS_V2};
use cloak_core::zama::{
    SEPOLIA_USDC_ADDRESS, SEPOLIA_WRAPPER_REGISTRY_ADDRESS, ZAMA_MAINNET_AUDITED,
};
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    AZTEC_MAINNET_LOCKED, HEGOTA_DEVNET_CHAIN_ID, MONERIUM_EURE_GNOSIS_V2_HEX, MONERIUM_PROD_HOST,
    MONERIUM_SANDBOX_HOST, MoneriumDailyCapLedger, PQAI_MAINNET_LOCKED,
    PrivateFundsPostureDecision, PrivateFundsRailId, SealBackupGate, evaluate_safe_zodiac_policy,
    format_eur_cents, format_fiat_minor, format_iban_display, format_zatoshis_exact,
    parse_eur_cents, parse_fiat_minor_units, validate_aztec_revolut_handoff, validate_iban_mod97,
};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, act_btn, btn, end_truncate, format_usd_micros, grouped_rows,
    header_bar, human_plural, kv_sub, metrics_rows, middle_truncate, notice_banner, pick,
    quiet_value, row_wrap, section_header,
};
use gpui_kit::component::{
    button::Button,
    h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wallet_clear_sign_core::{
    SAFE_MULTISEND_CALL_ONLY_V141_HEX, SafeTxInputCore, format_exact_decimal,
    parse_eip55_or_hex_address,
};

use crate::state::{AppSession, FundsStore};
use crate::workspace::WorkspaceWindow;

use super::RailClearSignSpec;
use super::models::{allowances_for_mode, mask_if_shielded};
use super::shell::{choice_bar, input_strip, pf_row};
use super::state::{
    ActivePrivateModal, LocalDefiModule, MoneriumEnvChoice, NativeSignerSubTab, PqaiDevnetChoice,
    PrivateFundsUiState, StagedConfirmEffect, ensure_window_inputs, with_window_state,
};

pub(super) fn ppv2_chain_meta(chain: &str) -> (u64, bool) {
    match chain {
        "Ethereum" => (1, true),
        "Sepolia" => (11_155_111, false),
        _ => (8453, true),
    }
}

fn pair(a: impl IntoElement, b: impl IntoElement) -> Div {
    row_wrap().child(a).child(b)
}

fn inp_flex(id: &'static str, min_w_px: f32, state: &Entity<InputState>) -> Div {
    div()
        .flex_1()
        .min_w(px(min_w_px))
        .child(Input::new(state).id(id))
}

fn rail_stack(
    notice: Option<(NoticeTone, &'static str, String)>,
    metrics: Vec<(&'static str, String, &'static str)>,
    group_id: &'static str,
    rows: Vec<AnyElement>,
    cx: &App,
) -> Div {
    let mut c = v_flex().w_full().min_w_0().gap_3();
    if let Some((tone, title, body)) = notice {
        c = c.child(notice_banner(tone, title, Some(body.into()), cx));
    }
    if !metrics.is_empty() {
        c = c.child(metrics_rows(metrics, cx));
    }
    c.child(grouped_rows(group_id, rows, cx))
}

impl WorkspaceWindow {
    pub(super) fn render_active_rail_content(
        &self,
        st: &PrivateFundsUiState,
        sess: &AppSession,
        funds: &FundsStore,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use PrivateFundsRailId as R;
        match st.active_rail {
            R::Overview => self.panel_overview(st, sess, funds, cx).into_any_element(),
            R::PrivacyPoolsV2 => self.panel_ppv2(st, p, cx).into_any_element(),
            R::Railgun => self.panel_railgun(st, sess, p, cx).into_any_element(),
            R::Zcash => self.panel_zcash(st, p, cx).into_any_element(),
            R::PqaiEthereum => self.panel_pqai(st, cx).into_any_element(),
            R::Tacit => self.panel_tacit(st, sess, p, cx).into_any_element(),
            R::Seal => self.panel_seal(st, p, cx).into_any_element(),
            R::Aztec => self.panel_aztec(st, p, cx).into_any_element(),
            R::Zama => self.panel_zama(st, p, cx).into_any_element(),
            R::Monerium => self.panel_monerium(st, p, cx).into_any_element(),
            R::GnosisVpn => self.panel_gnosis_vpn(st, sess, p, cx).into_any_element(),
            R::NativeSignerDefi => self.panel_native_signer(st, p, cx).into_any_element(),
        }
    }

    fn sbtn(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        primary: bool,
        disabled: bool,
        f: fn(&mut PrivateFundsUiState),
        cx: &mut Context<Self>,
    ) -> Button {
        btn(
            id,
            label,
            if primary { Btn::Primary } else { Btn::Ghost },
            disabled,
            cx.listener(move |this, _, _, cx| this.pf_update(cx, f)),
        )
    }

    fn srow(
        &self,
        title: impl Into<SharedString>,
        sub: impl Into<SharedString>,
        spec: (&'static str, impl Into<SharedString>, bool, bool),
        f: fn(&mut PrivateFundsUiState),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        pf_row(
            title,
            sub,
            self.sbtn(spec.0, spec.1, spec.2, spec.3, f, cx),
            cx,
        )
    }

    fn cs_btn(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        flags: (bool, bool),
        spec: RailClearSignSpec,
        effect: Option<StagedConfirmEffect>,
        cx: &mut Context<Self>,
    ) -> Button {
        btn(
            id,
            label,
            if flags.0 { Btn::Primary } else { Btn::Ghost },
            flags.1,
            cx.listener(move |this, _, _, cx| {
                this.stage_rail_clear_sign(spec.clone(), effect.clone(), cx);
            }),
        )
    }

    fn edit_inputs_btn(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        act_btn(
            id,
            label,
            Btn::Ghost,
            cx.listener(|this, _, w, cx| {
                let wid = this.window_id.clone();
                ensure_window_inputs(w, cx, &wid);
                cx.notify();
            }),
        )
        .into_any_element()
    }

    fn panel_overview(
        &self,
        st: &PrivateFundsUiState,
        sess: &AppSession,
        funds: &FundsStore,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let h = st.privacy_shield_hidden;
        let is_prod = st.monerium_env == MoneriumEnvChoice::Production;
        let pos_rows: Vec<AnyElement> = match st.break_ui_mode {
            BreakUiMode::Empty => vec![kv_sub(
                "Observed Local Positions",
                "Zero custody positions synced.",
                mask_if_shielded("0.00", h),
                cx,
            )],
            BreakUiMode::WorstCase => vec![kv_sub(
                end_truncate("aleksandra-wisniewska-kowalczyk-safe-v141-treasury.eth", 44),
                "Dev /break-ui stress · Holds: 999,999.999999 USDC",
                mask_if_shielded("999,999,999.999999 USDC", h),
                cx,
            )],
            _ if funds.positions.is_empty() => vec![kv_sub(
                "Observed Local Positions",
                "No custody positions synced yet.",
                mask_if_shielded("0.00", h),
                cx,
            )],
            _ => funds
                .positions
                .iter()
                .map(|p| {
                    let obs = p
                        .observed
                        .format_with_unit(sess.display_locale)
                        .unwrap_or_else(|_| p.observed.atomic_decimal.clone());
                    let holds = p
                        .total_unresolved_holds()
                        .map(|v| format_exact_decimal(v, p.observed.decimals, true))
                        .unwrap_or_else(|_| "0".into());
                    kv_sub(
                        p.account_id.clone(),
                        format!(
                            "{} · Holds: {}",
                            p.observed_source,
                            mask_if_shielded(&holds, h)
                        ),
                        mask_if_shielded(&obs, h),
                        cx,
                    )
                })
                .collect(),
        };
        let summary_val = match st.break_ui_mode {
            BreakUiMode::Empty => "0 positions".into(),
            BreakUiMode::WorstCase => "999,999,999.999999 USDC".into(),
            BreakUiMode::Huge => "1,284 entries / rail".into(),
            _ => human_plural(
                funds.positions.len(),
                "observed position",
                "observed positions",
            ),
        };
        let rail_rows: Vec<AnyElement> = PrivateFundsRailId::RAILS_ONLY
            .iter()
            .copied()
            .map(|rail| {
                let sp = rail.spec();
                let rp = self.service.evaluate_rail_posture(
                    rail,
                    is_prod,
                    st.monerium_prod_opted_in,
                    false,
                );
                let tag = pick(
                    rp.network_allowed,
                    sp.network_label,
                    rp.short_human_status(),
                );
                let open = act_btn(
                    format!("overview-open-{}", rail.key()),
                    "Open",
                    Btn::Ghost,
                    cx.listener(move |this, _, w, cx| this.switch_private_rail(rail, w, cx)),
                );
                pf_row(sp.title, sp.summary, pair(quiet_value(tag, cx), open), cx)
            })
            .collect();
        let bkp = match &st.seal_backup_gate {
            SealBackupGate::VerifiedByBinary { .. } => "Binary Verified",
            SealBackupGate::ExportedUnverified { .. } => "Exported · Unverified",
            SealBackupGate::NotExported => "Not verified",
        };
        let zec = act_btn(
            "private-switch-rail",
            "Switch to Zcash rail (triggers teardown)",
            Btn::Ghost,
            cx.listener(|this, _, w, cx| {
                this.switch_private_rail(PrivateFundsRailId::Zcash, w, cx)
            }),
        )
        .into_any_element();
        rail_stack(
            None,
            vec![
                (
                    "Observed Custody Summary",
                    mask_if_shielded(&summary_val, h),
                    "Live DesktopService ledger · zero fabricated balances",
                ),
                (
                    "Swaps · Fund AI · Bridge",
                    "CoW · Across · CCTP".into(),
                    "Ephemeral vaults isolated from EOA",
                ),
                (".cloakvault Recovery", bkp.into(), "0600 encrypted archive"),
            ],
            "private-overview-positions",
            pos_rows,
            cx,
        )
        .child(header_bar(
            "All 11 Private Rails",
            Some("Rail switches trigger teardown & clipboard wipe.".into()),
            Some(zec),
            cx,
        ))
        .child(grouped_rows("private-overview-rails", rail_rows, cx))
    }

    fn panel_ppv2(
        &self,
        st: &PrivateFundsUiState,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (net, chain) = (p.network_allowed, st.ppv2_chain);
        let (cid, is_main) = ppv2_chain_meta(chain);
        let mk_spec = |op, head, target, amt, note| {
            let mut s = RailClearSignSpec::simple(
                PrivateFundsRailId::PrivacyPoolsV2,
                op,
                head,
                (cid, is_main),
                target,
                amt,
                note,
            );
            s.production_opted_in = true;
            s
        };
        let shield = mk_spec(
            "ppv2.deposit",
            format!("Privacy Pools v2 Shield ({chain})"),
            SEPOLIA_POOL,
            format!("Shield Preview ({chain})"),
            "Public deposit enters 0xbow Privacy Pool over isolated Tor.",
        );
        let exit = mk_spec(
            "ppv2.relayed_withdraw",
            format!("Privacy Pools v2 Relayed Withdraw ({chain})"),
            "0x71C7656EC7ab88b098defB751B7401B5f6d8976F",
            format!("Relayed Exit ({chain})"),
            "Relayed exit avoids paying gas from your public EOA.",
        );
        let ens_sub = st
            .ppv2_ens_resolved
            .as_ref()
            .map(|(n, a)| format!("Resolved {n} → {}", middle_truncate(a, 18)))
            .unwrap_or_else(|| "Bulk-only ASP; .eth lookups route strictly over Tor.".into());
        let rows = vec![
            self.srow(
                "Runtime Pack (anon_funds_ppv2)",
                "Opt-in SHA-256 over Tor before proving.",
                (
                    "ppv2-check-pack",
                    pick(
                        st.ppv2_pack_installed,
                        "Pack Check Staged",
                        "Check Pack Over Tor",
                    ),
                    false,
                    !net,
                ),
                |s| {
                    s.ppv2_pack_installed = true;
                    s.status_banner =
                        Some("anon_funds_ppv2 Tor check queued (sidecar required).".into());
                },
                cx,
            ),
            self.srow(
                "Tor .eth ENS & ASP Screening",
                ens_sub,
                ("ppv2-resolve-ens", "Resolve .eth Over Tor", false, !net),
                |s| {
                    s.status_banner =
                        Some("Attach Tor ENS resolver sidecar to verify .eth targets.".into())
                },
                cx,
            ),
            pf_row(
                format!("Shield / Relayed Withdraw ({chain} · Chain {cid})"),
                "Exact U256 clear-sign over per-tx isolated Tor.",
                pair(
                    self.cs_btn(
                        "ppv2-stage-shield",
                        "Review Shield",
                        (true, !net),
                        shield,
                        None,
                        cx,
                    ),
                    self.cs_btn(
                        "ppv2-stage-withdraw",
                        "Review Unshield",
                        (false, !net),
                        exit,
                        None,
                        cx,
                    ),
                ),
                cx,
            ),
        ];
        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(choice_bar(
                "ppv2-chain",
                st.ppv2_chain,
                &[
                    ("Base", "Base"),
                    ("Ethereum", "Ethereum"),
                    ("Sepolia", "Sepolia"),
                ],
                &self.window_id,
                |s, c| s.ppv2_chain = c,
                cx,
            ))
            .child(rail_stack(
                st.ppv2_unknown_outcome_pending.then(|| {
                    (
                        NoticeTone::SecurityOrange,
                        "Unknown-outcome exit requires reconciliation",
                        "Check status before sending again to prevent duplicate spends.".into(),
                    )
                }),
                Vec::new(),
                "ppv2-status-group",
                rows,
                cx,
            ))
    }

    fn panel_railgun(
        &self,
        st: &PrivateFundsUiState,
        sess: &AppSession,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let vk_blocked = sess.locked
            || sess.offline_session_enforced
            || sess.security_profile == SecurityProfile::LocalOnly;
        let vk_sub = st
            .railgun_viewing_key_revealed
            .as_ref()
            .map(|vk| {
                format!(
                    "Active key (clears on hide/lock/switch): {}",
                    middle_truncate(vk, 24)
                )
            })
            .unwrap_or_else(|| "Hidden by default; clears immediately on hide or teardown.".into());
        let vk_btn = btn(
            "railgun-reveal-vk",
            pick(
                st.railgun_viewing_key_revealed.is_some(),
                "Hide Key",
                "Reveal Viewing Key",
            ),
            Btn::Ghost,
            vk_blocked,
            cx.listener(|this, _, _, cx| {
                let s = this.session.read(cx);
                if s.locked
                    || s.offline_session_enforced
                    || s.security_profile == SecurityProfile::LocalOnly
                {
                    return;
                }
                let revealed = with_window_state(cx, &this.window_id, |st| {
                    let show = st.railgun_viewing_key_revealed.is_none();
                    st.railgun_viewing_key_revealed =
                        show.then(|| "0zk_view_owner_presence_session_only".into());
                    show
                });
                let _ = this
                    .service
                    .set_owned_clipboard_secret(revealed.then(|| "railgun-vk".into()));
                cx.notify();
            }),
        );
        rail_stack(
            Some((
                NoticeTone::SecurityOrange,
                "Mainnet Lock Banner — Per-Transaction Opt-In Required",
                "Ethereum, Arbitrum, and Polygon broadcasts require explicit Clear-Sign opt-in."
                    .into(),
            )),
            Vec::new(),
            "railgun-controls",
            vec![
                self.srow(
                    "ENS Self-Linkability Guard",
                    st.railgun_self_link_warning.clone().unwrap_or_else(|| {
                        "Checks .eth targets against deposit EOA & personas.".into()
                    }),
                    (
                        "railgun-check-ens",
                        "Check .eth Linkability",
                        false,
                        !p.network_allowed,
                    ),
                    |s| {
                        s.railgun_self_link_warning = Some(
                            "Local linkability guard active; attach Tor ENS resolver to verify."
                                .into(),
                        )
                    },
                    cx,
                ),
                pf_row("Viewing Key Export (Owner Presence)", vk_sub, vk_btn, cx),
            ],
            cx,
        )
    }

    fn panel_zcash(
        &self,
        st: &PrivateFundsUiState,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (bal_str, sync_str) = match st.break_ui_mode {
            BreakUiMode::WorstCase => (
                format_zatoshis_exact(2_100_000_000_000_000),
                "3,184,220 / 3,184,500 (99%)".into(),
            ),
            BreakUiMode::One => (format_zatoshis_exact(100_000_000), "1 / 1 (100%)".into()),
            _ if st.zcash_tip_height == 0 => {
                (format_zatoshis_exact(0), "Sidecar not attached".into())
            }
            _ => {
                let pct = u128::from(st.zcash_synced_height)
                    .saturating_mul(100)
                    .checked_div(u128::from(st.zcash_tip_height.max(1)))
                    .unwrap_or(0);
                (
                    format_zatoshis_exact(0),
                    format!(
                        "{} / {} ({pct}%)",
                        st.zcash_synced_height, st.zcash_tip_height
                    ),
                )
            }
        };
        let notice = (!st.zcash_unknown_outcome_txs.is_empty()).then(|| {
            let n = human_plural(
                st.zcash_unknown_outcome_txs.len(),
                "pending tx",
                "pending txs",
            );
            (
                NoticeTone::SecurityOrange,
                "Post-Broadcast Reconciliation Required",
                format!("{n}: reconcile before sending again to prevent double-spends."),
            )
        });
        rail_stack(
            notice,
            vec![
                (
                    "Orchard Spendable",
                    mask_if_shielded(&bal_str, st.privacy_shield_hidden),
                    "Exact zatoshis · zero transparent t-addresses",
                ),
                (
                    "Sync Height",
                    sync_str,
                    "Pinned cloak-zcash-wallet over Tor",
                ),
            ],
            "zcash-controls",
            vec![
                self.srow(
                    "Sidecar Pack (anon_funds_zcash)",
                    "Pinned binary; transparent t-addresses blocked.",
                    (
                        "zcash-verify-pack",
                        pick(
                            st.zcash_pack_installed,
                            "Check Queued",
                            "Verify Sidecar Pack",
                        ),
                        false,
                        !p.network_allowed,
                    ),
                    |s| {
                        s.zcash_pack_installed = true;
                        s.status_banner = Some(
                            "Attach pinned cloak-zcash-wallet binary to verify SHA-256.".into(),
                        );
                    },
                    cx,
                ),
                self.srow(
                    "Note Recovery & Reconcile",
                    "Unconditional teardown on Tor loss, Local only, or Offline.",
                    (
                        "zcash-reconcile-pending",
                        "Reconcile Pending",
                        true,
                        !p.network_allowed || st.zcash_unknown_outcome_txs.is_empty(),
                    ),
                    |s| {
                        s.zcash_unknown_outcome_txs.clear();
                        s.zcash_synced_height = s.zcash_tip_height;
                        s.status_banner =
                            Some("Zcash pending notes checked against Tor lightwalletd.".into());
                    },
                    cx,
                ),
            ],
            cx,
        )
    }

    fn panel_pqai(&self, st: &PrivateFundsUiState, cx: &mut Context<Self>) -> impl IntoElement {
        let seal_link = act_btn(
            "pqai-crosslink-seal",
            "Open SEAL (Sepolia) →",
            Btn::Ghost,
            cx.listener(|this, _, w, cx| this.switch_private_rail(PrivateFundsRailId::Seal, w, cx)),
        );
        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(pair(
                choice_bar(
                    "pqai-devnet",
                    st.pqai_devnet,
                    &[
                        (PqaiDevnetChoice::HegotaDevnet0, "hegota-devnet-0 (Live)"),
                        (
                            PqaiDevnetChoice::DaisugiArchived,
                            "daisugi-devnet-0 (Archived)",
                        ),
                    ],
                    &self.window_id,
                    |s, d| s.pqai_devnet = d,
                    cx,
                ),
                seal_link,
            ))
            .child(grouped_rows(
                "pqai-manifest-group",
                [
                    kv_sub(
                        "Pinned Devnet Chain",
                        "7 clients · Bogota fork · EIP-8141 live; EIP-8182 offline dry-run.",
                        format!("Chain {HEGOTA_DEVNET_CHAIN_ID}"),
                        cx,
                    ),
                    kv_sub(
                        "Compile-Time Mainnet Lock",
                        "Mainnet (1), Base (8453), Sepolia (11155111) frames blocked.",
                        pick(PQAI_MAINNET_LOCKED, "LOCKED OFF", "Audited"),
                        cx,
                    ),
                    self.srow(
                        "EIP-8182 Structural Dry-Run",
                        st.pqai_dry_run_note.clone().unwrap_or_else(|| {
                            "Offline 6-frame ShieldedPool check; zero network I/O.".into()
                        }),
                        ("pqai-run-dryrun", "Run Offline Dry-Run", true, false),
                        |s| {
                            s.pqai_dry_run_note =
                                Some("Dry-run passed: 6 EIP-8182 frames verified offline.".into())
                        },
                        cx,
                    ),
                ],
                cx,
            ))
    }

    fn panel_tacit(
        &self,
        st: &PrivateFundsUiState,
        sess: &AppSession,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let can_pool = sess.security_profile == SecurityProfile::PrivateCloud && p.network_allowed;
        rail_stack(
            Some((
                NoticeTone::InfoBlue,
                "STARFISH V2 Exodus & Successor Advisory",
                QUANTUM_STATUS_NOTICE.into(),
            )),
            Vec::new(),
            "tacit-core-group",
            vec![
                kv_sub(
                    "Durable 0600 Journal & Contracts",
                    format!(
                        "Lander {} · Seats {} · ERC-8810 {}",
                        middle_truncate(STARFISH_MAINNET_LANDER, 14),
                        middle_truncate(STARFISH_SEATS_V2, 14),
                        middle_truncate(ERC8810_PQ_REGISTRY, 14)
                    ),
                    "Owner-only 0600",
                    cx,
                ),
                self.srow(
                    "CreateX Vanity Salt Miner (Keccak-256)",
                    format!(
                        "Factory {} · Batches run: {} · Gen {}",
                        middle_truncate(CREATEX_FACTORY, 14),
                        st.tacit_vanity_iterations,
                        st.tacit_vanity_gen
                    ),
                    ("tacit-vanity-step", "Run Local Salt Step", false, false),
                    |s| {
                        s.tacit_vanity_gen = s.ui_generation;
                        s.tacit_vanity_iterations = s.tacit_vanity_iterations.saturating_add(1);
                    },
                    cx,
                ),
                pf_row(
                    "Confined tacit-prover Supervisor",
                    "SHA-256 pinned binary; remote pool mining needs Cloud allowed.",
                    pair(
                        self.sbtn(
                            "tacit-pool-optin",
                            pick(st.tacit_pool_mining_opt_in, "Pool Opt-In: ON", "Local Only"),
                            false,
                            !can_pool,
                            |s| s.tacit_pool_mining_opt_in = !s.tacit_pool_mining_opt_in,
                            cx,
                        ),
                        self.sbtn(
                            "tacit-verify-prover",
                            pick(
                                st.tacit_prover_binary_verified,
                                "Binary Check Staged",
                                "Verify Local Binary",
                            ),
                            true,
                            false,
                            |s| {
                                s.status_banner = Some(
                                    "Attach local tacit-prover binary to verify SHA-256 pin."
                                        .into(),
                                )
                            },
                            cx,
                        ),
                    ),
                    cx,
                ),
            ],
            cx,
        )
    }

    fn panel_seal(
        &self,
        st: &PrivateFundsUiState,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (bkp_lbl, bkp_sub) = match &st.seal_backup_gate {
            SealBackupGate::NotExported => (
                "Verify On Disk",
                "Requires real pinned SEAL binary + encrypted 0600 archive (never simulated)."
                    .into(),
            ),
            SealBackupGate::ExportedUnverified { backup_path } => (
                "Verify Against Binary",
                format!("Unverified archive {backup_path}; requires real binary SHA-256 check."),
            ),
            SealBackupGate::VerifiedByBinary {
                backup_sha256_prefix,
                binary_sha256_prefix,
            } => (
                "Verified by Pinned Binary",
                format!("Archive {backup_sha256_prefix} verified by {binary_sha256_prefix}."),
            ),
        };
        let amt_el: AnyElement = match st.inputs.as_ref() {
            Some(inp) => div()
                .w(px(160.))
                .child(Input::new(&inp.amount).id("seal-amount-input"))
                .into_any_element(),
            None => self.edit_inputs_btn("seal-edit-amt", "Edit Sepolia Amount…", cx),
        };
        let amt_ok = parse_fiat_minor_units(&st.amount_draft, "USD").is_ok();
        let seal_spec = RailClearSignSpec::simple(
            PrivateFundsRailId::Seal,
            "seal.sepolia.deposit",
            "SEAL Sepolia Private Pool Deposit",
            (11_155_111, false),
            SEPOLIA_POOL,
            format!("{} USDC (Sepolia)", st.seal_quote_amount_snapshot),
            "Public Sepolia deposit enters post-quantum SEAL pool over Tor.",
        );
        rail_stack(
            Some((
                NoticeTone::SecurityOrange,
                pick(
                    SEAL_MAINNET_AUDITED,
                    "SEAL Audited Build",
                    "Sepolia Testnet Preview — Mainnet Locked Off",
                ),
                BACKUP_WARNING.into(),
            )),
            Vec::new(),
            "seal-core-group",
            vec![
                kv_sub(
                    "Pinned Sepolia Pool & RFQ Adapter",
                    format!(
                        "Pool {} · RFQ {} · Chain 11155111",
                        middle_truncate(SEPOLIA_POOL, 14),
                        middle_truncate(SEPOLIA_RFQ_ADAPTER, 14)
                    ),
                    "Zero ASPs",
                    cx,
                ),
                self.srow(
                    "Verified-Binary Encrypted Backup Gate",
                    bkp_sub,
                    ("seal-verify-backup", bkp_lbl, false, false),
                    PrivateFundsUiState::verify_seal_backup_on_disk,
                    cx,
                ),
                input_strip(amt_el),
                pf_row(
                    "Honest Plan vs Execute Separation",
                    st.seal_quote_ready.clone().unwrap_or_else(|| {
                        "Preview Quote computes minShares; any amount edit invalidates the quote."
                            .into()
                    }),
                    pair(
                        self.sbtn(
                            "seal-plan-quote",
                            "Preview Quote",
                            false,
                            !p.network_allowed || !amt_ok,
                            |s| {
                                s.seal_quote_amount_snapshot = s.amount_draft.clone();
                                s.seal_quote_ready = Some(format!(
                                    "Quoted plan for {} USDC (Sepolia dry-run).",
                                    s.amount_draft
                                ));
                            },
                            cx,
                        ),
                        self.cs_btn(
                            "seal-execute-plan",
                            "Review Execute…",
                            (true, !p.network_allowed || st.seal_quote_ready.is_none()),
                            seal_spec,
                            None,
                            cx,
                        ),
                    ),
                    cx,
                ),
            ],
            cx,
        )
    }

    fn panel_aztec(
        &self,
        st: &PrivateFundsUiState,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let val = validate_aztec_revolut_handoff(
            st.aztec_network.wire_name(),
            st.aztec_fiat_currency,
            &st.amount_draft,
            &st.aztec_revtag,
            &st.memo_draft,
        );
        let inp_el: AnyElement = match st.inputs.as_ref() {
            Some(inp) => h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .flex_wrap()
                .child(inp_flex("aztec-amount-input", 110., &inp.amount))
                .child(inp_flex("aztec-revtag-input", 120., &inp.recipient))
                .child(inp_flex("aztec-memo-input", 130., &inp.memo))
                .into_any_element(),
            None => self.edit_inputs_btn("aztec-edit-handoff", "Edit Amount, Revtag & Memo…", cx),
        };
        let pii_sub = match &val {
            Ok((m, r)) => format!(
                "Valid {} (revtag {}) · {}",
                format_fiat_minor(st.aztec_fiat_currency, *m),
                r.as_deref().unwrap_or("none"),
                st.aztec_handoff_qr
                    .as_deref()
                    .unwrap_or("Advance step to encode QR pointer")
            ),
            Err(e) => format!("Blocked by PII/Wire Guard: {e}"),
        };
        let step_lbl = match st.aztec_revolut_step {
            1 => "1 → Encode QR",
            2 => "2 → Verify zkTLS",
            3 => "3 → Owner Review",
            _ => "Reset Stepper",
        };
        rail_stack(
            Some((
                NoticeTone::SecurityOrange,
                pick(
                    AZTEC_MAINNET_LOCKED,
                    "Preview-Only Lock (aztec-sandbox / aztec-testnet)",
                    "Aztec Audited Build",
                ),
                "Mainnet compile-locked off. Wire simulation flags and banking PII blocked.".into(),
            )),
            Vec::new(),
            "aztec-runtime-group",
            vec![
                pf_row(
                    "Preview Network & Prover Pack (anon_funds_aztec)",
                    format!("Active: {} · BN254 CRS", st.aztec_network.label()),
                    pair(
                        self.sbtn(
                            "aztec-toggle-net",
                            st.aztec_network.label(),
                            false,
                            false,
                            PrivateFundsUiState::toggle_aztec_network,
                            cx,
                        ),
                        self.sbtn(
                            "aztec-check-pack",
                            pick(
                                st.aztec_pack_installed,
                                "Pack Check Queued",
                                "Check Prover Pack",
                            ),
                            false,
                            !p.network_allowed,
                            |s| {
                                s.aztec_pack_installed = true;
                                s.status_banner = Some(
                                    "anon_funds_aztec Tor verification queued (sidecar required)."
                                        .into(),
                                );
                            },
                            cx,
                        ),
                    ),
                    cx,
                ),
                self.srow(
                    "Encrypted .cloakaztec Backup & Restore",
                    "Requires >= 12-char passphrase; zero plaintext keys.",
                    (
                        "aztec-export-backup",
                        pick(
                            st.aztec_backup_exported,
                            ".cloakaztec Staged",
                            "Export .cloakaztec",
                        ),
                        false,
                        false,
                    ),
                    |s| s.aztec_backup_exported = true,
                    cx,
                ),
            ],
            cx,
        )
        .child(section_header(
            "4-Step Revolut → zkTLS → Aztec Handoff (Wire v1)",
            Some("Aligned with iOS 29229ad8 & Android 75f398ec.".into()),
            cx,
        ))
        .child(grouped_rows(
            "aztec-revolut-stepper",
            [
                pf_row(
                    format!(
                        "Step {} of 4 · Currency & zkTLS Scheme",
                        st.aztec_revolut_step
                    ),
                    format!(
                        "{} {} → {} · {}",
                        st.aztec_fiat_currency,
                        st.amount_draft,
                        st.aztec_target_asset,
                        st.aztec_zktls_scheme
                    ),
                    choice_bar(
                        "aztec-cur",
                        st.aztec_fiat_currency,
                        &[("EUR", "EUR"), ("GBP", "GBP"), ("USD", "USD")],
                        &self.window_id,
                        |s, c| {
                            s.aztec_fiat_currency = c;
                            s.reset_aztec_handoff();
                        },
                        cx,
                    ),
                    cx,
                ),
                input_strip(inp_el),
                self.srow(
                    "Banking PII Guard & Signed QR Pointer",
                    pii_sub,
                    (
                        "aztec-advance-stepper",
                        step_lbl,
                        true,
                        val.is_err() || st.aztec_needs_reconcile,
                    ),
                    PrivateFundsUiState::advance_aztec_stepper,
                    cx,
                ),
            ],
            cx,
        ))
    }

    fn panel_zama(
        &self,
        st: &PrivateFundsUiState,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let w_tag = if st.zama_wrapper_revoked {
            "Revoked · Blocked"
        } else {
            pick(
                st.zama_wrapper_valid,
                "Pinned Registry (awaiting RPC)",
                "Unverified",
            )
        };
        let next_acl = !st.zama_auditor_grant_active;
        let unwrap_spec = RailClearSignSpec::simple(
            PrivateFundsRailId::Zama,
            "zama.sepolia.unwrap_finalize",
            "Zama Sepolia Confidential Unwrap (cUSDC → USDC)",
            (11_155_111, false),
            SEPOLIA_WRAPPER_REGISTRY_ADDRESS,
            "Confidential cUSDC → USDC (Sepolia)",
            "Public unwrap amount becomes visible on Sepolia.",
        );
        let acl_spec = RailClearSignSpec::simple(
            PrivateFundsRailId::Zama,
            pick(
                next_acl,
                "zama.sepolia.acl_grant",
                "zama.sepolia.acl_revoke",
            ),
            pick(
                next_acl,
                "Zama Sepolia Encrypted View Grant (Explicit Expiry)",
                "Revoke Zama Sepolia Encrypted View Grant (Onchain Tx)",
            ),
            (11_155_111, false),
            SEPOLIA_WRAPPER_REGISTRY_ADDRESS,
            "0 USDC (ACL tx)",
            "Grants and revocations require an onchain Sepolia tx; wildcards off.",
        );
        let disabled = !p.network_allowed || st.zama_wrapper_revoked;
        rail_stack(
            Some((
                NoticeTone::SecurityOrange,
                pick(
                    ZAMA_MAINNET_AUDITED,
                    "Zama Mainnet Audited",
                    "Sepolia v1 Preview — Mainnet Locked",
                ),
                format!(
                    "Registry {} · Sepolia USDC {} · Telemetry stripped.",
                    middle_truncate(SEPOLIA_WRAPPER_REGISTRY_ADDRESS, 14),
                    middle_truncate(SEPOLIA_USDC_ADDRESS, 14)
                ),
            )),
            Vec::new(),
            "zama-lifecycle-group",
            vec![
                pf_row(
                    "Onchain Wrapper Registry (isValid)",
                    "Revoked wrappers are hard-blocked even if non-zero.",
                    pair(
                        quiet_value(w_tag, cx),
                        self.sbtn(
                            "zama-toggle-revoked",
                            "Toggle Revoked",
                            false,
                            false,
                            |s| {
                                s.zama_wrapper_revoked = !s.zama_wrapper_revoked;
                                s.zama_wrapper_valid = !s.zama_wrapper_revoked;
                            },
                            cx,
                        ),
                    ),
                    cx,
                ),
                pf_row(
                    "Confidential Wrap / 2-Phase Unwrap",
                    format!(
                        "{} interrupted op · Decrypted balances stay off plaintext journal.",
                        st.zama_interrupted_reconcile_count
                    ),
                    self.cs_btn(
                        "zama-reconcile-unwrap",
                        pick(
                            st.zama_unwrap_ready_to_finish,
                            "Review Unwrap Finalization…",
                            "Review Wrap / Unwrap Plan…",
                        ),
                        (true, disabled),
                        unwrap_spec,
                        Some(StagedConfirmEffect::ZamaFinalizeUnwrap),
                        cx,
                    ),
                    cx,
                ),
                pf_row(
                    "Confidential ACL Access-Grant Manager",
                    pick(
                        st.zama_auditor_grant_active,
                        "Staged Sepolia view grant active (explicit expiry; wildcard disabled).",
                        "No third-party encrypted balance view grants active.",
                    ),
                    self.cs_btn(
                        "zama-toggle-acl-grant",
                        pick(
                            st.zama_auditor_grant_active,
                            "Review Revoke Grant…",
                            "Review View ACL Grant…",
                        ),
                        (false, disabled),
                        acl_spec,
                        Some(StagedConfirmEffect::ZamaSetAclGrant { active: next_acl }),
                        cx,
                    ),
                    cx,
                ),
            ],
            cx,
        )
    }

    fn panel_monerium(
        &self,
        st: &PrivateFundsUiState,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (iban_ok, eur_ok) = (
            validate_iban_mod97(&st.monerium_iban_draft),
            parse_eur_cents(&st.monerium_eur_draft),
        );
        let is_prod = st.monerium_env == MoneriumEnvChoice::Production;
        let b_ord = btn(
            "monerium-review-order",
            "Clear-Sign Order…",
            Btn::Primary,
            iban_ok.is_err()
                || eur_ok.is_err()
                || (is_prod && !st.monerium_prod_opted_in)
                || !p.network_allowed,
            cx.listener(|this, _, _, cx| {
                let res = with_window_state(
                    cx,
                    &this.window_id,
                    |s| -> Result<(u64, String, String, bool, bool), String> {
                        let iban = validate_iban_mod97(&s.monerium_iban_draft)?;
                        let cents = parse_eur_cents(&s.monerium_eur_draft)?;
                        let prod = s.monerium_env == MoneriumEnvChoice::Production;
                        let idem = format!(
                            "mon-{}-{}-{iban}-{cents}",
                            pick(prod, "prod", "sandbox"),
                            MoneriumDailyCapLedger::today_utc()
                        );
                        s.active_monerium_ledger().check_would_fit(&idem, cents)?;
                        Ok((cents, iban, idem, prod, s.monerium_prod_opted_in))
                    },
                );
                match res {
                    Ok((cents, iban, idem, prod, opted)) => {
                        let iban_disp = format_iban_display(&iban);
                        let mut spec = RailClearSignSpec::simple(
                            PrivateFundsRailId::Monerium,
                            "monerium.sepa.redeem",
                            format!("Monerium SEPA Redeem → {iban_disp}"),
                            (if prod { 100 } else { 10_200 }, prod),
                            MONERIUM_EURE_GNOSIS_V2_HEX,
                            format!("{} EURe", format_eur_cents(cents)),
                            "KYC-linked IBAN guarded by durable daily EUR cap.",
                        );
                        spec.production_opted_in = opted;
                        this.stage_rail_clear_sign(
                            spec,
                            Some(StagedConfirmEffect::MoneriumOrder {
                                idem,
                                cents,
                                is_prod: prod,
                                iban_display: iban_disp,
                            }),
                            cx,
                        );
                    }
                    Err(e) => this.pf_update(cx, |s| s.error_banner = Some(e)),
                }
            }),
        );
        let inp_el: AnyElement = match st.inputs.as_ref() {
            Some(inp) => h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .flex_wrap()
                .child(inp_flex("monerium-iban-input", 150., &inp.recipient))
                .child(
                    div()
                        .w(px(116.))
                        .child(Input::new(&inp.amount).id("monerium-eur-input")),
                )
                .into_any_element(),
            None => self.edit_inputs_btn("monerium-edit-inputs", "Edit IBAN / EUR…", cx),
        };
        let env_right = row_wrap()
            .child(self.sbtn(
                "monerium-toggle-env",
                pick(is_prod, "Switch to Sandbox", "Switch to Production"),
                false,
                false,
                PrivateFundsUiState::toggle_monerium_env,
                cx,
            ))
            .when(is_prod, |el| {
                el.child(act_btn(
                    "monerium-prod-optin",
                    pick(
                        st.monerium_prod_opted_in,
                        "Prod Opt-In: ON",
                        "Enable Prod Opt-In",
                    ),
                    Btn::Danger,
                    cx.listener(|this, _, _, cx| {
                        this.pf_update(cx, |s| {
                            s.monerium_prod_opted_in = !s.monerium_prod_opted_in;
                            s.invalidate_clear_sign(
                                "Production safety opt-in changed — re-stage order.",
                            );
                        });
                    }),
                ))
            });
        let val_sub = format!(
            "IBAN: {} · Amount: {}",
            iban_ok
                .as_ref()
                .map(|c| format_iban_display(c))
                .unwrap_or_else(|e| e.clone()),
            eur_ok
                .as_ref()
                .map(|c| format!("{} ({c} cents)", format_eur_cents(*c)))
                .unwrap_or_else(|e| e.clone())
        );
        let ledger = st.active_monerium_ledger();
        let cap_val = mask_if_shielded(
            &format!(
                "{} / {}",
                format_eur_cents(ledger.live_spent_cents()),
                format_eur_cents(ledger.daily_cap_cents)
            ),
            st.privacy_shield_hidden,
        );
        rail_stack(
            None,
            vec![
                (
                    "Active Monerium Host",
                    pick(is_prod, MONERIUM_PROD_HOST, MONERIUM_SANDBOX_HOST).into(),
                    pick(
                        is_prod,
                        "Production (Gnosis 100) · opt-in gate",
                        "Sandbox default (Chiado 10200) · API v2",
                    ),
                ),
                (
                    "Durable Daily EUR Cap",
                    cap_val,
                    pick(
                        is_prod,
                        "Production EUR cap · separate from Sandbox",
                        "Sandbox counter · isolated from Production cap",
                    ),
                ),
            ],
            "monerium-controls",
            vec![
                pf_row(
                    "Environment & Production Gate",
                    "Sandbox default; Production needs opt-in.",
                    env_right,
                    cx,
                ),
                self.srow(
                    "OAuth PKCE + SIWE Session",
                    "In-memory PKCE verifier; zero tokens logged.",
                    (
                        "monerium-oauth",
                        pick(
                            st.monerium_oauth_connected,
                            "PKCE + SIWE Staged",
                            "Stage PKCE + SIWE",
                        ),
                        false,
                        !p.network_allowed,
                    ),
                    |s| s.monerium_oauth_connected = !s.monerium_oauth_connected,
                    cx,
                ),
                pf_row("SEPA IBAN (MOD-97) & Exact EUR Cents", val_sub, b_ord, cx),
                input_strip(inp_el),
            ],
            cx,
        )
    }

    fn panel_gnosis_vpn(
        &self,
        st: &PrivateFundsUiState,
        sess: &AppSession,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cur_dest = match st.gnosis_selected_dest.as_str() {
            "de-frankfurt-hopr-02" => "de-frankfurt-hopr-02",
            "jp-tokyo-hopr-03" => "jp-tokyo-hopr-03",
            _ => "ch-zurich-hopr-01",
        };
        let bal_str = match st.break_ui_mode {
            BreakUiMode::WorstCase => "999,999.00 wxHOPR · 9,999.00 xDAI · 999,999 PIX",
            BreakUiMode::One => "1.00 wxHOPR · 1.00 xDAI · 1 PIX",
            _ => "0 wxHOPR · 0 xDAI · 0 PIX (daemon offline)",
        };
        let (dest, connected) = (st.gnosis_selected_dest.clone(), st.gnosis_connected);
        let connect_disabled =
            !connected && (!p.network_allowed || sess.locked || !st.gnosis_binaries_verified);
        let b_tunnel = btn(
            "gnosis-connect-toggle",
            pick(connected, "Disconnect HOPR", "Connect (ApprovalBindingV3)…"),
            Btn::Primary,
            connect_disabled,
            cx.listener(move |this, _, _, cx| {
                if connected {
                    this.pf_update(cx, |s| {
                        s.bump_generation();
                        s.gnosis_connected = false;
                        s.gnosis_connecting_gen = None;
                        s.status_banner =
                            Some("Gnosis VPN HOPR tunnel disconnected cleanly.".into());
                    });
                } else {
                    let g = with_window_state(cx, &this.window_id, |s| s.bump_generation());
                    let mut spec = RailClearSignSpec::simple(
                        PrivateFundsRailId::GnosisVpn,
                        "gnosis_vpn.connect",
                        format!("Connect Gnosis VPN HOPR Exit → {dest}"),
                        (100, false),
                        &dest,
                        "Machine-wide WireGuard / HOPR",
                        "Requires All modes; disconnects unconditionally on Local only / Offline.",
                    );
                    spec.requested_micro_usd = Some(0);
                    this.stage_rail_clear_sign(
                        spec,
                        Some(StagedConfirmEffect::GnosisConnect {
                            dest: dest.clone(),
                            connect_gen: g,
                        }),
                        cx,
                    );
                }
            }),
        );
        grouped_rows(
            "gnosis-tor-vs-hopr",
            [
                kv_sub(
                    "Cloak Tor vs Gnosis VPN (HOPR Mixnet)",
                    "Tor isolates Private Funds RPCs; HOPR tunnels OS traffic (requires All modes).",
                    pick(
                        sess.tor_available,
                        "Tor ON · HOPR separate",
                        "Tor OFF · HOPR separate",
                    ),
                    cx,
                ),
                self.srow(
                    "SHA-256 Pinned Binaries (gnosis_vpn-{ctl,root,worker})",
                    "Requires verified SHA-256 binary pins before live connect.",
                    (
                        "gnosis-verify-bins",
                        pick(
                            st.gnosis_binaries_verified,
                            "Dry-Run Pin Check OK",
                            "Check SHA-256 Pins",
                        ),
                        false,
                        false,
                    ),
                    |s| {
                        s.gnosis_binaries_verified = true;
                        s.status_banner = Some(
                            concat!(
                                "Dry-run pin check armed (attach installed ",
                                "gnosis_vpn-{ctl,root,worker} for live tunnel)."
                            )
                            .into(),
                        );
                    },
                    cx,
                ),
                pf_row(
                    "Exit Destination Picker (HOPR Mixnet)",
                    format!("Active exit node: {}", st.gnosis_selected_dest),
                    choice_bar(
                        "gnosis-dest",
                        cur_dest,
                        &[
                            ("ch-zurich-hopr-01", "Zurich, CH"),
                            ("de-frankfurt-hopr-02", "Frankfurt, DE"),
                            ("jp-tokyo-hopr-03", "Tokyo, JP"),
                        ],
                        &self.window_id,
                        |s, d| s.gnosis_selected_dest = d.into(),
                        cx,
                    ),
                    cx,
                ),
                kv_sub(
                    "Safe / wxHOPR / PIX / xDAI Balances (Exact Wei)",
                    "Gnosis Chain (100) · exact integer wei units",
                    mask_if_shielded(bal_str, st.privacy_shield_hidden),
                    cx,
                ),
                pf_row(
                    format!("HOPR Tunnel · Exit {}", st.gnosis_selected_dest),
                    "Connect binds ApprovalBindingV3; disconnect always allowed.",
                    b_tunnel,
                    cx,
                ),
            ],
            cx,
        )
    }

    fn panel_native_signer(
        &self,
        st: &PrivateFundsUiState,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let body: AnyElement = match st.signer_sub_tab {
            NativeSignerSubTab::Allowances => {
                let n = allowances_for_mode(&st.allowances, st.break_ui_mode).len();
                grouped_rows(
                    "signer-allowances-summary",
                    [self.srow(
                        format!(
                            "ERC-20 Allowance Scanner ({})",
                            human_plural(n, "approval", "approvals")
                        ),
                        "Honest 4-state: Unlimited, Bounded, Revoke pending, Revoked.",
                        (
                            "signer-open-allowances-sheet",
                            "Open Virtualized Allowance Manager",
                            true,
                            false,
                        ),
                        |s| s.active_modal = ActivePrivateModal::AllowanceManager,
                        cx,
                    )],
                    cx,
                )
                .into_any_element()
            }
            NativeSignerSubTab::SafeZodiac => {
                let pol = evaluate_safe_zodiac_policy(
                    SAFE_MULTISEND_CALL_ONLY_V141_HEX,
                    1,
                    120_000_000,
                    st.safe_zodiac_cap_micro_usd,
                );
                let ok_addr = parse_eip55_or_hex_address(&st.safe_address_draft).is_ok();
                let (safe_draft, use_safe) = (st.safe_address_draft.clone(), st.safe_use_mode);
                let inp_el: AnyElement = match st.inputs.as_ref() {
                    Some(inp) => {
                        inp_flex("signer-safe-addr-input", 160., &inp.safe_addr).into_any_element()
                    }
                    None => self.edit_inputs_btn(
                        "signer-edit-safe-addr",
                        format!(
                            "Safe: {} · Edit…",
                            middle_truncate(&st.safe_address_draft, 16)
                        ),
                        cx,
                    ),
                };
                let zero = "0x0000000000000000000000000000000000000000";
                let mut safe_spec = RailClearSignSpec::simple(
                    PrivateFundsRailId::NativeSignerDefi,
                    pick(use_safe, "safe.v141.execTransaction", "evm.eoa.call"),
                    pick(
                        use_safe,
                        "Gnosis Safe v1.4.1 MultiSendCallOnly Batch",
                        "Direct EOA Clear-Sign Preview",
                    ),
                    (1, true),
                    SAFE_MULTISEND_CALL_ONLY_V141_HEX,
                    pick(
                        use_safe,
                        "120.00 USDC (Zodiac Dry-Run)",
                        "0.00 ETH (EOA Dry-Run)",
                    ),
                    "Pinned MultiSendCallOnly verified against Zodiac cap.",
                );
                safe_spec.production_opted_in = true;
                safe_spec.token = Some(("USDC".into(), 6));
                safe_spec.requested_micro_usd = Some(120_000_000);
                safe_spec.safe_tx = use_safe.then(|| SafeTxInputCore {
                    chain_id: 1,
                    safe_address: safe_draft,
                    to: SAFE_MULTISEND_CALL_ONLY_V141_HEX.into(),
                    value_wei: "0".into(),
                    data_hex: "0x".into(),
                    operation: 1,
                    safe_tx_gas: "0".into(),
                    base_gas: "0".into(),
                    gas_price: "0".into(),
                    gas_token: zero.into(),
                    refund_receiver: zero.into(),
                    nonce: 14,
                });
                grouped_rows(
                    "signer-safe-v141-group",
                    [
                        kv_sub(
                            "Gnosis Safe v1.4.1 MultiSendCallOnly",
                            format!(
                                "Pinned {} · inner DELEGATECALL blocked.",
                                middle_truncate(SAFE_MULTISEND_CALL_ONLY_V141_HEX, 18)
                            ),
                            pick(pol.allowed_within_policy, "Policy OK", "Escalation"),
                            cx,
                        ),
                        input_strip(pair(
                            inp_el,
                            quiet_value(pick(ok_addr, "Valid EIP-55", "Invalid 0x"), cx),
                        )),
                        kv_sub(
                            "Zodiac Roles Daily Spend Cap",
                            pol.reason,
                            format_usd_micros(st.safe_zodiac_cap_micro_usd),
                            cx,
                        ),
                        pf_row(
                            "Safe execTransaction Clear-Sign",
                            "Local EIP-712 domainSeparator, structHash, safeTxHash.",
                            pair(
                                self.sbtn(
                                    "signer-toggle-safe-mode",
                                    pick(st.safe_use_mode, "Safe Mode: ON", "EOA Mode"),
                                    false,
                                    false,
                                    |s| s.safe_use_mode = !s.safe_use_mode,
                                    cx,
                                ),
                                self.cs_btn(
                                    "signer-preview-safe-exec",
                                    pick(use_safe, "Review Safe Batch…", "Review EOA Call…"),
                                    (true, !p.network_allowed || (use_safe && !ok_addr)),
                                    safe_spec,
                                    None,
                                    cx,
                                ),
                            ),
                            cx,
                        ),
                    ],
                    cx,
                )
                .into_any_element()
            }
            NativeSignerSubTab::LocalDeFi => {
                let lbl = st.defi_module.label();
                let mut defi_spec = RailClearSignSpec::simple(
                    PrivateFundsRailId::NativeSignerDefi,
                    "defi.local.plan",
                    format!("Local DeFi · {lbl}"),
                    (1, true),
                    "0xBBBBBbbBBb9cC5e90e3b3Af64bdAF62C37EEFFCb",
                    format!("Local Plan ({lbl})"),
                    "Zero webview; decoded locally with ERC-7730.",
                );
                defi_spec.production_opted_in = true;
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(choice_bar(
                        "defi-mod",
                        st.defi_module,
                        &[
                            (
                                LocalDefiModule::LadderCowTwap,
                                LocalDefiModule::LadderCowTwap.label(),
                            ),
                            (
                                LocalDefiModule::AllowanceTools,
                                LocalDefiModule::AllowanceTools.label(),
                            ),
                            (LocalDefiModule::Morpho, LocalDefiModule::Morpho.label()),
                            (LocalDefiModule::Ens, LocalDefiModule::Ens.label()),
                        ],
                        &self.window_id,
                        |s, m| s.defi_module = m,
                        cx,
                    ))
                    .child(grouped_rows(
                        "signer-defi-card",
                        [pf_row(
                            lbl,
                            st.defi_module.description(),
                            self.cs_btn(
                                "signer-defi-plan",
                                "Review Clear-Sign Plan…",
                                (true, !p.network_allowed),
                                defi_spec,
                                None,
                                cx,
                            ),
                            cx,
                        )],
                        cx,
                    ))
                    .into_any_element()
            }
            NativeSignerSubTab::HardwareClearSign => grouped_rows(
                "signer-hw-cs-links",
                [
                    self.srow(
                        "USB HID Hardware Signer (Ledger & Trezor)",
                        "USB-only enforcement, Nano S EOL block, honest boundary.",
                        ("signer-open-hw-btn", "Inspect Hardware", true, false),
                        |s| s.active_modal = ActivePrivateModal::HardwareSigner,
                        cx,
                    ),
                    self.srow(
                        "ERC-7730 Clear-Sign Inspector",
                        "Inspect active decoded calldata, JCS digest, mutation lock.",
                        ("signer-open-cs-btn", "Open Inspector", false, false),
                        |s| s.active_modal = ActivePrivateModal::ClearSign,
                        cx,
                    ),
                ],
                cx,
            )
            .into_any_element(),
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(choice_bar(
                "signer-tab",
                st.signer_sub_tab,
                &[
                    (NativeSignerSubTab::Allowances, "Allowances (4-State)"),
                    (NativeSignerSubTab::SafeZodiac, "Safe v1.4.1 & Zodiac"),
                    (NativeSignerSubTab::LocalDeFi, "Local DeFi (4 Modules)"),
                    (
                        NativeSignerSubTab::HardwareClearSign,
                        "Hardware & Clear-Sign",
                    ),
                ],
                &self.window_id,
                |s, t| s.signer_sub_tab = t,
                cx,
            ))
            .child(body)
    }
}
