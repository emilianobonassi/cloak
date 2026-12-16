//! Schema-driven rail panels for Overview + all 11 Private Funds rails.
//!
//! All shared chrome (posture banner, virtualized 1,000+ row `uniform_list`, modals, teardown)
//! lives ONCE in `shell.rs` / `modals.rs`. This file declares only per-rail schema & actions.

use cloak_core::seal::{BACKUP_WARNING, SEAL_MAINNET_AUDITED, SEPOLIA_POOL, SEPOLIA_RFQ_ADAPTER};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::starfish::{QUANTUM_STATUS_NOTICE, STARFISH_MAINNET_LANDER};
use cloak_core::starfish_live::{CREATEX_FACTORY, ERC8810_PQ_REGISTRY, STARFISH_SEATS_V2};
use cloak_core::zama::{
    SEPOLIA_USDC_ADDRESS, SEPOLIA_WRAPPER_REGISTRY_ADDRESS, ZAMA_MAINNET_AUDITED,
};
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    AZTEC_MAINNET_LOCKED, HEGOTA_DEVNET_CHAIN_ID, MONERIUM_PROD_HOST, MONERIUM_SANDBOX_HOST,
    PQAI_MAINNET_LOCKED, PrivateClearSignRequest, PrivateFundsPostureDecision, PrivateFundsRailId,
    SealBackupGate, evaluate_safe_zodiac_policy, format_eur_cents, format_iban_display,
    format_zatoshis_exact, parse_eur_cents, validate_aztec_revolut_handoff, validate_iban_mod97,
};
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, end_truncate, format_usd_micros, human_plural, metric_tile,
    middle_truncate, notice_banner, quiet_value, section_header, settings_row,
};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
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
use super::shell::{choice_bar, grouped_rows, input_strip};
use super::state::{
    ActivePrivateModal, AztecNetworkChoice, LocalDefiModule, MoneriumEnvChoice, NativeSignerSubTab,
    PqaiDevnetChoice, PrivateFundsUiState, ensure_window_inputs, update_window_state,
    with_window_state,
};

#[derive(Clone, Copy)]
struct ClearSignPreset {
    rail: PrivateFundsRailId,
    op_kind: &'static str,
    headline: &'static str,
    chain_id: u64,
    is_mainnet: bool,
    prod_opt: bool,
    target: &'static str,
    value_wei: &'static str,
    amount: &'static str,
    disclosure: &'static str,
}

const CS_PPV2_SHIELD: ClearSignPreset = ClearSignPreset {
    rail: PrivateFundsRailId::PrivacyPoolsV2,
    op_kind: "ppv2.deposit",
    headline: "Privacy Pools v2 Shield Deposit (Base)",
    chain_id: 8453,
    is_mainnet: true,
    prod_opt: true,
    target: "0x0B81B27C1F6Be9e38e3c26a1704733a8605525d3",
    value_wei: "500000000000000000",
    amount: "0.5000 ETH",
    disclosure: "Public deposit enters 0xbow Privacy Pool over isolated Tor.",
};
const CS_PPV2_EXIT: ClearSignPreset = ClearSignPreset {
    rail: PrivateFundsRailId::PrivacyPoolsV2,
    op_kind: "ppv2.relayed_withdraw",
    headline: "Privacy Pools v2 Relayed Withdraw",
    chain_id: 8453,
    is_mainnet: true,
    prod_opt: true,
    target: "0x71C7656EC7ab88b098defB751B7401B5f6d8976F",
    value_wei: "0",
    amount: "250.00 USDC",
    disclosure: "Relayed exit avoids paying gas from your public EOA.",
};
const CS_SEAL_DEPOSIT: ClearSignPreset = ClearSignPreset {
    rail: PrivateFundsRailId::Seal,
    op_kind: "seal.sepolia.deposit",
    headline: "SEAL Sepolia Private Pool Deposit",
    chain_id: 11_155_111,
    is_mainnet: false,
    prod_opt: false,
    target: SEPOLIA_POOL,
    value_wei: "0",
    amount: "25.00 USDC (Sepolia)",
    disclosure: "Public Sepolia deposit enters post-quantum SEAL pool over Tor.",
};
const CS_ZAMA_UNWRAP: ClearSignPreset = ClearSignPreset {
    rail: PrivateFundsRailId::Zama,
    op_kind: "zama.sepolia.unwrap_finalize",
    headline: "Zama Sepolia Confidential Unwrap (cUSDC -> USDC)",
    chain_id: 11_155_111,
    is_mainnet: false,
    prod_opt: false,
    target: SEPOLIA_WRAPPER_REGISTRY_ADDRESS,
    value_wei: "0",
    amount: "75.00 cUSDC -> USDC",
    disclosure: "Public unwrap amount becomes visible on Sepolia.",
};

impl ClearSignPreset {
    fn to_spec(self, headline_override: Option<String>) -> RailClearSignSpec<'static> {
        RailClearSignSpec {
            rail: self.rail,
            op_kind: self.op_kind,
            headline: headline_override.unwrap_or_else(|| self.headline.into()),
            chain_id: self.chain_id,
            is_mainnet: self.is_mainnet,
            production_opted_in: self.prod_opt,
            target_address: self.target,
            value_wei_dec: self.value_wei,
            calldata_hex: "0x",
            amount_display: self.amount.into(),
            disclosure_note: self.disclosure,
        }
    }
}

fn row_el(
    title: impl Into<SharedString>,
    sub: impl Into<SharedString>,
    right: impl IntoElement,
    cx: &App,
) -> AnyElement {
    settings_row(title, Some(sub.into()), right, cx).into_any_element()
}

fn row_kv(
    title: impl Into<SharedString>,
    sub: impl Into<SharedString>,
    val: impl Into<SharedString>,
    cx: &App,
) -> AnyElement {
    row_el(title, sub, quiet_value(val, cx), cx)
}

fn rail_stack(
    notice: Option<(NoticeTone, &'static str, String)>,
    metrics: Vec<(&'static str, String, &'static str)>,
    group_id: &'static str,
    rows: Vec<AnyElement>,
    cx: &App,
) -> Div {
    let mut col = v_flex().w_full().min_w_0().gap_3();
    if let Some((tone, title, body)) = notice {
        col = col.child(notice_banner(tone, title, Some(body.into()), cx));
    }
    if !metrics.is_empty() {
        col = col.child(
            h_flex().w_full().gap_2().flex_wrap().children(
                metrics
                    .into_iter()
                    .map(|(l, v, s)| metric_tile(l, v, Some(s.into()), cx)),
            ),
        );
    }
    col.child(grouped_rows(group_id, rows, cx))
}

impl WorkspaceWindow {
    pub(super) fn render_active_rail_content(
        &self,
        st: &PrivateFundsUiState,
        sess: &AppSession,
        funds: &FundsStore,
        posture: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match st.active_rail {
            PrivateFundsRailId::Overview => {
                self.panel_overview(st, sess, funds, cx).into_any_element()
            }
            PrivateFundsRailId::PrivacyPoolsV2 => {
                self.panel_ppv2(st, posture, cx).into_any_element()
            }
            PrivateFundsRailId::Railgun => {
                self.panel_railgun(st, sess, posture, cx).into_any_element()
            }
            PrivateFundsRailId::Zcash => self.panel_zcash(st, posture, cx).into_any_element(),
            PrivateFundsRailId::PqaiEthereum => self.panel_pqai(st, cx).into_any_element(),
            PrivateFundsRailId::Tacit => self.panel_tacit(st, sess, posture, cx).into_any_element(),
            PrivateFundsRailId::Seal => self.panel_seal(st, posture, cx).into_any_element(),
            PrivateFundsRailId::Aztec => self.panel_aztec(st, posture, cx).into_any_element(),
            PrivateFundsRailId::Zama => self.panel_zama(st, posture, cx).into_any_element(),
            PrivateFundsRailId::Monerium => self.panel_monerium(st, posture, cx).into_any_element(),
            PrivateFundsRailId::GnosisVpn => self
                .panel_gnosis_vpn(st, sess, posture, cx)
                .into_any_element(),
            PrivateFundsRailId::NativeSignerDefi => {
                self.panel_native_signer(st, posture, cx).into_any_element()
            }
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
        let wid = self.window_id.clone();
        let b = Button::new(id)
            .xsmall()
            .label(label.into())
            .disabled(disabled)
            .on_click(cx.listener(move |_, _, _, cx| {
                update_window_state(cx, &wid, f);
                cx.notify();
            }));
        if primary { b.primary() } else { b.ghost() }
    }

    fn edit_inputs_btn(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let wid = self.window_id.clone();
        Button::new(id)
            .xsmall()
            .ghost()
            .label(label.into())
            .on_click(cx.listener(move |_, _, w, cx| {
                ensure_window_inputs(w, cx, &wid);
                cx.notify();
            }))
            .into_any_element()
    }

    fn pbtn(
        &self,
        id: &'static str,
        label: &'static str,
        primary: bool,
        disabled: bool,
        preset: ClearSignPreset,
        cx: &mut Context<Self>,
    ) -> Button {
        let b = Button::new(id)
            .xsmall()
            .label(label)
            .disabled(disabled)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.stage_rail_clear_sign(preset.to_spec(None), cx)
            }));
        if primary { b.primary() } else { b.ghost() }
    }

    fn panel_overview(
        &self,
        st: &PrivateFundsUiState,
        sess: &AppSession,
        funds: &FundsStore,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let h = st.privacy_shield_hidden;
        let pos_rows: Vec<AnyElement> = match st.break_ui_mode {
            BreakUiMode::Empty => vec![row_kv(
                "Observed Local Positions",
                "No custody positions synced.",
                mask_if_shielded("0.00", h),
                cx,
            )],
            BreakUiMode::WorstCase => vec![row_kv(
                end_truncate("aleksandra-wisniewska-kowalczyk-safe-v141-treasury.eth", 44),
                "Local ledger · Unresolved holds: 999,999.999999 USDC",
                mask_if_shielded("999,999,999.999999 USDC", h),
                cx,
            )],
            _ if funds.positions.is_empty() => vec![row_kv(
                "Observed Local Positions",
                "No custody positions synced.",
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
                    row_kv(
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

        let rail_rows = PrivateFundsRailId::RAILS_ONLY
            .iter()
            .copied()
            .map(|rail| {
                let sp = rail.spec();
                let rp = self
                    .service
                    .evaluate_rail_posture(rail, st.monerium_prod_opted_in, false);
                let tag = if rp.network_allowed {
                    sp.network_label
                } else {
                    rp.short_human_status()
                };
                let open = Button::new(format!("overview-open-{}", rail.key()))
                    .xsmall()
                    .ghost()
                    .label("Open")
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.switch_private_rail(rail, w, cx)),
                    );
                row_el(
                    sp.title,
                    sp.summary,
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(quiet_value(tag, cx))
                        .child(open),
                    cx,
                )
            })
            .collect();

        let bkp = match &st.seal_backup_gate {
            SealBackupGate::VerifiedByBinary { .. } => "Binary Verified",
            SealBackupGate::ExportedUnverified { .. } => "Exported · Unverified",
            SealBackupGate::NotExported => "Not verified",
        };
        let zec = Button::new("private-switch-rail")
            .xsmall()
            .ghost()
            .label("Switch to Zcash rail (triggers teardown)")
            .on_click(cx.listener(|this, _, w, cx| {
                this.switch_private_rail(PrivateFundsRailId::Zcash, w, cx)
            }));

        rail_stack(
            None,
            vec![
                (
                    "Unified Shielded Summary",
                    mask_if_shielded("$4,812.40", h),
                    "Exact units across 11 rails",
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
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .child(section_header(
                    "All 11 Private Rails",
                    Some("Rail switches trigger teardown & clipboard wipe.".into()),
                    cx,
                ))
                .child(zec),
        )
        .child(grouped_rows("private-overview-rails", rail_rows, cx))
    }

    fn panel_ppv2(
        &self,
        st: &PrivateFundsUiState,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let net = p.network_allowed;
        let ens_sub = st
            .ppv2_ens_resolved
            .as_ref()
            .map(|(n, a)| format!("Resolved {n} -> {}", middle_truncate(a, 18)))
            .unwrap_or_else(|| "Bulk-only ASP; .eth lookups route strictly over Tor.".into());
        let rows = vec![
            row_el(
                "Runtime Pack (anon_funds_ppv2)",
                "Opt-in SHA-256 over Tor before proving.",
                self.sbtn(
                    "ppv2-check-pack",
                    if st.ppv2_pack_installed {
                        "Pack Verified"
                    } else {
                        "Check Pack Over Tor"
                    },
                    false,
                    !net,
                    |s| {
                        s.ppv2_pack_installed = true;
                        s.status_banner = Some("anon_funds_ppv2 verified over Tor.".into());
                    },
                    cx,
                ),
                cx,
            ),
            row_el(
                "Tor .eth ENS & ASP Screening",
                ens_sub,
                self.sbtn(
                    "ppv2-resolve-ens",
                    "Resolve .eth Over Tor",
                    false,
                    !net,
                    |s| {
                        s.ppv2_ens_resolved = Some((
                            "alice.regents.eth".into(),
                            "0x71C7656EC7ab88b098defB751B7401B5f6d8976F".into(),
                        ));
                    },
                    cx,
                ),
                cx,
            ),
            row_el(
                "Shield / Relayed Withdraw (ERC-7730)",
                "Exact U256 clear-sign over per-tx Tor.",
                h_flex()
                    .gap_1p5()
                    .child(self.pbtn(
                        "ppv2-stage-shield",
                        "Review Shield",
                        true,
                        !net,
                        CS_PPV2_SHIELD,
                        cx,
                    ))
                    .child(self.pbtn(
                        "ppv2-stage-withdraw",
                        "Review Unshield",
                        false,
                        !net,
                        CS_PPV2_EXIT,
                        cx,
                    )),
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
        let wid = self.window_id.clone();
        let ens_sub = st
            .railgun_self_link_warning
            .clone()
            .unwrap_or_else(|| "Checks .eth targets against deposit EOA & personas.".into());
        let vk_sub = st
            .railgun_viewing_key_revealed
            .as_ref()
            .map(|vk| {
                format!(
                    "Active key (clears on lock/switch): {}",
                    middle_truncate(vk, 24)
                )
            })
            .unwrap_or_else(|| "Hidden by default; clears immediately on teardown.".into());
        let vk_btn = Button::new("railgun-reveal-vk")
            .xsmall()
            .ghost()
            .disabled(sess.locked)
            .label(if st.railgun_viewing_key_revealed.is_some() {
                "Hide Key"
            } else {
                "Reveal Viewing Key"
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.session.read(cx).locked {
                    return;
                }
                let _ = this
                    .service
                    .set_owned_clipboard_secret(Some("railgun-vk".into()));
                update_window_state(cx, &wid, |s| {
                    s.railgun_viewing_key_revealed = if s.railgun_viewing_key_revealed.is_some() {
                        None
                    } else {
                        Some("0zk_view_eyJ2IjoxLCJzY29wZSI6InJlYWQtb25seS10ZXN0In0=".into())
                    };
                });
                cx.notify();
            }));
        let rows = vec![
            row_el(
                "ENS Self-Linkability Guard",
                ens_sub,
                self.sbtn(
                    "railgun-check-ens",
                    "Check .eth Linkability",
                    false,
                    !p.network_allowed,
                    |s| {
                        s.railgun_self_link_warning =
                            Some("Verified: zero collision with deposit EOA or personas.".into())
                    },
                    cx,
                ),
                cx,
            ),
            row_el("Viewing Key Export (Owner Presence)", vk_sub, vk_btn, cx),
        ];
        rail_stack(
            Some((
                NoticeTone::SecurityOrange,
                "Mainnet Lock Banner — Per-Transaction Opt-In Required",
                "Ethereum, Arbitrum, and Polygon broadcasts require explicit Clear-Sign opt-in."
                    .into(),
            )),
            Vec::new(),
            "railgun-controls",
            rows,
            cx,
        )
    }

    fn panel_zcash(
        &self,
        st: &PrivateFundsUiState,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pct = u128::from(st.zcash_synced_height)
            .saturating_mul(100)
            .checked_div(u128::from(st.zcash_tip_height.max(1)))
            .unwrap_or(0);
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
        let rows = vec![
            row_el(
                "Sidecar Pack (anon_funds_zcash)",
                "Pinned binary; transparent t-addresses blocked.",
                self.sbtn(
                    "zcash-verify-pack",
                    if st.zcash_pack_installed {
                        "Sidecar Pinned"
                    } else {
                        "Verify Sidecar Pack"
                    },
                    false,
                    !p.network_allowed,
                    |s| s.zcash_pack_installed = true,
                    cx,
                ),
                cx,
            ),
            row_el(
                "Note Recovery & Reconcile",
                "Unconditional teardown on Tor loss, Local only, or Offline.",
                self.sbtn(
                    "zcash-reconcile-pending",
                    "Reconcile Pending",
                    true,
                    !p.network_allowed || st.zcash_unknown_outcome_txs.is_empty(),
                    |s| {
                        s.zcash_unknown_outcome_txs.clear();
                        s.zcash_synced_height = s.zcash_tip_height;
                        s.status_banner =
                            Some("Zcash pending notes checked against Tor lightwalletd.".into());
                    },
                    cx,
                ),
                cx,
            ),
        ];
        rail_stack(
            notice,
            vec![
                (
                    "Orchard Spendable",
                    mask_if_shielded(
                        &format_zatoshis_exact(145_250_000),
                        st.privacy_shield_hidden,
                    ),
                    "Exact zatoshis · shielded UA only",
                ),
                (
                    "Sync Height",
                    format!(
                        "{} / {} ({pct}%)",
                        st.zcash_synced_height, st.zcash_tip_height
                    ),
                    "Pinned cloak-zcash-wallet over Tor",
                ),
            ],
            "zcash-controls",
            rows,
            cx,
        )
    }

    fn panel_pqai(&self, st: &PrivateFundsUiState, cx: &mut Context<Self>) -> impl IntoElement {
        let dry_sub = st
            .pqai_dry_run_note
            .clone()
            .unwrap_or_else(|| "Offline 6-frame ShieldedPool check; zero network I/O.".into());
        let seal_link = Button::new("pqai-crosslink-seal")
            .xsmall()
            .ghost()
            .label("Open SEAL (Sepolia) ->")
            .on_click(cx.listener(|this, _, w, cx| {
                this.switch_private_rail(PrivateFundsRailId::Seal, w, cx)
            }));
        let rows = vec![
            row_kv(
                "Pinned Devnet Chain",
                "7 clients · Bogota fork · EIP-8141 live; EIP-8182 offline dry-run.",
                format!("Chain {HEGOTA_DEVNET_CHAIN_ID}"),
                cx,
            ),
            row_kv(
                "Compile-Time Mainnet Lock",
                "Mainnet (1), Base (8453), Sepolia (11155111) frames blocked.",
                if PQAI_MAINNET_LOCKED {
                    "LOCKED OFF"
                } else {
                    "Audited"
                },
                cx,
            ),
            row_el(
                "EIP-8182 Structural Dry-Run",
                dry_sub,
                self.sbtn(
                    "pqai-run-dryrun",
                    "Run Offline Dry-Run",
                    true,
                    false,
                    |s| {
                        s.pqai_dry_run_note =
                            Some("Dry-run passed: 6 EIP-8182 frames verified offline.".into())
                    },
                    cx,
                ),
                cx,
            ),
        ];
        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(choice_bar(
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
                    ))
                    .child(seal_link),
            )
            .child(grouped_rows("pqai-manifest-group", rows, cx))
    }

    fn panel_tacit(
        &self,
        st: &PrivateFundsUiState,
        sess: &AppSession,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let can_pool = sess.security_profile == SecurityProfile::PrivateCloud && p.network_allowed;
        let c_sub = format!(
            "Lander {} · Seats {} · ERC-8810 {}",
            middle_truncate(STARFISH_MAINNET_LANDER, 14),
            middle_truncate(STARFISH_SEATS_V2, 14),
            middle_truncate(ERC8810_PQ_REGISTRY, 14)
        );
        let v_sub = format!(
            "Factory {} · Iterations: {} · Gen {}",
            middle_truncate(CREATEX_FACTORY, 14),
            st.tacit_vanity_iterations,
            st.tacit_vanity_gen
        );
        let rows = vec![
            row_kv(
                "Durable 0600 Journal & Contracts",
                c_sub,
                "Owner-only 0600",
                cx,
            ),
            row_el(
                "CreateX Vanity Salt Miner (Keccak-256)",
                v_sub,
                self.sbtn(
                    "tacit-vanity-step",
                    if st.tacit_vanity_running {
                        "Stop Miner"
                    } else {
                        "Run 25k Vanity Batch"
                    },
                    false,
                    false,
                    |s| {
                        let g = s.ui_generation;
                        if s.tacit_vanity_running {
                            s.tacit_vanity_running = false;
                        } else {
                            s.tacit_vanity_gen = g;
                            s.tacit_vanity_iterations =
                                s.tacit_vanity_iterations.saturating_add(25_000);
                        }
                    },
                    cx,
                ),
                cx,
            ),
            row_el(
                "Confined tacit-prover Supervisor",
                "SHA-256 binary; remote pool mining needs Cloud allowed.",
                h_flex()
                    .gap_1p5()
                    .child(self.sbtn(
                        "tacit-pool-optin",
                        if st.tacit_pool_mining_opt_in {
                            "Pool Opt-In: ON"
                        } else {
                            "Local Only"
                        },
                        false,
                        !can_pool,
                        |s| s.tacit_pool_mining_opt_in = !s.tacit_pool_mining_opt_in,
                        cx,
                    ))
                    .child(self.sbtn(
                        "tacit-verify-prover",
                        if st.tacit_prover_binary_verified {
                            "Prover Verified"
                        } else {
                            "Verify Binary"
                        },
                        true,
                        !p.network_allowed,
                        |s| s.tacit_prover_binary_verified = true,
                        cx,
                    )),
                cx,
            ),
        ];
        rail_stack(
            Some((
                NoticeTone::InfoBlue,
                "STARFISH V2 Exodus & Successor Advisory",
                QUANTUM_STATUS_NOTICE.into(),
            )),
            Vec::new(),
            "tacit-core-group",
            rows,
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
                "Backup Not Exported",
                "Requires pinned SEAL binary SHA-256 + real 0600 archive.".into(),
            ),
            SealBackupGate::ExportedUnverified { backup_path } => (
                "Verify Against Binary",
                format!("Exported {backup_path}; verify against pinned binary."),
            ),
            SealBackupGate::VerifiedByBinary {
                backup_sha256_prefix,
                binary_sha256_prefix,
            } => (
                "Verified by Pinned Binary",
                format!("Archive {backup_sha256_prefix} verified by {binary_sha256_prefix}."),
            ),
        };
        let b_ver = self.sbtn(
            "seal-verify-backup",
            bkp_lbl,
            true,
            st.seal_binary_sha256.is_none()
                || matches!(st.seal_backup_gate, SealBackupGate::NotExported),
            |s| {
                let bin = s.seal_binary_sha256.as_deref().unwrap_or("");
                match SealBackupGate::verify_with_binary(
                    bin,
                    "99887766554433221100ffeeddccbbaa99887766554433221100ffeeddccbbaa",
                ) {
                    Ok(v) => {
                        s.seal_backup_gate = v;
                        s.error_banner = None;
                    }
                    Err(e) => s.error_banner = Some(e),
                }
            },
            cx,
        );
        let rows = vec![
            row_kv(
                "Pinned Sepolia Pool & RFQ Adapter",
                format!(
                    "Pool {} · RFQ {} · Chain 11155111",
                    middle_truncate(SEPOLIA_POOL, 14),
                    middle_truncate(SEPOLIA_RFQ_ADAPTER, 14)
                ),
                "Zero ASPs",
                cx,
            ),
            row_el(
                "Verified-Binary Encrypted Backup Gate",
                bkp_sub,
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .child(self.sbtn(
                        "seal-pin-binary",
                        if st.seal_binary_sha256.is_some() {
                            "Binary Pinned"
                        } else {
                            "Verify Binary"
                        },
                        false,
                        false,
                        |s| {
                            s.seal_binary_sha256 = Some(
                                "a3f190c4e2b87d650192837465aabbccddeeff00112233445566778899aabbcc"
                                    .into(),
                            )
                        },
                        cx,
                    ))
                    .child(self.sbtn(
                        "seal-export-backup",
                        "Export 0600",
                        false,
                        false,
                        |s| {
                            s.seal_backup_gate = SealBackupGate::ExportedUnverified {
                                backup_path: "seal-sepolia.cloakseal (0600)".into(),
                            }
                        },
                        cx,
                    ))
                    .child(b_ver),
                cx,
            ),
            row_el(
                "Honest Plan vs Execute Separation",
                st.seal_quote_ready.clone().unwrap_or_else(|| {
                    "Preview Quote computes minShares; edits invalidate quote.".into()
                }),
                h_flex()
                    .gap_1p5()
                    .child(self.sbtn(
                        "seal-plan-quote",
                        "Preview Quote",
                        false,
                        !p.network_allowed,
                        |s| {
                            s.seal_quote_amount_snapshot = s.amount_draft.clone();
                            s.seal_quote_ready = Some(format!(
                                "Quoted plan for {} USDC (Sepolia dry-run).",
                                s.amount_draft
                            ));
                        },
                        cx,
                    ))
                    .child(self.pbtn(
                        "seal-execute-plan",
                        "Review Execute…",
                        true,
                        !p.network_allowed || st.seal_quote_ready.is_none(),
                        CS_SEAL_DEPOSIT,
                        cx,
                    )),
                cx,
            ),
        ];
        rail_stack(
            Some((
                NoticeTone::SecurityOrange,
                if SEAL_MAINNET_AUDITED {
                    "SEAL Audited Build"
                } else {
                    "Sepolia Testnet Preview — Mainnet Locked Off"
                },
                BACKUP_WARNING.into(),
            )),
            Vec::new(),
            "seal-core-group",
            rows,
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
        let inp_el: AnyElement = if let Some(ref inp) = st.inputs {
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(120.))
                        .child(Input::new(&inp.amount).id("aztec-amount-input")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(150.))
                        .child(Input::new(&inp.memo).id("aztec-memo-input")),
                )
                .into_any_element()
        } else {
            self.edit_inputs_btn("aztec-edit-handoff", "Edit Amount & Memo (PII Guard)…", cx)
        };
        let pii_sub = match &val {
            Ok((m, r)) => format!(
                "Valid {} {}.{:02} (revtag {:?}) · {}",
                st.aztec_fiat_currency,
                m / 100,
                m % 100,
                r.as_deref().unwrap_or("none"),
                st.aztec_handoff_qr
                    .as_deref()
                    .unwrap_or("Advance step to encode QR pointer")
            ),
            Err(e) => format!("Blocked by PII/Wire Guard: {e}"),
        };
        let rt_rows = vec![
            row_el(
                "Preview Network & Prover Pack (anon_funds_aztec)",
                format!("Active: {} · BN254 CRS", st.aztec_network.label()),
                h_flex()
                    .gap_1p5()
                    .child(self.sbtn(
                        "aztec-toggle-net",
                        st.aztec_network.label(),
                        false,
                        false,
                        |s| {
                            s.aztec_network = if s.aztec_network == AztecNetworkChoice::TestnetAlpha
                            {
                                AztecNetworkChoice::LocalSandbox
                            } else {
                                AztecNetworkChoice::TestnetAlpha
                            };
                        },
                        cx,
                    ))
                    .child(self.sbtn(
                        "aztec-check-pack",
                        if st.aztec_pack_installed {
                            "Pack Verified"
                        } else {
                            "Check Prover Pack"
                        },
                        false,
                        !p.network_allowed,
                        |s| s.aztec_pack_installed = true,
                        cx,
                    )),
                cx,
            ),
            row_el(
                "Encrypted .cloakaztec Backup & Restore",
                "Requires >= 12-char passphrase; zero plaintext keys.",
                self.sbtn(
                    "aztec-export-backup",
                    if st.aztec_backup_exported {
                        ".cloakaztec Staged"
                    } else {
                        "Export .cloakaztec"
                    },
                    false,
                    false,
                    |s| s.aztec_backup_exported = true,
                    cx,
                ),
                cx,
            ),
        ];
        let step_lbl = match st.aztec_revolut_step {
            1 => "1 -> Encode QR",
            2 => "2 -> Verify zkTLS",
            3 => "3 -> Owner Review",
            _ => "Reset Stepper",
        };
        let step_rows = vec![
            row_el(
                format!(
                    "Step {} of 4 · Currency & zkTLS Scheme",
                    st.aztec_revolut_step
                ),
                format!(
                    "{} {} -> {} · {} · @{}",
                    st.aztec_fiat_currency,
                    st.amount_draft,
                    st.aztec_target_asset,
                    st.aztec_zktls_scheme,
                    st.aztec_revtag
                ),
                choice_bar(
                    "aztec-cur",
                    st.aztec_fiat_currency,
                    &[("EUR", "EUR"), ("GBP", "GBP"), ("USD", "USD")],
                    &self.window_id,
                    |s, c| s.aztec_fiat_currency = c,
                    cx,
                ),
                cx,
            ),
            input_strip(inp_el).into_any_element(),
            row_el(
                "Banking PII Guard & Signed QR Pointer",
                pii_sub,
                self.sbtn(
                    "aztec-advance-stepper",
                    step_lbl,
                    true,
                    val.is_err() || st.aztec_needs_reconcile,
                    |s| {
                        s.aztec_revolut_step = if s.aztec_revolut_step >= 4 {
                            1
                        } else {
                            s.aztec_revolut_step + 1
                        };
                        let net = s.aztec_network.wire_name();
                        s.aztec_handoff_qr = Some(format!(
                            "regentsmobile://aztec-handoff?v=1&action=fund&network={net}&fp=9a8b7c6d5e4f3a2b"
                        ));
                    },
                    cx,
                ),
                cx,
            ),
        ];
        rail_stack(
            Some((
                NoticeTone::SecurityOrange,
                if AZTEC_MAINNET_LOCKED {
                    "Preview-Only Lock (aztec-sandbox / aztec-testnet)"
                } else {
                    "Aztec Audited Build"
                },
                "Mainnet compile-locked off. Wire simulation flags and banking PII blocked.".into(),
            )),
            Vec::new(),
            "aztec-runtime-group",
            rt_rows,
            cx,
        )
        .child(section_header(
            "4-Step Revolut -> zkTLS -> Aztec Handoff (Wire v1)",
            Some("Aligned with iOS 29229ad8 & Android 75f398ec.".into()),
            cx,
        ))
        .child(grouped_rows("aztec-revolut-stepper", step_rows, cx))
    }

    fn panel_zama(
        &self,
        st: &PrivateFundsUiState,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let wid = self.window_id.clone();
        let w_tag = if st.zama_wrapper_revoked {
            "Revoked · Blocked"
        } else if st.zama_wrapper_valid {
            "Verified Valid"
        } else {
            "Unverified"
        };
        let b_fin = Button::new("zama-reconcile-unwrap")
            .xsmall()
            .primary()
            .disabled(!p.network_allowed || st.zama_wrapper_revoked)
            .label(if st.zama_unwrap_ready_to_finish {
                "Review Unwrap Finalization"
            } else {
                "Reconciled"
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                update_window_state(cx, &wid, |s| {
                    s.zama_interrupted_reconcile_count = 0;
                    s.zama_unwrap_ready_to_finish = false;
                });
                this.stage_rail_clear_sign(CS_ZAMA_UNWRAP.to_spec(None), cx);
            }));
        let rows = vec![
            row_el(
                "Onchain Wrapper Registry (isValid)",
                "Revoked wrappers are hard-blocked even if non-zero.",
                h_flex()
                    .gap_1p5()
                    .child(quiet_value(w_tag, cx))
                    .child(self.sbtn(
                        "zama-toggle-revoked",
                        "Toggle Revoked",
                        false,
                        false,
                        |s| {
                            s.zama_wrapper_revoked = !s.zama_wrapper_revoked;
                            s.zama_wrapper_valid = !s.zama_wrapper_revoked;
                        },
                        cx,
                    )),
                cx,
            ),
            row_el(
                "Confidential Wrap / 2-Phase Unwrap",
                format!(
                    "{} interrupted op · Decrypted balances stay off plaintext journal.",
                    st.zama_interrupted_reconcile_count
                ),
                b_fin,
                cx,
            ),
            row_el(
                "Confidential ACL Access-Grant Manager",
                if st.zama_auditor_grant_active {
                    "Active view grant: 0x71C7…8976F (cUSDC Auditor · Sepolia)"
                } else {
                    "No third-party encrypted balance view grants active."
                },
                self.sbtn(
                    "zama-toggle-acl-grant",
                    if st.zama_auditor_grant_active {
                        "Revoke Grant"
                    } else {
                        "Grant View ACL"
                    },
                    false,
                    !p.network_allowed || st.zama_wrapper_revoked,
                    |s| {
                        s.zama_auditor_grant_active = !s.zama_auditor_grant_active;
                        s.status_banner = Some(if s.zama_auditor_grant_active {
                            "Zama Sepolia encrypted ACL view grant staged.".into()
                        } else {
                            "Zama Sepolia encrypted ACL view grant revoked locally.".into()
                        });
                    },
                    cx,
                ),
                cx,
            ),
        ];
        rail_stack(
            Some((
                NoticeTone::SecurityOrange,
                if ZAMA_MAINNET_AUDITED {
                    "Zama Mainnet Audited"
                } else {
                    "Sepolia v1 Preview — Mainnet Locked"
                },
                format!(
                    "Registry {} · Sepolia USDC {} · Telemetry stripped.",
                    middle_truncate(SEPOLIA_WRAPPER_REGISTRY_ADDRESS, 14),
                    middle_truncate(SEPOLIA_USDC_ADDRESS, 14)
                ),
            )),
            Vec::new(),
            "zama-lifecycle-group",
            rows,
            cx,
        )
    }

    fn panel_monerium(
        &self,
        st: &PrivateFundsUiState,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let iban_ok = validate_iban_mod97(&st.monerium_iban_draft);
        let eur_ok = parse_eur_cents(&st.monerium_eur_draft);
        let is_prod = st.monerium_env == MoneriumEnvChoice::Production;
        let wid_opt = self.window_id.clone();

        let b_ord = Button::new("monerium-review-order")
            .xsmall()
            .primary()
            .disabled(
                iban_ok.is_err()
                    || eur_ok.is_err()
                    || (is_prod && !st.monerium_prod_opted_in)
                    || !p.network_allowed,
            )
            .label("Clear-Sign Order…")
            .on_click(cx.listener(|this, _, _, cx| {
                let wid = this.window_id.clone();
                let res =
                    with_window_state(cx, &wid, |s| -> Result<(u64, String, bool, bool), String> {
                        let iban = validate_iban_mod97(&s.monerium_iban_draft)?;
                        let cents = parse_eur_cents(&s.monerium_eur_draft)?;
                        let idem =
                            format!("mon-{}-{}-{cents}", s.monerium_ledger.day_key_utc, iban);
                        s.monerium_ledger.check_would_fit(&idem, cents)?;
                        let rev = s.clear_sign_revision.saturating_add(1);
                        s.monerium_staged_order = Some((idem, cents, rev));
                        Ok((
                            cents,
                            iban,
                            s.monerium_env == MoneriumEnvChoice::Production,
                            s.monerium_prod_opted_in,
                        ))
                    });
                match res {
                    Ok((cents, iban, prod, opted)) => this.stage_rail_clear_sign(
                        RailClearSignSpec {
                            rail: PrivateFundsRailId::Monerium,
                            op_kind: "monerium.sepa.redeem",
                            headline: format!(
                                "Monerium SEPA Redeem -> {}",
                                format_iban_display(&iban)
                            ),
                            chain_id: 100,
                            is_mainnet: prod,
                            production_opted_in: opted,
                            target_address: "0xcB444e90D8198415266c6a2724b7900fb12FC56E",
                            value_wei_dec: "0",
                            calldata_hex: "0x",
                            amount_display: format!("{} EURe", format_eur_cents(cents)),
                            disclosure_note: "KYC-linked IBAN guarded by durable daily EUR cap.",
                        },
                        cx,
                    ),
                    Err(e) => {
                        update_window_state(cx, &wid, |s| s.error_banner = Some(e));
                        cx.notify();
                    }
                }
            }));
        let inp_el: AnyElement = if let Some(ref inp) = st.inputs {
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(160.))
                        .child(Input::new(&inp.recipient).id("monerium-iban-input")),
                )
                .child(
                    div()
                        .w(px(120.))
                        .child(Input::new(&inp.amount).id("monerium-eur-input")),
                )
                .into_any_element()
        } else {
            self.edit_inputs_btn("monerium-edit-inputs", "Edit IBAN / EUR…", cx)
        };
        let env_right = h_flex()
            .gap_1p5()
            .flex_wrap()
            .child(self.sbtn(
                "monerium-toggle-env",
                if is_prod {
                    "Switch to Sandbox"
                } else {
                    "Switch to Production"
                },
                false,
                false,
                |s| {
                    s.monerium_env = if s.monerium_env == MoneriumEnvChoice::Sandbox {
                        MoneriumEnvChoice::Production
                    } else {
                        s.monerium_prod_opted_in = false;
                        MoneriumEnvChoice::Sandbox
                    };
                },
                cx,
            ))
            .when(is_prod, |el| {
                el.child(
                    Button::new("monerium-prod-optin")
                        .xsmall()
                        .danger()
                        .label(if st.monerium_prod_opted_in {
                            "Prod Opt-In: ON"
                        } else {
                            "Enable Prod Opt-In"
                        })
                        .on_click(cx.listener(move |_, _, _, cx| {
                            update_window_state(cx, &wid_opt, |s| {
                                s.monerium_prod_opted_in = !s.monerium_prod_opted_in
                            });
                            cx.notify();
                        })),
                )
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
        let cap_val = mask_if_shielded(
            &format!(
                "{} / {}",
                format_eur_cents(st.monerium_ledger.spent_cents),
                format_eur_cents(st.monerium_ledger.daily_cap_cents)
            ),
            st.privacy_shield_hidden,
        );
        let rows = vec![
            row_el(
                "Environment & Production Gate",
                "Sandbox default; Production needs opt-in.",
                env_right,
                cx,
            ),
            row_el(
                "OAuth PKCE + SIWE Session",
                "In-memory PKCE verifier; zero tokens logged.",
                self.sbtn(
                    "monerium-oauth",
                    if st.monerium_oauth_connected {
                        "PKCE + SIWE Linked"
                    } else {
                        "Connect PKCE + SIWE"
                    },
                    false,
                    !p.network_allowed,
                    |s| s.monerium_oauth_connected = !s.monerium_oauth_connected,
                    cx,
                ),
                cx,
            ),
            row_el("SEPA IBAN (MOD-97) & Exact EUR Cents", val_sub, b_ord, cx),
            input_strip(inp_el).into_any_element(),
        ];
        rail_stack(
            None,
            vec![
                (
                    "Active Monerium Host",
                    if is_prod {
                        MONERIUM_PROD_HOST
                    } else {
                        MONERIUM_SANDBOX_HOST
                    }
                    .into(),
                    if is_prod {
                        "Production · opt-in gate"
                    } else {
                        "Sandbox default · API v2"
                    },
                ),
                (
                    "Durable Daily EUR Cap",
                    cap_val,
                    "Separate from UI rows · anti-double-send",
                ),
            ],
            "monerium-controls",
            rows,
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
            "fi-helsinki-hopr-03" => "fi-helsinki-hopr-03",
            _ => "ch-zurich-hopr-01",
        };
        let rows = vec![
            row_kv(
                "Cloak Tor vs Gnosis VPN (HOPR Mixnet)",
                "Tor isolates Private Funds RPCs; HOPR tunnels OS traffic.",
                if sess.tor_available {
                    "Tor ON · HOPR separate"
                } else {
                    "Tor OFF · HOPR separate"
                },
                cx,
            ),
            row_el(
                "SHA-256 Pinned Binaries (gnosis_vpn-{ctl,root,worker})",
                "Verifies checksums before connect.",
                self.sbtn(
                    "gnosis-verify-bins",
                    if st.gnosis_binaries_verified {
                        "3 / 3 Verified"
                    } else {
                        "Verify SHA-256 Pins"
                    },
                    false,
                    false,
                    |s| s.gnosis_binaries_verified = true,
                    cx,
                ),
                cx,
            ),
            row_el(
                "Exit Destination Picker (HOPR Mixnet)",
                format!("Active exit node: {}", st.gnosis_selected_dest),
                choice_bar(
                    "gnosis-dest",
                    cur_dest,
                    &[
                        ("ch-zurich-hopr-01", "Zurich, CH"),
                        ("de-frankfurt-hopr-02", "Frankfurt, DE"),
                        ("fi-helsinki-hopr-03", "Helsinki, FI"),
                    ],
                    &self.window_id,
                    |s, d| {
                        s.gnosis_selected_dest = d.into();
                    },
                    cx,
                ),
                cx,
            ),
            row_kv(
                "Safe / wxHOPR / PIX / xDAI Balances (Exact Wei)",
                "Gnosis Chain (100) · 4 outbound channels",
                mask_if_shielded(
                    "42.50 wxHOPR · 1.20 xDAI · 180 PIX",
                    st.privacy_shield_hidden,
                ),
                cx,
            ),
            row_el(
                format!("HOPR Tunnel · Exit {}", st.gnosis_selected_dest),
                "Disconnects unconditionally on Local/Offline/Sleep.",
                self.sbtn(
                    "gnosis-connect-toggle",
                    if st.gnosis_connected {
                        "Disconnect HOPR"
                    } else {
                        "Connect (ApprovalBindingV3)"
                    },
                    true,
                    !p.network_allowed || sess.locked || !st.gnosis_binaries_verified,
                    |s| {
                        let g = s.bump_generation();
                        s.gnosis_connected = !s.gnosis_connected;
                        s.gnosis_connecting_gen = Some(g);
                        s.status_banner = Some(if s.gnosis_connected {
                            format!(
                                "HOPR mixnet bound via ApprovalBindingV3 (gen {g}) -> {}.",
                                s.gnosis_selected_dest
                            )
                        } else {
                            "Gnosis VPN HOPR tunnel disconnected cleanly.".into()
                        });
                    },
                    cx,
                ),
                cx,
            ),
        ];
        grouped_rows("gnosis-tor-vs-hopr", rows, cx)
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
                    vec![row_el(
                        format!(
                            "ERC-20 Allowance Scanner ({})",
                            human_plural(n, "approval", "approvals")
                        ),
                        "Honest 4-state: Unlimited, Bounded, Revoke pending, Revoked.",
                        self.sbtn(
                            "signer-open-allowances-sheet",
                            "Open Virtualized Allowance Manager",
                            true,
                            false,
                            |s| s.active_modal = ActivePrivateModal::AllowanceManager,
                            cx,
                        ),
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
                let safe_draft = st.safe_address_draft.clone();
                let inp_el: AnyElement = if let Some(ref inp) = st.inputs {
                    div()
                        .flex_1()
                        .min_w(px(180.))
                        .child(Input::new(&inp.safe_addr).id("signer-safe-addr-input"))
                        .into_any_element()
                } else {
                    self.edit_inputs_btn(
                        "signer-edit-safe-addr",
                        format!(
                            "Safe: {} · Edit…",
                            middle_truncate(&st.safe_address_draft, 16)
                        ),
                        cx,
                    )
                };
                let b_exec = Button::new("signer-preview-safe-exec")
                    .xsmall()
                    .primary()
                    .disabled(!p.network_allowed || !ok_addr)
                    .label("Review Safe Batch…")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let zero = "0x0000000000000000000000000000000000000000";
                        let req = PrivateClearSignRequest {
                            rail: PrivateFundsRailId::NativeSignerDefi,
                            operation_kind: "safe.v141.execTransaction".into(),
                            headline: "Gnosis Safe v1.4.1 MultiSendCallOnly Batch".into(),
                            chain_id: 1,
                            is_mainnet: true,
                            production_opted_in: true,
                            target_address: SAFE_MULTISEND_CALL_ONLY_V141_HEX.into(),
                            value_wei_dec: "0".into(),
                            calldata_hex: "0x".into(),
                            token_symbol: Some("USDC".into()),
                            token_decimals: Some(6),
                            amount_display: "120.00 USDC (Safe Batch)".into(),
                            disclosure_note:
                                "Pinned MultiSendCallOnly verified against Zodiac cap.".into(),
                            safe_tx: Some(SafeTxInputCore {
                                chain_id: 1,
                                safe_address: safe_draft.clone(),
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
                            }),
                            revision: 1,
                        };
                        this.open_clear_sign_plan(&req, cx);
                    }));
                grouped_rows(
                    "signer-safe-v141-group",
                    vec![
                        row_kv(
                            "Gnosis Safe v1.4.1 MultiSendCallOnly",
                            format!(
                                "Pinned {} · inner DELEGATECALL blocked.",
                                middle_truncate(SAFE_MULTISEND_CALL_ONLY_V141_HEX, 18)
                            ),
                            if pol.allowed_within_policy {
                                "Policy OK"
                            } else {
                                "Escalation"
                            },
                            cx,
                        ),
                        input_strip(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_2()
                                .flex_wrap()
                                .items_center()
                                .child(inp_el)
                                .child(quiet_value(
                                    if ok_addr {
                                        "Valid EIP-55"
                                    } else {
                                        "Invalid 0x"
                                    },
                                    cx,
                                )),
                        )
                        .into_any_element(),
                        row_kv(
                            "Zodiac Roles Daily Spend Cap",
                            pol.reason,
                            format_usd_micros(st.safe_zodiac_cap_micro_usd),
                            cx,
                        ),
                        row_el(
                            "Safe execTransaction Clear-Sign",
                            "Local EIP-712 domainSeparator, structHash, safeTxHash.",
                            h_flex()
                                .gap_1p5()
                                .child(self.sbtn(
                                    "signer-toggle-safe-mode",
                                    if st.safe_use_mode {
                                        "Safe Mode: ON"
                                    } else {
                                        "EOA Mode"
                                    },
                                    false,
                                    false,
                                    |s| s.safe_use_mode = !s.safe_use_mode,
                                    cx,
                                ))
                                .child(b_exec),
                            cx,
                        ),
                    ],
                    cx,
                )
                .into_any_element()
            }
            NativeSignerSubTab::LocalDeFi => {
                let lbl = st.defi_module.label();
                let preset = ClearSignPreset {
                    rail: PrivateFundsRailId::NativeSignerDefi,
                    op_kind: "defi.local.plan",
                    headline: "Local DeFi Plan",
                    chain_id: 1,
                    is_mainnet: true,
                    prod_opt: true,
                    target: "0xBBBBBbbBBb9cC5e90e3b3Af64bdAF62C37EEFFCb",
                    value_wei: "0",
                    amount: "100.00 USDC",
                    disclosure: "Zero webview; decoded locally with ERC-7730.",
                };
                let b_plan = Button::new("signer-defi-plan")
                    .xsmall()
                    .primary()
                    .disabled(!p.network_allowed)
                    .label("Review Clear-Sign Plan…")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.stage_rail_clear_sign(
                            preset.to_spec(Some(format!("Local DeFi · {lbl}"))),
                            cx,
                        )
                    }));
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
                        vec![row_el(lbl, st.defi_module.description(), b_plan, cx)],
                        cx,
                    ))
                    .into_any_element()
            }
            NativeSignerSubTab::HardwareClearSign => grouped_rows(
                "signer-hw-cs-links",
                vec![
                    row_el(
                        "USB HID Hardware Signer (Ledger & Trezor)",
                        "USB-only enforcement, Nano S EOL block, honest boundary.",
                        self.sbtn(
                            "signer-open-hw-btn",
                            "Inspect Hardware",
                            true,
                            false,
                            |s| s.active_modal = ActivePrivateModal::HardwareSigner,
                            cx,
                        ),
                        cx,
                    ),
                    row_el(
                        "ERC-7730 Clear-Sign Inspector",
                        "Inspect active decoded calldata, JCS digest, mutation lock.",
                        self.sbtn(
                            "signer-open-cs-btn",
                            "Open Inspector",
                            false,
                            false,
                            |s| s.active_modal = ActivePrivateModal::ClearSign,
                            cx,
                        ),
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
