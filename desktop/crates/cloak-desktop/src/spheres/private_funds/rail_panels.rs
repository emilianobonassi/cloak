//! Ultra-lean, schema-driven rail panels for Overview + all 11 Private Funds rails.

use cloak_core::bridge::BridgeAsset;
use cloak_core::seal::{BACKUP_WARNING, SEAL_MAINNET_AUDITED, SEPOLIA_POOL, SEPOLIA_RFQ_ADAPTER};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::starfish::{QUANTUM_STATUS_NOTICE, STARFISH_MAINNET_LANDER};
use cloak_core::starfish_live::{
    CREATEX_FACTORY, ERC8810_PQ_REGISTRY, STARFISH_SEATS_V2, VanityMineRequest, VanityScheme,
    mine_vanity_batch,
};
use cloak_core::zama::{
    SEPOLIA_USDC_ADDRESS, SEPOLIA_WRAPPER_REGISTRY_ADDRESS, ZAMA_MAINNET_AUDITED,
};
use cloak_desktop_service::domains::wallet_review::custody_bridge::{
    PrivateQuoteRequest, RailConnectionState, ZeroizingText,
};
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    AZTEC_MAINNET_LOCKED, HEGOTA_DEVNET_CHAIN_ID, MONERIUM_EURE_GNOSIS_V2_HEX, MONERIUM_PROD_HOST,
    MONERIUM_SANDBOX_HOST, MoneriumDailyCapLedger, PQAI_MAINNET_LOCKED,
    PrivateFundsPostureDecision, PrivateFundsRailId, SealBackupGate, evaluate_safe_zodiac_policy,
    format_eur_cents, format_fiat_minor, format_iban_display, format_zatoshis_exact,
    parse_eur_cents, validate_aztec_revolut_handoff, validate_iban_mod97,
};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, QrMatrix, act_btn, action_group, banner, btn, btn_pair, col,
    encode_qr, end_truncate, ensure_global_window_eviction, format_usd_micros, grouped_rows,
    header_bar, human_plural, kv_sub, metrics_rows, middle_truncate, pick, qr_code_card,
    quiet_value, row_wrap, selectable_row, status_pill, window_mount_hook, wrap_bar,
};
use gpui_kit::component::{
    button::Button,
    h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::sync::Arc;

#[derive(Clone)]
struct PrivateFundsQrSlot {
    card_key: String,
    payload: String,
    rail: PrivateFundsRailId,
    ui_generation: u64,
    service_generation: u64,
    policy_epoch: u64,
    matrix: Option<Arc<QrMatrix>>,
}

fn qr_display_blocked(st: &PrivateFundsUiState, sess: &AppSession) -> bool {
    sess.locked
        || st.privacy_shield_hidden
        || sess.offline_session_enforced
        || sess.security_profile == SecurityProfile::LocalOnly
}

cloak_ui_kit::impl_window_store_global!(tuple PrivateFundsQrGlobal, Option<PrivateFundsQrSlot>);
use wallet_clear_sign_core::{
    SAFE_MULTISEND_CALL_ONLY_V141_HEX, SafeTxInputCore, format_exact_decimal,
};

use crate::state::{AppSession, FundsStore};
use crate::workspace::WorkspaceWindow;

use super::RailClearSignSpec;
use super::models::{
    ActivityEntry, activity_csv, allowances_for_mode, mask_if_shielded,
    rail_rows_for_mode_with_live,
};
use super::shell::{choice_bar, input_strip, pf_row};
use super::state::{
    ActivePrivateModal, LocalDefiModule, MoneriumEnvChoice, NativeSignerSubTab, OverviewTab,
    PqaiDevnetChoice, PrivateFundsUiState, SharedInputs, StagedConfirmEffect, WalletRead,
    copy_owned_secret_to_clipboard, ensure_window_inputs, locate_and_verify_sidecar_binary,
    parse_nonzero_evm_addr, parse_positive_decimal_units, parse_positive_micro_usd,
    scrub_owned_clipboard_if_matching, wipe_opt_secret, with_window_state,
};

pub(super) fn ppv2_chain_meta(chain: &str) -> (u64, bool) {
    match chain {
        "Ethereum" => (1, true),
        "Sepolia" => (11_155_111, false),
        _ => (8453, true),
    }
}

type InputFieldSpec = (&'static str, f32, fn(&SharedInputs) -> &Entity<InputState>);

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
    let mut c = col().gap_3();
    if let Some((tone, title, body)) = notice {
        c = c.child(banner(tone, title, body, cx));
    }
    if !metrics.is_empty() {
        c = c.child(metrics_rows(metrics, cx));
    }
    c.child(grouped_rows(group_id, rows, cx))
}

impl WorkspaceWindow {
    /// Evicts any cached Private Funds receive QR matrix for this window immediately on lock,
    /// teardown, privacy shield toggle, or leaving Private Funds.
    pub(crate) fn evict_private_funds_qr_slot(&self, cx: &mut App) {
        let has_slot = cx
            .try_global::<PrivateFundsQrGlobal>()
            .and_then(|g| g.0.windows.get(&self.window_id))
            .is_some_and(Option::is_some);
        if has_slot {
            *cx.default_global::<PrivateFundsQrGlobal>()
                .0
                .entry_mut(&self.window_id) = None;
        }
    }

    /// Renders a toggleable receive/deposit QR card backed strictly by a pre-encoded `Arc<QrMatrix>`
    /// cached on user click (zero per-render QR encoding) and evicted on rail/generation/posture changes.
    fn render_receive_qr_row(
        &self,
        key: &'static str,
        title: impl Into<SharedString>,
        payload: &str,
        st: &PrivateFundsUiState,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let blocked = qr_display_blocked(st, sess);
        let masked_display = if st.privacy_shield_hidden || sess.locked {
            mask_if_shielded(payload, true)
        } else {
            payload.to_owned()
        };
        let rail = st.active_rail;
        let ui_gen = st.ui_generation;
        let svc_gen = sess.service_generation;
        let policy_epoch = sess.policy_epoch;
        let cached = if blocked {
            None
        } else {
            cx.try_global::<PrivateFundsQrGlobal>()
                .and_then(|g| g.0.windows.get(&self.window_id))
                .and_then(|opt| opt.as_ref())
                .filter(|slot| {
                    slot.card_key == key
                        && slot.payload == payload
                        && slot.rail == rail
                        && slot.ui_generation == ui_gen
                        && slot.service_generation == svc_gen
                        && slot.policy_epoch == policy_epoch
                })
                .map(|slot| slot.matrix.clone())
        };
        let is_open = cached.is_some();
        let payload_owned = payload.to_owned();
        let copy_payload = payload.to_owned();
        let win_hook = self.window_id.clone();
        let toggle = btn(
            format!("pf-qr-toggle-{key}"),
            pick(is_open, "Hide QR", "Show Receive QR"),
            Btn::Ghost,
            blocked,
            cx.listener(move |this, _, _, cx| {
                let win_id = this.window_id.clone();
                let live_sess = this.session.read(cx).clone();
                let (live_rail, live_ui_gen, shielded) = with_window_state(cx, &win_id, |s| {
                    (s.active_rail, s.ui_generation, s.privacy_shield_hidden)
                });
                if live_sess.locked
                    || shielded
                    || live_sess.offline_session_enforced
                    || live_sess.security_profile == SecurityProfile::LocalOnly
                {
                    this.evict_private_funds_qr_slot(cx);
                    cx.notify();
                    return;
                }
                let already = cx
                    .try_global::<PrivateFundsQrGlobal>()
                    .and_then(|g| g.0.windows.get(&win_id))
                    .and_then(|opt| opt.as_ref())
                    .is_some_and(|slot| {
                        slot.card_key == key
                            && slot.payload == payload_owned
                            && slot.rail == live_rail
                            && slot.ui_generation == live_ui_gen
                            && slot.service_generation == live_sess.service_generation
                            && slot.policy_epoch == live_sess.policy_epoch
                    });
                let slot = cx
                    .default_global::<PrivateFundsQrGlobal>()
                    .0
                    .entry_mut(&win_id);
                if already {
                    *slot = None;
                } else {
                    let matrix = encode_qr(payload_owned.as_bytes());
                    *slot = Some(PrivateFundsQrSlot {
                        card_key: key.to_owned(),
                        payload: payload_owned.clone(),
                        rail: live_rail,
                        ui_generation: live_ui_gen,
                        service_generation: live_sess.service_generation,
                        policy_epoch: live_sess.policy_epoch,
                        matrix,
                    });
                }
                cx.notify();
            }),
        );
        let mut wrap = v_flex()
            .w_full()
            .min_w_0()
            .child(window_mount_hook(move |window, cx| {
                ensure_global_window_eviction::<Option<PrivateFundsQrSlot>, PrivateFundsQrGlobal>(
                    &win_hook, window, cx,
                );
            }))
            .child(selectable_row(
                format!("pf-qr-addr-{key}"),
                title,
                masked_display,
                true,
                btn_pair(
                    btn(
                        format!("pf-qr-copy-{key}"),
                        "Copy",
                        Btn::Ghost,
                        blocked,
                        cx.listener(move |this, _, _, cx| {
                            let live_sess = this.session.read(cx).clone();
                            let shielded =
                                with_window_state(cx, &this.window_id, |s| s.privacy_shield_hidden);
                            if live_sess.locked
                                || shielded
                                || live_sess.offline_session_enforced
                                || live_sess.security_profile == SecurityProfile::LocalOnly
                            {
                                return;
                            }
                            let wid = this.window_id.clone();
                            copy_owned_secret_to_clipboard(cx, &wid, &this.service, &copy_payload);
                        }),
                    ),
                    toggle,
                ),
                cx,
            ));
        if let Some(matrix) = cached {
            wrap = wrap.child(
                h_flex()
                    .w_full()
                    .px_3()
                    .pb_3()
                    .gap_3()
                    .items_center()
                    .flex_wrap()
                    .child(qr_code_card(format!("pf-qr-card-{key}"), matrix, 136.0, cx))
                    .child(quiet_value(
                        "Verify address characters carefully before sending funds.",
                        cx,
                    )),
            );
        }
        wrap.into_any_element()
    }

    pub(super) fn render_active_rail_content(
        &self,
        st: &PrivateFundsUiState,
        sess: &AppSession,
        funds: &FundsStore,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let stale_qr = cx
            .try_global::<PrivateFundsQrGlobal>()
            .and_then(|g| g.0.windows.get(&self.window_id))
            .and_then(|opt| opt.as_ref())
            .is_some_and(|slot| {
                qr_display_blocked(st, sess)
                    || slot.rail != st.active_rail
                    || slot.ui_generation != st.ui_generation
                    || slot.service_generation != sess.service_generation
                    || slot.policy_epoch != sess.policy_epoch
            });
        if stale_qr {
            self.evict_private_funds_qr_slot(cx);
        }
        use PrivateFundsRailId as R;
        match st.active_rail {
            R::Overview => {
                use OverviewTab::*;
                let tabs = choice_bar(
                    "pf-overview",
                    st.overview_tab,
                    &[
                        (Balances, "Balances"),
                        (Activity, "Activity"),
                        (FundAi, "Fund AI"),
                        (Swaps, "Swaps"),
                    ],
                    &self.window_id,
                    PrivateFundsUiState::select_overview,
                    cx,
                );
                let content = match st.overview_tab {
                    Balances => self.panel_overview(st, sess, funds, cx).into_any_element(),
                    _ if qr_display_blocked(st, sess) => {
                        let message = pick(
                            st.privacy_shield_hidden,
                            "Select Show Balances to view details.",
                            &p.headline,
                        );
                        quiet_value(message.to_owned(), cx).into_any_element()
                    }
                    Activity => self.panel_activity(st, cx),
                    FundAi | Swaps => self.panel_wallet_quote(st, p, cx),
                };
                col().gap_3().child(tabs).child(content).into_any_element()
            }
            R::PrivacyPoolsV2 => self.panel_ppv2(st, sess, p, cx).into_any_element(),
            R::Railgun => self.panel_railgun(st, sess, p, cx).into_any_element(),
            R::Zcash => self.panel_zcash(st, sess, p, cx).into_any_element(),
            R::PqaiEthereum => self.panel_pqai(st, cx).into_any_element(),
            R::Tacit => self.panel_tacit(st, sess, p, cx).into_any_element(),
            R::Seal => self.panel_seal(st, sess, p, cx).into_any_element(),
            R::Aztec => self.panel_aztec(st, sess, p, cx).into_any_element(),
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

    fn pack_verify_btn(
        &self,
        ids: (&'static str, &'static str),
        flags: (bool, bool),
        labels: (&'static str, &'static str),
        set_flag: fn(&mut PrivateFundsUiState, bool),
        cx: &mut Context<Self>,
    ) -> Button {
        let (id, pack_id) = ids;
        let (installed, disabled) = flags;
        btn(
            id,
            pick(installed, labels.0, labels.1),
            Btn::Ghost,
            disabled,
            cx.listener(move |this, _, _, cx| {
                let ok = this.check_offline_pack_installed(pack_id);
                this.pf_update(cx, |s| {
                    set_flag(s, ok);
                    if ok {
                        s.set_status(format!("Verified {pack_id} pack manifest on disk."));
                    } else {
                        s.set_error(format!(
                            "{pack_id} pack is not installed or SHA-256 unverified; install over Tor first."
                        ));
                    }
                });
            }),
        )
    }

    fn sidecar_verify_btn(
        &self,
        target: (
            &'static str,
            &'static str,
            &'static str,
            &'static [&'static str],
        ),
        flags: (bool, bool, bool),
        labels: (&'static str, &'static str),
        set_flag: fn(&mut PrivateFundsUiState, bool),
        cx: &mut Context<Self>,
    ) -> Button {
        let (id, env_var, bin_stem, subdirs) = target;
        let (installed, primary, disabled) = flags;
        btn(
            id,
            pick(installed, labels.0, labels.1),
            if primary { Btn::Primary } else { Btn::Ghost },
            disabled,
            cx.listener(move |this, _, _, cx| {
                let data_dir = this.service.data_dir();
                let name = if cfg!(windows) {
                    format!("{bin_stem}.exe")
                } else {
                    bin_stem.to_owned()
                };
                let res =
                    locate_and_verify_sidecar_binary(env_var, &[name.as_str()], &data_dir, subdirs);
                this.pf_update(cx, |s| match res {
                    Ok(path) => {
                        set_flag(s, true);
                        s.set_status(format!("Verified {bin_stem} binary ({}).", path.display()));
                    }
                    Err(err) => {
                        set_flag(s, false);
                        s.set_error(err);
                    }
                });
            }),
        )
    }

    fn inputs_or_edit(
        &self,
        st: &PrivateFundsUiState,
        edit_id: &'static str,
        edit_label: impl Into<SharedString>,
        render: impl FnOnce(&SharedInputs) -> AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match st.inputs.as_ref() {
            Some(inp) => render(inp),
            None => act_btn(
                edit_id,
                edit_label,
                Btn::Ghost,
                cx.listener(|this, _, w, cx| {
                    let wid = this.window_id.clone();
                    ensure_window_inputs(w, cx, &wid);
                    cx.notify();
                }),
            )
            .into_any_element(),
        }
    }

    fn two_input_strip(
        &self,
        st: &PrivateFundsUiState,
        edit: (&'static str, impl Into<SharedString>),
        first: InputFieldSpec,
        second: InputFieldSpec,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        input_strip(self.inputs_or_edit(
            st,
            edit.0,
            edit.1,
            |inp| {
                wrap_bar()
                    .flex_1()
                    .child(inp_flex(first.0, first.1, (first.2)(inp)))
                    .child(inp_flex(second.0, second.1, (second.2)(inp)))
                    .into_any_element()
            },
            cx,
        ))
    }

    fn rail_runtime_status_row(
        &self,
        st: &PrivateFundsUiState,
        rail: PrivateFundsRailId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let overview = st.active_rail == PrivateFundsRailId::Overview;
        let probing = st.rails_status_gen.is_some();
        let prod = st.monerium_env == MoneriumEnvChoice::Production;
        let p = self
            .service
            .evaluate_rail_posture(rail, prod, st.monerium_prod_opted_in, false);
        let (badge, tone, detail) = match st.rail_runtime_status(rail) {
            _ if !p.network_allowed => (p.short_human_status(), NoticeTone::Neutral, p.detail),
            Some(rt) => {
                let tone = match rt.connection {
                    RailConnectionState::ConnectedSynced => NoticeTone::LiveGreen,
                    RailConnectionState::StagedDisconnected => NoticeTone::InfoBlue,
                    RailConnectionState::NotConnected => NoticeTone::SecurityOrange,
                };
                let mut detail = rt.detail.clone();
                if !overview && let Some(bal) = &rt.balance_summary {
                    detail = format!(
                        "{} · {detail}",
                        mask_if_shielded(bal, st.privacy_shield_hidden)
                    );
                }
                let label = match (rail, rt.connection) {
                    (PrivateFundsRailId::PrivacyPoolsV2, RailConnectionState::ConnectedSynced) => {
                        "Wallet connected"
                    }
                    _ => rt.connection.label(),
                };
                (label, tone, detail)
            }
            None => (
                "Not connected",
                NoticeTone::Neutral,
                rail.spec().summary.to_owned(),
            ),
        };
        let action = if overview {
            act_btn(
                format!("overview-open-{}", rail.key()),
                "Open",
                Btn::Ghost,
                cx.listener(move |this, _, window, cx| {
                    scrub_owned_clipboard_if_matching(cx, &this.window_id, None, &this.service);
                    this.service
                        .teardown_custody_sidecars("Switched Private Funds rail");
                    this.switch_private_rail(rail, window, cx);
                }),
            )
        } else {
            btn(
                format!("pf-rail-refresh-{}", rail.key()),
                pick(probing, "Checking…", "Refresh"),
                Btn::Ghost,
                probing || p.requires_hard_teardown || st.last_locked,
                cx.listener(move |this, _, _, cx| {
                    if rail == PrivateFundsRailId::PrivacyPoolsV2 {
                        this.refresh_all_stores(cx);
                    }
                    this.refresh_private_rails_runtime_status(cx);
                }),
            )
        };
        pf_row(
            rail.spec().title,
            detail,
            btn_pair(status_pill(badge, tone, cx), action),
            cx,
        )
    }

    fn resolve_private_ens_over_tor(&self, rail: PrivateFundsRailId, cx: &mut Context<Self>) {
        let Ok(live) = self.service.snapshot() else {
            return;
        };
        if live.locked
            || live.offline_session_enforced
            || live.security_profile == SecurityProfile::LocalOnly
            || !live.tor_available
        {
            self.pf_update(cx, |s| {
                s.set_error(
                    "Tor ENS resolution blocked: unlock Private Funds and verify the Private Funds Tor circuit first.",
                );
            });
            return;
        }
        let win_id = self.window_id.clone();
        let prep = with_window_state(cx, &win_id, |s| {
            let name = s.recipient_draft.trim().to_owned();
            if name.is_empty() || !name.to_ascii_lowercase().ends_with(".eth") {
                s.set_error("Enter a .eth name in the target input field to resolve over Tor.");
                return None;
            }
            let seq = s.next_async_seq();
            s.ens_resolve_gen = Some(seq);
            s.set_status(format!("Resolving {name} strictly over isolated Tor…"));
            Some((s.ui_generation, seq, name))
        });
        cx.notify();
        let Some((ui_gen, seq, name)) = prep else {
            return;
        };
        let svc = self.service.clone();
        let sgen = live.service_generation;
        let epoch = live.policy_epoch;
        let name_req = name.clone();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { svc.resolve_ens_over_tor(&name_req) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let Ok(now) = this.service.snapshot() else {
                    return;
                };
                if now.locked
                    || now.offline_session_enforced
                    || now.security_profile == SecurityProfile::LocalOnly
                    || !now.tor_available
                    || now.service_generation != sgen
                    || now.policy_epoch != epoch
                {
                    with_window_state(cx, &win_id, |s| {
                        if s.ens_resolve_gen == Some(seq) {
                            s.ens_resolve_gen = None;
                        }
                    });
                    return;
                }
                this.pf_update(cx, |s| {
                    if s.ui_generation != ui_gen || s.ens_resolve_gen != Some(seq) {
                        return;
                    }
                    s.ens_resolve_gen = None;
                    if !s.recipient_draft.trim().eq_ignore_ascii_case(&name) {
                        return;
                    }
                    match res {
                        Ok(resolved) => {
                            if let Some(ref addr) = resolved.address {
                                s.ppv2_ens_resolved = Some((resolved.name.clone(), addr.clone()));
                                if rail == PrivateFundsRailId::Railgun {
                                    let self_linked = s
                                        .wallet_public_address
                                        .as_deref()
                                        .is_some_and(|eoa| eoa.eq_ignore_ascii_case(addr));
                                    s.railgun_self_link_warning = Some(if self_linked {
                                        format!(
                                            "SELF-LINK WARNING: {} resolves to your opened deposit EOA ({addr}). Use a separate recipient.",
                                            resolved.name
                                        )
                                    } else {
                                        format!(
                                            "Verified over isolated Tor: {} → {addr} (no match with opened deposit EOA).",
                                            resolved.name
                                        )
                                    });
                                }
                                s.set_status(format!(
                                    "Resolved {} → {addr} over isolated Tor.",
                                    resolved.name
                                ));
                            } else {
                                s.ppv2_ens_resolved = None;
                                s.set_error(format!(
                                    "ENS {} returned no EVM address record over Tor.",
                                    resolved.name
                                ));
                            }
                            s.ens_last_result = Some(resolved);
                        }
                        Err(err) => {
                            if rail == PrivateFundsRailId::Railgun {
                                s.railgun_self_link_warning = Some(err.to_string());
                            }
                            s.set_error(err.to_string());
                        }
                    }
                });
            });
        })
        .detach();
    }

    fn reveal_railgun_viewing_key_live(&self, cx: &mut Context<Self>) {
        let Ok(live) = self.service.snapshot() else {
            return;
        };
        if live.locked
            || live.offline_session_enforced
            || live.security_profile == SecurityProfile::LocalOnly
        {
            return;
        }
        let win_id = self.window_id.clone();
        let had_key = with_window_state(cx, &win_id, |s| {
            if s.railgun_viewing_key_revealed.is_some() {
                wipe_opt_secret(&mut s.railgun_viewing_key_revealed);
                s.set_status("RAILGUN viewing key hidden and wiped from RAM.");
                true
            } else {
                false
            }
        });
        if had_key {
            scrub_owned_clipboard_if_matching(cx, &win_id, None, &self.service);
            cx.notify();
            return;
        }
        let (ui_gen, seq) = with_window_state(cx, &win_id, |s| {
            let seq = s.next_async_seq();
            s.railgun_vk_busy_gen = Some(seq);
            s.set_status("Confirm your identity to reveal the RAILGUN 0zk viewing key…");
            (s.ui_generation, seq)
        });
        cx.notify();
        let svc = self.service.clone();
        let sgen = live.service_generation;
        let epoch = live.policy_epoch;
        let rx = svc.request_owner_presence_async(
            "Confirm it is you to export your RAILGUN 0zk viewing key.",
            sgen,
        );
        cx.spawn(async move |weak, cx| {
            let auth_res = rx.recv().await;
            let presence = match auth_res {
                Ok(Ok(p)) => p,
                Ok(Err(err)) => {
                    let _ = weak.update(cx, |this, cx| {
                        let restricted = this.pf_posture_stale(sgen, epoch);
                        this.pf_update(cx, |s| {
                            if s.ui_generation == ui_gen && s.railgun_vk_busy_gen == Some(seq) {
                                s.railgun_vk_busy_gen = None;
                                if !restricted {
                                    s.set_error(err.to_string());
                                }
                            }
                        });
                    });
                    return;
                }
                Err(_) => {
                    let _ = weak.update(cx, |this, cx| {
                        let restricted = this.pf_posture_stale(sgen, epoch);
                        this.pf_update(cx, |s| {
                            if s.ui_generation == ui_gen && s.railgun_vk_busy_gen == Some(seq) {
                                s.railgun_vk_busy_gen = None;
                                if !restricted {
                                    s.set_error("Owner authentication did not complete.");
                                }
                            }
                        });
                    });
                    return;
                }
            };
            let still_live = weak
                .update(cx, |this, cx| {
                    let Ok(now) = this.service.snapshot() else {
                        return false;
                    };
                    let ok = !now.locked
                        && !now.offline_session_enforced
                        && now.security_profile != SecurityProfile::LocalOnly
                        && now.service_generation == sgen
                        && now.policy_epoch == epoch
                        && with_window_state(cx, &win_id, |s| {
                            s.ui_generation == ui_gen && s.railgun_vk_busy_gen == Some(seq)
                        });
                    if !ok {
                        with_window_state(cx, &win_id, |s| {
                            if s.railgun_vk_busy_gen == Some(seq) {
                                s.railgun_vk_busy_gen = None;
                            }
                        });
                        cx.notify();
                    }
                    ok
                })
                .unwrap_or(false);
            if !still_live {
                return;
            }
            let svc_bg = svc.clone();
            let vk_res = cx
                .background_executor()
                .spawn(async move {
                    svc_bg
                        .reveal_railgun_viewing_key(&presence)
                        .map(ZeroizingText::new)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let Ok(now) = this.service.snapshot() else {
                    return;
                };
                if now.locked
                    || now.offline_session_enforced
                    || now.security_profile == SecurityProfile::LocalOnly
                    || now.service_generation != sgen
                    || now.policy_epoch != epoch
                {
                    with_window_state(cx, &win_id, |s| {
                        if s.railgun_vk_busy_gen == Some(seq) {
                            s.railgun_vk_busy_gen = None;
                        }
                    });
                    return;
                }
                this.pf_update(cx, |s| {
                    if s.ui_generation != ui_gen || s.railgun_vk_busy_gen != Some(seq) {
                        return;
                    }
                    s.railgun_vk_busy_gen = None;
                    match vk_res {
                        Ok(mut vk) => {
                            s.railgun_viewing_key_revealed = Some(vk.take());
                            s.set_status("RAILGUN viewing key revealed in volatile RAM (wipes on hide/lock/switch).");
                        }
                        Err(err) => s.set_error(err.to_string()),
                    }
                });
            });
        })
        .detach();
    }

    fn panel_activity(&self, st: &PrivateFundsUiState, cx: &mut Context<Self>) -> AnyElement {
        const PAGE: usize = 16;
        let mode = self.break_ui_mode(cx);
        let activity = &st.activity;
        use super::state::ActivityLoad::*;
        let saved = match &activity.load {
            _ if mode != BreakUiMode::Normal => Arc::default(),
            Ready(rows) => rows.clone(),
            Failed => {
                return self.srow(
                    "Couldn’t read wallet activity",
                    "Check the wallet connection.",
                    ("pf-activity-retry", "Retry", false, false),
                    |s| s.activity.load = Idle,
                    cx,
                );
            }
            Idle | Reading(_) => {
                if matches!(activity.load, Idle) {
                    self.load_wallet_activity(st, cx);
                }
                return quiet_value("Reading activity…", cx).into_any_element();
            }
        };
        let previews = rail_rows_for_mode_with_live(st, st.active_rail, mode, &[])
            .into_iter()
            .map(|row| ActivityEntry {
                source: "Previews",
                network: "Local",
                updated: String::new(),
                row,
            })
            .collect::<Vec<_>>();
        let query = st.filter_query.trim().to_ascii_lowercase();
        let filter = activity.filter;
        let matches = move |e: &&ActivityEntry| {
            (filter.is_empty() || filter == e.source) && e.row.matches(&query)
        };
        let entries: Vec<_> = saved.iter().chain(&previews).filter(&matches).collect();
        let count = entries.len();
        let pages = count.div_ceil(PAGE).max(1);
        let page = activity.page.min(pages - 1);
        let rows = entries
            .iter()
            .skip(page * PAGE)
            .take(PAGE)
            .map(|entry| {
                let mut row = entry.row.clone();
                if !entry.updated.is_empty() {
                    row.secondary = format!("{} · {}", entry.updated, row.secondary);
                }
                row
            })
            .collect();
        let actions = wrap_bar()
            .child(self.sbtn(
                "pf-activity-refresh",
                "Refresh",
                false,
                mode != BreakUiMode::Normal,
                |s| s.activity.load = Idle,
                cx,
            ))
            .child(btn(
                "pf-activity-export",
                "Export redacted CSV",
                Btn::Ghost,
                mode != BreakUiMode::Normal || count == 0,
                cx.listener(move |this, _, _, cx| {
                    let csv = activity_csv(saved.iter().chain(&previews).filter(&matches));
                    this.export_wallet_activity(csv, cx);
                }),
            ))
            .children(
                [
                    ("Previous", page.saturating_sub(1)),
                    ("Next", (page + 1).min(pages - 1)),
                ]
                .map(|(label, target)| {
                    btn(
                        format!("pf-activity-{label}"),
                        label,
                        Btn::Ghost,
                        target == page,
                        cx.listener(move |this, _, _, cx| {
                            this.pf_update(cx, |s| {
                                s.activity.page = target;
                                s.rail_list_scroll = UniformListScrollHandle::new();
                            })
                        }),
                    )
                }),
            );
        let filters = [
            ("", "All"),
            ("Reviews", "Reviews"),
            ("Transactions", "Transactions"),
            ("Previews", "Previews"),
        ];
        let chips = choice_bar(
            "pf-activity-filter",
            filter,
            &filters,
            &self.window_id,
            |s, filter| {
                s.activity.filter = filter;
                s.activity.page = 0;
                s.rail_list_scroll = UniformListScrollHandle::new();
            },
            cx,
        );
        let note = "Latest 64 reviews plus transactions and local previews. Export omits addresses, hashes and memos.";
        col()
            .child(chips)
            .child(header_bar(
                format!("{count} matches · Page {} of {pages}", page + 1),
                Some(note.into()),
                Some(actions.into_any_element()),
                cx,
            ))
            .child(self.render_virtualized_rail_rows(
                st,
                "Activity",
                "No matching activity",
                rows,
                cx,
            ))
            .into_any_element()
    }

    fn panel_wallet_quote(
        &self,
        st: &PrivateFundsUiState,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use BridgeAsset::{BaseUsdc, EthereumEth, TempoUsdce};
        let fixture = self.service.is_fixture_mode();
        let ai = st.overview_tab == OverviewTab::FundAi;
        let live_swap = !ai && !fixture;
        let mut assets =
            [BaseUsdc, EthereumEth, TempoUsdce].map(|asset| (asset, asset.short_label()));
        if live_swap {
            assets[1].1 = "Ethereum WETH";
        }
        let providers = [
            (EthereumEth, "zkAPI"),
            (BaseUsdc, "Venice"),
            (TempoUsdce, "Boundless"),
        ];
        let (src, dst) = (st.quote_source, st.quote_target);
        let decimals = src.relay_decimals() as u8;
        let precision = if fixture { decimals } else { decimals.min(8) };
        let amount = parse_positive_decimal_units(&st.amount_draft, precision);
        let recipient = if st.recipient_draft.trim().is_empty() && ai {
            Ok(None)
        } else {
            parse_nonzero_evm_addr(&st.recipient_draft).map(Some)
        };
        let hint = if !p.network_allowed {
            Some(p.headline.as_str())
        } else if !fixture && self.break_ui_mode(cx) != BreakUiMode::Normal {
            Some("Leave the preview to request a wallet quote.")
        } else if !fixture && st.wallet_chain_id != Some(src.chain_id()) {
            Some("Open the source wallet in Vault & Seed.")
        } else if !ai && fixture && src == dst {
            Some("Choose different assets for the swap.")
        } else if amount.is_err() {
            Some(if precision == 8 {
                "Enter a positive amount with up to eight decimal places."
            } else {
                "Enter a positive amount in the source asset’s units."
            })
        } else if recipient.is_err() {
            Some("Enter a valid, nonzero Ethereum address. Check mixed-case spelling.")
        } else if ai
            && !fixture
            && st
                .wallet_public_address
                .as_ref()
                .is_some_and(|owner| owner.eq_ignore_ascii_case(st.recipient_draft.trim()))
        {
            Some("Use the provider’s deposit address or leave it blank.")
        } else {
            None
        };
        let exact = amount
            .map(|u| format_exact_decimal(u, precision, true))
            .unwrap_or_default();
        let wid = &self.window_id;
        let (to, route, destination_chain_id, destination_token_symbol) = if live_swap {
            // CoW exchanges tokens on one chain. Across bridges the same token.
            let bar = choice_bar(
                "pf-quote-target",
                st.swap_to_base,
                &[(true, "Base WETH"), (false, "Ethereum USDC")],
                wid,
                |s, base| {
                    s.swap_to_base = base;
                    s.discard_quote();
                },
                cx,
            );
            if st.swap_to_base {
                (bar, "Base WETH".to_owned(), 8453, "WETH")
            } else {
                (bar, "Ethereum USDC".to_owned(), 1, "USDC")
            }
        } else {
            let targets = if ai { &providers } else { &assets };
            let Some((_, destination)) = targets.iter().find(|(asset, _)| *asset == dst) else {
                return quiet_value("Destination unavailable.", cx).into_any_element();
            };
            let bar = choice_bar(
                "pf-quote-target",
                dst,
                targets,
                wid,
                |s, asset| {
                    s.quote_target = asset;
                    s.discard_quote();
                },
                cx,
            );
            let route = if ai {
                format!("{destination} ({})", dst.short_label())
            } else {
                dst.short_label().to_owned()
            };
            (bar, route, dst.chain_id(), dst.symbol())
        };
        let source = if live_swap && src == EthereumEth {
            "WETH"
        } else {
            src.symbol()
        };
        let request = PrivateQuoteRequest {
            source_chain_id: src.chain_id(),
            source_token_symbol: source,
            source_amount_decimal: exact.clone(),
            destination_chain_id,
            destination_token_symbol,
            max_slippage_bps: st.slippage_bps as u32,
            recipient_address: recipient.unwrap_or_default(),
        };
        let mut spec = RailClearSignSpec::simple(
            PrivateFundsRailId::Overview,
            pick(ai, "preview.fund_ai", "preview.swap"),
            pick(ai, "Fund AI", "Swap assets"),
            (src.chain_id(), true),
            request
                .recipient_address
                .clone()
                .unwrap_or_else(|| "No provider deposit address".into()),
            format!(
                "{exact} {} {source} → {route} · Max slippage {}.{:02}%",
                src.chain_name(),
                st.slippage_bps / 100,
                st.slippage_bps % 100
            ),
            "Preview only. No signature or transfer.",
        );
        spec.token = Some((source.into(), decimals));
        let from = choice_bar(
            "pf-quote-source",
            src,
            if fixture { &assets } else { &assets[..2] },
            wid,
            |s, asset| {
                s.quote_source = asset;
                s.discard_quote();
            },
            cx,
        );
        let options = [(30, "0.3%"), (50, "0.5%"), (100, "1%"), (200, "2%")];
        let slip = choice_bar(
            "pf-quote-slip",
            st.slippage_bps,
            &options,
            wid,
            |s, bps| {
                s.slippage_bps = bps;
                s.discard_quote();
            },
            cx,
        );
        let input = self.two_input_strip(
            st,
            ("pf-quote-edit", "Enter amount and address"),
            ("pf-quote-amount", 120., |i| &i.amount),
            ("pf-quote-address", 180., |i| &i.recipient),
            cx,
        );
        let review = btn(
            "pf-quote-preview",
            pick(fixture, "Review request", "Preview quote"),
            Btn::Primary,
            hint.is_some() || st.wallet_views.pending.is_some(),
            cx.listener(move |this, _, _, cx| {
                this.stage_rail_clear_sign(spec.clone(), None, cx);
                if !fixture {
                    let request = request.clone();
                    this.load_wallet_view(
                        WalletRead::Quote,
                        move |svc| {
                            if ai {
                                svc.private_ai_fund_quote(request)
                            } else {
                                svc.private_swap_quote(request)
                            }
                        },
                        |s, quote| s.wallet_views.quote = Some(quote),
                        cx,
                    );
                }
            }),
        );
        let destination_label = pick(ai, "Optional provider address", "Recipient address");
        let note = if fixture {
            "Fixture preview. No funds move."
        } else if live_swap && src.chain_id() == destination_chain_id {
            "Mainnet preview only. CoW receives the recipient address to price this swap."
        } else {
            "Mainnet preview only. No signature or transfer."
        };
        let rows = [
            pf_row("From", "", from, cx),
            pf_row(pick(ai, "Provider", "To"), route, to, cx),
            pf_row("Max slippage", "", slip, cx),
            input,
            pf_row(
                destination_label,
                hint.unwrap_or("Editing any field cancels the preview.")
                    .to_owned(),
                review,
                cx,
            ),
        ];
        action_group(
            "pf-quote",
            pick(ai, "Fund AI", "Swap assets"),
            Some(note.into()),
            rows,
            cx,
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
        let break_mode = self.break_ui_mode(cx);
        let h = st.privacy_shield_hidden || sess.locked;
        let mut pos_rows: Vec<AnyElement> = match break_mode {
            BreakUiMode::Empty => vec![kv_sub(
                "Observed Local Positions",
                "Zero custody positions synced.",
                mask_if_shielded("0.00", h),
                cx,
            )],
            BreakUiMode::One => vec![kv_sub(
                "Preview Shielded Vault (1)",
                "Dev /break-ui single-item fixture · Holds: 0.00",
                mask_if_shielded("1.00 USDC", h),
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
                .enumerate()
                .map(|(ix, p)| {
                    let obs = p
                        .observed
                        .format_with_unit(sess.display_locale)
                        .unwrap_or_else(|_| p.observed.atomic_decimal.clone());
                    let holds = p
                        .total_unresolved_holds()
                        .map(|v| format_exact_decimal(v, p.observed.decimals, true))
                        .unwrap_or_else(|_| "0".into());
                    selectable_row(
                        format!("pf-overview-pos-{ix}"),
                        format!(
                            "{} · Holds: {}",
                            p.observed_source,
                            mask_if_shielded(&holds, h)
                        ),
                        mask_if_shielded(&p.account_id, h),
                        true,
                        quiet_value(mask_if_shielded(&obs, h), cx),
                        cx,
                    )
                })
                .collect(),
        };
        if break_mode == BreakUiMode::Normal {
            let opened = st.wallet_public_address.as_deref();
            let observed = funds.positions.first().map(|p| p.account_id.as_str());
            for (id, title, address) in [
                (
                    "overview-wallet-eoa",
                    "Opened EVM Custody Address QR",
                    opened,
                ),
                ("overview-receive", "Observed Receive Address QR", observed),
            ] {
                if let Some(value) = address.map(str::trim).filter(|a| !a.is_empty()) {
                    pos_rows.push(self.render_receive_qr_row(id, title, value, st, sess, cx));
                }
            }
        }
        let runtime = &st.rails_runtime;
        for (name, status) in [
            ("EVM wallet", &runtime.wallet_sidecar),
            ("Zcash wallet", &runtime.zcash_sidecar),
        ] {
            let label = match status {
                Some(s) if s.staged && s.verified => {
                    pick(s.running, "Running · Verified", "Staged · Verified")
                }
                _ => "Not connected",
            };
            let detail = status
                .as_ref()
                .map_or("Refresh to check the wallet.", |s| &s.detail);
            pos_rows.push(kv_sub(name, detail.to_owned(), label, cx));
        }
        let summary_val = match break_mode {
            BreakUiMode::Empty => "0 positions".into(),
            BreakUiMode::One => "1 preview position".into(),
            BreakUiMode::WorstCase => "999,999,999.999999 USDC".into(),
            BreakUiMode::Huge => "1,284 entries / rail".into(),
            _ => human_plural(
                funds.positions.len(),
                "observed position",
                "observed positions",
            ),
        };
        let rail_rows: Vec<_> = PrivateFundsRailId::RAILS_ONLY
            .iter()
            .map(|&rail| self.rail_runtime_status_row(st, rail, cx))
            .collect();
        let bkp = match &st.seal_backup_gate {
            SealBackupGate::VerifiedByBinary { .. } => "Binary Verified",
            SealBackupGate::ExportedUnverified { .. } => "Exported · Unverified",
            SealBackupGate::NotExported => "Not verified",
        };
        let probing = st.rails_status_gen.is_some();
        let refresh = btn(
            "private-refresh-rails-status",
            pick(probing, "Refreshing…", "Refresh wallet status"),
            Btn::Ghost,
            probing
                || st.last_locked
                || st.last_offline
                || st.last_profile == Some(SecurityProfile::LocalOnly),
            cx.listener(|this, _, _, cx| this.refresh_private_rails_runtime_status(cx)),
        );
        rail_stack(
            None,
            vec![
                (
                    "Observed Custody Summary",
                    mask_if_shielded(&summary_val, h),
                    "From local wallet records",
                ),
                ("SEAL Backup Gate", bkp.into(), "0600 encrypted archive"),
            ],
            "private-overview-positions",
            pos_rows,
            cx,
        )
        .child(header_bar(
            "All 11 Private Rails",
            Some("Rail switches trigger teardown & clipboard wipe.".into()),
            Some(refresh.into_any_element()),
            cx,
        ))
        .child(grouped_rows("private-overview-rails", rail_rows, cx))
    }

    fn panel_ppv2(
        &self,
        st: &PrivateFundsUiState,
        sess: &AppSession,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (net, chain) = (p.network_allowed, st.ppv2_chain);
        let (cid, is_main) = ppv2_chain_meta(chain);
        let amt_res = parse_positive_decimal_units(&st.amount_draft, 6);
        let norm_draft = st
            .recipient_draft
            .trim()
            .trim_end_matches('.')
            .to_ascii_lowercase();
        let addr_res = match st.ppv2_ens_resolved.as_ref() {
            Some((ens_name, resolved_addr)) if ens_name == &norm_draft => {
                parse_nonzero_evm_addr(resolved_addr)
            }
            _ => parse_nonzero_evm_addr(&st.recipient_draft),
        };
        let valid_target = addr_res.as_deref().unwrap_or("");
        let amt_disp = amt_res
            .as_ref()
            .map(|u| format!("{} USDC", format_exact_decimal(*u, 6, true)))
            .unwrap_or_default();
        let can_stage = net && amt_res.is_ok() && addr_res.is_ok();
        let mk_spec = |op, head, note| {
            let mut s = RailClearSignSpec::simple(
                PrivateFundsRailId::PrivacyPoolsV2,
                op,
                head,
                (cid, is_main),
                valid_target,
                amt_disp.clone(),
                note,
            );
            s.production_opted_in = true;
            s.token = Some(("USDC".into(), 6));
            s
        };
        let shield = mk_spec(
            "ppv2.deposit",
            format!("Privacy Pools v2 Shield ({chain})"),
            "Public deposit enters 0xbow Privacy Pool over isolated Tor.",
        );
        let exit = mk_spec(
            "ppv2.relayed_withdraw",
            format!("Privacy Pools v2 Relayed Withdraw ({chain})"),
            "Relayed exit avoids paying gas from your public EOA.",
        );
        let inp_row = self.two_input_strip(
            st,
            ("ppv2-edit-inputs", "Enter Amount & Target 0x…"),
            ("ppv2-amount-input", 116., |i| &i.amount),
            ("ppv2-target-input", 160., |i| &i.recipient),
            cx,
        );
        let target_hint =
            if st.amount_draft.trim().is_empty() && st.recipient_draft.trim().is_empty() {
                "Enter exact USDC amount and non-zero 0x pool or exit address.".into()
            } else {
                format!(
                    "Amount: {} · Target: {}",
                    amt_res.as_ref().err().unwrap_or(&amt_disp),
                    addr_res.as_ref().unwrap_or_else(|e| e),
                )
            };
        let ens_sub = st
            .ppv2_ens_resolved
            .as_ref()
            .map(|(n, a)| format!("Resolved {n} → {a}"))
            .unwrap_or_else(|| "Bulk-only ASP; .eth lookups route strictly over Tor.".into());
        let ens_busy = st.ens_resolve_gen.is_some();
        let connected = st.wallet_chain_id == Some(cid) && st.wallet_sidecar_ready();
        let fixture = self.service.is_fixture_mode();
        let live = !fixture && self.break_ui_mode(cx) == BreakUiMode::Normal;
        let syncing = matches!(st.wallet_views.pending, Some((WalletRead::Pool, _)));
        let pool_detail = if !net {
            p.headline.clone()
        } else if !live {
            "Fixture preview. Presets fill the deposit amount.".into()
        } else if st.privacy_shield_hidden {
            "Select Show Balances to sync the pool.".into()
        } else if !connected {
            format!("Open your {chain} wallet in Vault & Seed.")
        } else if let Some(stats) = &st.wallet_views.pool {
            super::models::pool_summary(stats)
        } else {
            "Sync to check pool activity. Event counts can include repeat deposits.".into()
        };
        // USDC denominations from the wallet engine's CANONICAL_BUCKETS, never inferred crowd sizes.
        let presets = wrap_bar()
            .when(live, |bar| {
                bar.child(btn(
                    "ppv2-sync",
                    pick(syncing, "Syncing…", "Sync pool"),
                    Btn::Ghost,
                    !net || !connected
                        || st.privacy_shield_hidden
                        || st.wallet_views.pending.is_some()
                        || st.clear_sign_dispatch_gen.is_some(),
                    cx.listener(move |this, _, _, cx| {
                        this.load_wallet_view(
                            WalletRead::Pool,
                            move |svc| svc.sync_privacy_pool(cid),
                            |s, stats| s.wallet_views.pool = Some(stats),
                            cx,
                        );
                    }),
                ))
            })
            .children(["100", "500", "1000", "5000"].map(|amount| {
                let mut deposit = shield.clone();
                deposit.amount_display = format!("{amount} USDC");
                btn(
                    format!("ppv2-amount-{amount}"),
                    deposit.amount_display.clone(),
                    Btn::Ghost,
                    !net || (!connected && !fixture)
                        || st.rails_status_gen.is_some()
                        || st.clear_sign_dispatch_gen.is_some(),
                    cx.listener(move |this, _, window, cx| {
                        ensure_window_inputs(window, cx, &this.window_id);
                        let input = with_window_state(cx, &this.window_id, |s| {
                            s.invalidate_clear_sign("Deposit amount changed.");
                            s.amount_draft = amount.into();
                            s.inputs.as_ref().map(|i| i.amount.clone())
                        });
                        if let Some(input) = input {
                            input.update(cx, |i, cx| i.set_value(amount, window, cx));
                        }
                        if !deposit.target_address.is_empty() {
                            this.stage_rail_clear_sign(deposit.clone(), None, cx);
                        }
                        cx.notify();
                    }),
                )
            }));
        let mut rows = vec![
            self.rail_runtime_status_row(st, PrivateFundsRailId::PrivacyPoolsV2, cx),
            pf_row(format!("{chain} pool"), pool_detail, presets, cx),
            pf_row(
                "Runtime Pack (anon_funds_ppv2)",
                "Opt-in SHA-256 verification over Tor before proving.",
                self.pack_verify_btn(
                    ("ppv2-check-pack", "anon_funds_ppv2"),
                    (st.ppv2_pack_installed, !net),
                    ("Pack Verified", "Verify Pack On Disk"),
                    |s, ok| s.ppv2_pack_installed = ok,
                    cx,
                ),
                cx,
            ),
            selectable_row(
                "ppv2-ens-resolved-text",
                "Tor .eth ENS & ASP Screening",
                ens_sub,
                st.ppv2_ens_resolved.is_some(),
                btn(
                    "ppv2-resolve-ens",
                    pick(ens_busy, "Resolving Tor…", "Resolve .eth Over Tor"),
                    Btn::Ghost,
                    !net || ens_busy,
                    cx.listener(|this, _, _, cx| {
                        this.resolve_private_ens_over_tor(PrivateFundsRailId::PrivacyPoolsV2, cx);
                    }),
                ),
                cx,
            ),
            inp_row,
            selectable_row(
                "ppv2-target-hint-text",
                format!("Shield / Relayed Withdraw ({chain} · Chain {cid})"),
                target_hint,
                addr_res.is_ok(),
                btn_pair(
                    self.cs_btn(
                        "ppv2-stage-shield",
                        "Review Shield",
                        (true, !can_stage),
                        shield,
                        None,
                        cx,
                    ),
                    self.cs_btn(
                        "ppv2-stage-withdraw",
                        "Review Unshield",
                        (false, !can_stage),
                        exit,
                        None,
                        cx,
                    ),
                ),
                cx,
            ),
        ];
        if let Ok(ref valid_addr) = addr_res {
            rows.push(self.render_receive_qr_row(
                "ppv2-target",
                format!("Target Address QR ({chain})"),
                valid_addr,
                st,
                sess,
                cx,
            ));
        }
        if st.ppv2_unknown_outcome_pending {
            rows.push(pf_row(
                "Pending Exit Reconciliation",
                "Requires verified durable custody receipt before clearing.",
                btn(
                    "ppv2-reconcile-pending",
                    "Reconcile Pending",
                    Btn::Primary,
                    !net,
                    cx.listener(|this, _, _, cx| {
                        this.reconcile_private_rail_pending(
                            PrivateFundsRailId::PrivacyPoolsV2,
                            None,
                            cx,
                        );
                    }),
                ),
                cx,
            ));
        }
        col()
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
                |s, c| {
                    if s.ppv2_chain != c {
                        s.ppv2_chain = c;
                        s.wallet_views.pool = None;
                        if matches!(s.wallet_views.pending, Some((WalletRead::Pool, _))) {
                            s.wallet_views.pending = None;
                        }
                        s.invalidate_clear_sign(
                            "Privacy Pools v2 network changed — re-stage review.",
                        );
                    }
                },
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
            .map(|vk| format!("Active key (clears on hide/lock/switch): {vk}"))
            .unwrap_or_else(|| "Hidden by default; clears immediately on hide or teardown.".into());
        let vk_busy = st.railgun_vk_busy_gen.is_some();
        let vk_btn = btn(
            "railgun-reveal-vk",
            if vk_busy {
                "Authorizing…"
            } else {
                pick(
                    st.railgun_viewing_key_revealed.is_some(),
                    "Hide Key",
                    "Reveal Viewing Key",
                )
            },
            Btn::Ghost,
            vk_blocked || vk_busy,
            cx.listener(|this, _, _, cx| this.reveal_railgun_viewing_key_live(cx)),
        );
        let vk_controls: AnyElement = if st.railgun_viewing_key_revealed.is_some() {
            btn_pair(
                btn(
                    "railgun-copy-vk",
                    "Copy (Auto-Scrub)",
                    Btn::Ghost,
                    vk_blocked || vk_busy,
                    cx.listener(|this, _, _, cx| {
                        let wid = this.window_id.clone();
                        let maybe = with_window_state(cx, &wid, |s| {
                            s.railgun_viewing_key_revealed
                                .clone()
                                .map(ZeroizingText::new)
                        });
                        if let Some(secret) = maybe {
                            copy_owned_secret_to_clipboard(cx, &wid, &this.service, &secret);
                            this.pf_update(cx, |s| {
                                s.set_status(
                                    "Copied RAILGUN viewing key (auto-scrubs in 30s or on hide/lock).",
                                );
                            });
                        }
                    }),
                ),
                vk_btn,
            )
            .into_any_element()
        } else {
            vk_btn.into_any_element()
        };
        let ens_busy = st.ens_resolve_gen.is_some();
        let rg_inp = input_strip(self.inputs_or_edit(
            st,
            "railgun-edit-ens-input",
            "Enter .eth Target Name…",
            |inp| inp_flex("railgun-ens-input", 180., &inp.recipient).into_any_element(),
            cx,
        ));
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
                self.rail_runtime_status_row(st, PrivateFundsRailId::Railgun, cx),
                rg_inp,
                selectable_row(
                    "railgun-ens-diag",
                    "ENS Self-Linkability Guard",
                    st.railgun_self_link_warning.clone().unwrap_or_else(|| {
                        "Checks .eth targets against opened deposit EOA strictly over Tor.".into()
                    }),
                    st.ppv2_ens_resolved.is_some(),
                    btn(
                        "railgun-check-ens",
                        pick(ens_busy, "Checking Tor…", "Check .eth Linkability"),
                        Btn::Ghost,
                        !p.network_allowed || ens_busy,
                        cx.listener(|this, _, _, cx| {
                            this.resolve_private_ens_over_tor(PrivateFundsRailId::Railgun, cx);
                        }),
                    ),
                    cx,
                ),
                selectable_row(
                    "railgun-viewing-key-readout",
                    "Viewing Key Export (Owner Presence)",
                    vk_sub,
                    st.railgun_viewing_key_revealed.is_some(),
                    vk_controls,
                    cx,
                ),
            ],
            cx,
        )
    }

    fn panel_zcash(
        &self,
        st: &PrivateFundsUiState,
        sess: &AppSession,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (bal_str, sync_str) = match self.break_ui_mode(cx) {
            BreakUiMode::WorstCase => (
                format_zatoshis_exact(2_100_000_000_000_000),
                "3,184,220 / 3,184,500 (99%)".into(),
            ),
            BreakUiMode::One => (format_zatoshis_exact(100_000_000), "1 / 1 (100%)".into()),
            _ if st.zcash_tip_height == 0 && st.zcash_unified_address.is_none() => (
                format_zatoshis_exact(0),
                "Sidecar / daemon not connected".into(),
            ),
            _ => {
                let pct = u128::from(st.zcash_synced_height)
                    .saturating_mul(100)
                    .checked_div(u128::from(st.zcash_tip_height.max(1)))
                    .unwrap_or(0);
                (
                    format_zatoshis_exact(st.zcash_spendable_zatoshis),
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
        let mut zcash_rows = vec![
            self.rail_runtime_status_row(st, PrivateFundsRailId::Zcash, cx),
            pf_row(
                "Sidecar Pack (anon_funds_zcash)",
                "Pinned binary; transparent t-addresses blocked.",
                self.sidecar_verify_btn(
                    (
                        "zcash-verify-pack",
                        "CLOAK_ZCASH_WALLET_BIN",
                        "cloak-zcash-wallet",
                        &["zcash", "packs/anon_funds_zcash", "binaries", ""],
                    ),
                    (st.zcash_pack_installed, false, !p.network_allowed),
                    ("Binary Verified", "Verify Sidecar Pack"),
                    |s, ok| s.zcash_pack_installed = ok,
                    cx,
                ),
                cx,
            ),
            pf_row(
                "Isolated 24-Word Zcash Orchard Seed & Recovery",
                "Create, restore, or export encrypted 0600 Zcash backup behind fresh OS Owner Presence.",
                act_btn(
                    "zcash-open-seed-recovery",
                    "Create / Restore 24-Word Seed…",
                    Btn::Ghost,
                    cx.listener(|this, _, w, cx| {
                        let wid = this.window_id.clone();
                        ensure_window_inputs(w, cx, &wid);
                        this.pf_update(cx, |s| {
                            s.active_modal = ActivePrivateModal::SeedRecovery;
                            s.pending_modal_focus = true;
                        });
                    }),
                ),
                cx,
            ),
            pf_row(
                "Note Recovery & Reconcile",
                "Unconditional teardown on Tor loss, Local only, or Offline.",
                btn(
                    "zcash-reconcile-pending",
                    "Reconcile Pending",
                    Btn::Primary,
                    !p.network_allowed || st.zcash_unknown_outcome_txs.is_empty(),
                    cx.listener(|this, _, _, cx| {
                        this.reconcile_private_rail_pending(PrivateFundsRailId::Zcash, None, cx);
                    }),
                ),
                cx,
            ),
        ];
        if let Some(ref ua) = st.zcash_unified_address
            && !ua.trim().is_empty()
        {
            zcash_rows.push(self.render_receive_qr_row(
                "zcash-unified-addr",
                "Orchard Unified Receive Address QR",
                ua.trim(),
                st,
                sess,
                cx,
            ));
        }
        if !st.zcash_unknown_outcome_txs.is_empty() {
            zcash_rows.push(selectable_row(
                "zcash-pending-txids",
                "Pending Unknown-Outcome Tx Hashes",
                st.zcash_unknown_outcome_txs.join("\n"),
                true,
                quiet_value(
                    human_plural(st.zcash_unknown_outcome_txs.len(), "txid", "txids"),
                    cx,
                ),
                cx,
            ));
        }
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
            zcash_rows,
            cx,
        )
    }

    fn panel_pqai(&self, st: &PrivateFundsUiState, cx: &mut Context<Self>) -> impl IntoElement {
        let seal_link = act_btn(
            "pqai-crosslink-seal",
            "Open SEAL (Sepolia) →",
            Btn::Ghost,
            cx.listener(|this, _, w, cx| {
                let wid = this.window_id.clone();
                scrub_owned_clipboard_if_matching(cx, &wid, None, &this.service);
                this.service
                    .teardown_custody_sidecars("Switched Private Funds rail");
                this.switch_private_rail(PrivateFundsRailId::Seal, w, cx);
            }),
        );
        col()
            .gap_3()
            .child(btn_pair(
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
                    self.rail_runtime_status_row(st, PrivateFundsRailId::PqaiEthereum, cx),
                    kv_sub(
                        "Pinned Devnet Chain",
                        "7 clients · Bogota fork · EIP-8141 live; EIP-8182 offline policy check.",
                        format!("Chain {HEGOTA_DEVNET_CHAIN_ID}"),
                        cx,
                    ),
                    kv_sub(
                        "Compile-Time Mainnet Lock",
                        "Mainnet (1), Base (8453), Sepolia (11155111) frames blocked.",
                        pick(PQAI_MAINNET_LOCKED, "LOCKED OFF", "Audited"),
                        cx,
                    ),
                    selectable_row(
                        "pqai-dryrun-diag",
                        "EIP-8182 Structural Policy Check",
                        st.pqai_dry_run_note.clone().unwrap_or_else(|| {
                            "Offline policy & chain-lock verification; zero network I/O.".into()
                        }),
                        false,
                        btn(
                            "pqai-run-dryrun",
                            "Run Offline Dry-Run",
                            Btn::Primary,
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.run_pqai_offline_structural_check(cx);
                            }),
                        ),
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
        let vanity_sub = match st.tacit_vanity_best.as_ref() {
            Some((addr, bits, salt)) => format!(
                "Factory {CREATEX_FACTORY} · {} salts · Best {addr} ({bits} zero bits) · salt {salt}",
                st.tacit_vanity_iterations,
            ),
            None => format!(
                "Factory {CREATEX_FACTORY} · {} salts searched · Gen {}",
                st.tacit_vanity_iterations, st.tacit_vanity_gen
            ),
        };
        rail_stack(
            Some((
                NoticeTone::InfoBlue,
                "STARFISH V2 Exodus & Successor Advisory",
                QUANTUM_STATUS_NOTICE.into(),
            )),
            Vec::new(),
            "tacit-core-group",
            vec![
                self.rail_runtime_status_row(st, PrivateFundsRailId::Tacit, cx),
                selectable_row(
                    "tacit-pinned-contracts",
                    "Durable 0600 Journal & Contracts",
                    format!(
                        "Lander {STARFISH_MAINNET_LANDER}\nSeats {STARFISH_SEATS_V2}\nERC-8810 {ERC8810_PQ_REGISTRY}"
                    ),
                    true,
                    quiet_value("Owner-only 0600", cx),
                    cx,
                ),
                selectable_row(
                    "tacit-vanity-best-readout",
                    "CreateX Vanity Salt Miner (Keccak-256)",
                    vanity_sub,
                    true,
                    self.sbtn(
                        "tacit-vanity-step",
                        "Mine 512 Salts",
                        false,
                        sess.locked || sess.offline_session_enforced,
                        |s| {
                            let req = VanityMineRequest {
                                scheme: VanityScheme::TacitCreate3,
                                deployer: None,
                                factory: None,
                                init_code_hash: None,
                                chain_id: 1,
                                start_nonce: s.tacit_vanity_iterations,
                                iterations: 512,
                            };
                            match mine_vanity_batch(&req) {
                                Ok(res) => {
                                    s.tacit_vanity_gen = s.ui_generation;
                                    s.tacit_vanity_iterations = res.next_nonce;
                                    let improve = s
                                        .tacit_vanity_best
                                        .as_ref()
                                        .is_none_or(|(_, bits, _)| res.leading_zero_bits > *bits);
                                    if improve {
                                        s.tacit_vanity_best = Some((
                                            res.predicted_address,
                                            res.leading_zero_bits,
                                            res.salt,
                                        ));
                                    }
                                    s.error_banner = None;
                                }
                                Err(err) => s.set_error(err),
                            }
                        },
                        cx,
                    ),
                    cx,
                ),
                pf_row(
                    "Confined tacit-prover Supervisor",
                    "SHA-256 pinned binary; remote pool mining needs Cloud allowed.",
                    btn_pair(
                        self.sbtn(
                            "tacit-pool-optin",
                            pick(st.tacit_pool_mining_opt_in, "Pool Opt-In: ON", "Local Only"),
                            false,
                            !can_pool,
                            |s| s.tacit_pool_mining_opt_in = !s.tacit_pool_mining_opt_in,
                            cx,
                        ),
                        self.sidecar_verify_btn(
                            (
                                "tacit-verify-prover",
                                "CLOAK_TACIT_PROVER_BIN",
                                "tacit-prover",
                                &["tacit", "binaries", ""],
                            ),
                            (st.tacit_prover_binary_verified, true, false),
                            ("Binary Verified", "Verify Local Binary"),
                            |s, ok| s.tacit_prover_binary_verified = ok,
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
        sess: &AppSession,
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
        let amt_el = self.inputs_or_edit(
            st,
            "seal-edit-amt",
            "Edit Sepolia Amount…",
            |inp| {
                div()
                    .w(px(160.))
                    .child(Input::new(&inp.amount).id("seal-amount-input"))
                    .into_any_element()
            },
            cx,
        );
        let amt_res = parse_positive_decimal_units(&st.amount_draft, 6);
        let quote_fresh = st.seal_quote_ready.is_some()
            && !st.seal_quote_amount_snapshot.is_empty()
            && st.seal_quote_amount_snapshot == st.amount_draft;
        let seal_spec = RailClearSignSpec::simple(
            PrivateFundsRailId::Seal,
            "seal.sepolia.deposit",
            "SEAL Sepolia Private Pool Deposit",
            (11_155_111, false),
            SEPOLIA_POOL,
            format!("{} USDC (Sepolia)", st.seal_quote_amount_exact),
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
                self.rail_runtime_status_row(st, PrivateFundsRailId::Seal, cx),
                selectable_row(
                    "seal-pinned-contracts",
                    "Pinned Sepolia Pool & RFQ Adapter (Chain 11155111)",
                    format!("Pool {SEPOLIA_POOL}\nRFQ {SEPOLIA_RFQ_ADAPTER}"),
                    true,
                    quiet_value("Zero ASPs", cx),
                    cx,
                ),
                self.render_receive_qr_row(
                    "seal-sepolia-pool",
                    "Sepolia Pool Deposit Address QR",
                    SEPOLIA_POOL,
                    st,
                    sess,
                    cx,
                ),
                selectable_row(
                    "seal-backup-receipt",
                    "Verified-Binary Encrypted Backup Gate",
                    bkp_sub,
                    !matches!(st.seal_backup_gate, SealBackupGate::NotExported),
                    btn(
                        "seal-verify-backup",
                        bkp_lbl,
                        Btn::Ghost,
                        false,
                        cx.listener(|this, _, _, cx| {
                            let data_dir = this.service.data_dir();
                            this.pf_update(cx, |s| s.verify_seal_backup_on_disk(&data_dir));
                        }),
                    ),
                    cx,
                ),
                input_strip(amt_el),
                selectable_row(
                    "seal-plan-status",
                    "Honest Plan vs Execute Separation",
                    st.seal_quote_ready.clone().unwrap_or_else(|| {
                        if st.amount_draft.trim().is_empty() {
                            "Enter an exact Sepolia USDC amount (up to 6 decimals) to stage a plan."
                                .into()
                        } else if let Err(ref e) = amt_res {
                            format!("Invalid amount: {e}")
                        } else {
                            "Preview stages a local dry-run plan; any amount edit invalidates it."
                                .into()
                        }
                    }),
                    false,
                    btn_pair(
                        self.sbtn(
                            "seal-plan-quote",
                            "Preview Plan",
                            false,
                            !p.network_allowed || amt_res.is_err(),
                            |s| {
                                if let Ok(units) = parse_positive_decimal_units(&s.amount_draft, 6)
                                {
                                    let exact = format_exact_decimal(units, 6, true);
                                    s.seal_quote_amount_snapshot = s.amount_draft.clone();
                                    s.seal_quote_amount_exact = exact.clone();
                                    s.seal_quote_ready = Some(format!(
                                        "Local dry-run plan staged for {exact} USDC \
                                         (live minShares quote requires pinned seal-cli over Tor)."
                                    ));
                                    s.error_banner = None;
                                }
                            },
                            cx,
                        ),
                        self.cs_btn(
                            "seal-execute-plan",
                            "Review Execute…",
                            (true, !p.network_allowed || !quote_fresh),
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
        sess: &AppSession,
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
        let inp_el = self.inputs_or_edit(
            st,
            "aztec-edit-handoff",
            "Edit Amount, Revtag & Memo…",
            |inp| {
                wrap_bar()
                    .flex_1()
                    .child(inp_flex("aztec-amount-input", 110., &inp.amount))
                    .child(inp_flex("aztec-revtag-input", 120., &inp.recipient))
                    .child(inp_flex("aztec-memo-input", 130., &inp.memo))
                    .into_any_element()
            },
            cx,
        );
        let pii_sub = match &val {
            Ok((m, r)) => format!(
                "Valid {} (revtag {}) · {}",
                format_fiat_minor(st.aztec_fiat_currency, *m),
                r.as_deref().unwrap_or("none"),
                st.aztec_handoff_qr
                    .as_deref()
                    .unwrap_or("Attach verified Aztec sidecar to sign QR pointer")
            ),
            Err(_) if st.amount_draft.trim().is_empty() && st.memo_draft.trim().is_empty() => {
                "Enter amount (1.00–5,000.00), optional @revtag, and PII-free memo.".into()
            }
            Err(e) => format!("Blocked by PII/Wire Guard: {e}"),
        };
        let step_lbl = match st.aztec_revolut_step {
            1 => "1 → Validate & Sign QR",
            2 => "2 → Verify zkTLS",
            3 => "3 → Owner Review",
            _ => "Reset Stepper",
        };
        let amt_shown = pick(
            st.amount_draft.trim().is_empty(),
            "—",
            st.amount_draft.trim(),
        );
        let mut stepper_rows = vec![
            pf_row(
                format!(
                    "Step {} of 4 · Currency & zkTLS Scheme",
                    st.aztec_revolut_step
                ),
                format!(
                    "{} {amt_shown} → {} · {}",
                    st.aztec_fiat_currency, st.aztec_target_asset, st.aztec_zktls_scheme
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
            selectable_row(
                "aztec-handoff-diag",
                "Banking PII Guard & Signed QR Pointer",
                pii_sub,
                st.aztec_handoff_qr.is_some(),
                btn(
                    "aztec-advance-stepper",
                    step_lbl,
                    Btn::Primary,
                    !p.network_allowed || val.is_err() || st.aztec_needs_reconcile,
                    cx.listener(|this, _, _, cx| {
                        let mode = this.break_ui_mode(cx);
                        this.pf_update(cx, |s| s.advance_aztec_stepper(mode));
                    }),
                ),
                cx,
            ),
        ];
        if let Some(ref qr_payload) = st.aztec_handoff_qr {
            stepper_rows.push(self.render_receive_qr_row(
                "aztec-handoff",
                "Signed Aztec Revolut Handoff QR",
                qr_payload,
                st,
                sess,
                cx,
            ));
        }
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
                self.rail_runtime_status_row(st, PrivateFundsRailId::Aztec, cx),
                pf_row(
                    "Preview Network & Prover Pack (anon_funds_aztec)",
                    format!("Active: {} · BN254 CRS", st.aztec_network.label()),
                    btn_pair(
                        self.sbtn(
                            "aztec-toggle-net",
                            st.aztec_network.label(),
                            false,
                            false,
                            PrivateFundsUiState::toggle_aztec_network,
                            cx,
                        ),
                        self.pack_verify_btn(
                            ("aztec-check-pack", "anon_funds_aztec"),
                            (st.aztec_pack_installed, !p.network_allowed),
                            ("Pack Verified", "Verify Prover Pack"),
                            |s, ok| s.aztec_pack_installed = ok,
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
                            ".cloakaztec Verified",
                            "Export .cloakaztec",
                        ),
                        false,
                        false,
                    ),
                    |s| {
                        s.aztec_backup_exported = false;
                        s.set_error(
                            "Attach a verified Aztec custody sidecar to export an encrypted \
                             0600 .cloakaztec backup.",
                        );
                    },
                    cx,
                ),
            ],
            cx,
        )
        .child(action_group(
            "aztec-revolut-stepper",
            "4-Step Revolut → zkTLS → Aztec Handoff (Wire v1)",
            Some("Aligned with iOS 29229ad8 & Android 75f398ec.".into()),
            stepper_rows,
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
                "Verified Onchain (isValid)",
                "Unverified · Awaiting RPC",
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
        #[cfg(any(test, feature = "fixture-pilot"))]
        let wrapper_ctrl = self.sbtn(
            "zama-toggle-revoked",
            "Toggle Revoked",
            false,
            false,
            |s| {
                s.zama_wrapper_revoked = !s.zama_wrapper_revoked;
                s.zama_wrapper_valid = false;
                if s.zama_wrapper_revoked {
                    s.invalidate_clear_sign("Zama wrapper revoked — acknowledgments cleared.");
                }
            },
            cx,
        );
        #[cfg(not(any(test, feature = "fixture-pilot")))]
        let wrapper_ctrl = btn(
            "zama-verify-registry",
            "Refresh Zama Status",
            Btn::Ghost,
            !p.network_allowed,
            cx.listener(|this, _, _, cx| this.refresh_private_rails_runtime_status(cx)),
        );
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
                self.rail_runtime_status_row(st, PrivateFundsRailId::Zama, cx),
                selectable_row(
                    "zama-pinned-contracts",
                    "Pinned Sepolia Registry & USDC (Telemetry Stripped)",
                    format!(
                        "Registry {SEPOLIA_WRAPPER_REGISTRY_ADDRESS}\nUSDC {SEPOLIA_USDC_ADDRESS}"
                    ),
                    true,
                    quiet_value("Chain 11155111", cx),
                    cx,
                ),
                pf_row(
                    "Onchain Wrapper Registry (isValid)",
                    "Revoked wrappers are hard-blocked even if non-zero.",
                    btn_pair(quiet_value(w_tag, cx), wrapper_ctrl),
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
                        None,
                        cx,
                    ),
                    cx,
                ),
                pf_row(
                    "Confidential ACL Access-Grant Manager",
                    pick(
                        st.zama_auditor_grant_active,
                        "Verified Sepolia view grant active (explicit expiry; wildcard disabled).",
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
                        None,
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
                            }),
                            cx,
                        );
                    }
                    Err(e) => this.pf_update(cx, |s| s.set_error(e)),
                }
            }),
        );
        let inp_row = self.two_input_strip(
            st,
            ("monerium-edit-inputs", "Edit IBAN / EUR…"),
            ("monerium-iban-input", 150., |i| &i.recipient),
            ("monerium-eur-input", 116., |i| &i.amount),
            cx,
        );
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
                el.child(btn(
                    "monerium-prod-optin",
                    pick(
                        st.monerium_prod_opted_in,
                        "Prod Opt-In: ON",
                        "Enable Prod Opt-In",
                    ),
                    Btn::Danger,
                    !p.network_allowed,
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
        let iban_disp = if st.monerium_iban_draft.trim().is_empty() {
            "Enter SEPA IBAN".into()
        } else {
            iban_ok
                .as_ref()
                .map(|c| format_iban_display(c))
                .unwrap_or_else(|e| e.clone())
        };
        let eur_disp = if st.monerium_eur_draft.trim().is_empty() {
            "Enter EUR amount".into()
        } else {
            eur_ok
                .as_ref()
                .map(|c| format!("{} ({c} cents)", format_eur_cents(*c)))
                .unwrap_or_else(|e| e.clone())
        };
        let val_sub = format!("IBAN: {iban_disp} · Amount: {eur_disp}");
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
                self.rail_runtime_status_row(st, PrivateFundsRailId::Monerium, cx),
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
                            "PKCE + SIWE Connected",
                            "Connect PKCE + SIWE",
                        ),
                        false,
                        !p.network_allowed,
                    ),
                    |s| {
                        s.monerium_oauth_connected = false;
                        s.set_error(
                            "Attach a verified Monerium OAuth PKCE + SIWE custody sidecar to \
                             connect a live session.",
                        );
                    },
                    cx,
                ),
                selectable_row(
                    "monerium-iban-diag",
                    "SEPA IBAN (MOD-97) & Exact EUR Cents",
                    format!("{val_sub} · EURe {MONERIUM_EURE_GNOSIS_V2_HEX}"),
                    iban_ok.is_ok(),
                    b_ord,
                    cx,
                ),
                inp_row,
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
        let break_mode = self.break_ui_mode(cx);
        let bal_str = match break_mode {
            BreakUiMode::WorstCase => "999,999.00 wxHOPR · 9,999.00 xDAI · 999,999 PIX",
            BreakUiMode::One => "1.00 wxHOPR · 1.00 xDAI · 1 PIX",
            _ => "0 wxHOPR · 0 xDAI · 0 PIX (daemon offline)",
        };
        let (dest, connected) = (st.gnosis_selected_dest.clone(), st.gnosis_connected);
        let connect_disabled = !connected
            && (!p.network_allowed
                || sess.locked
                || !st.gnosis_binaries_verified
                || dest.is_empty());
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
                        s.set_status("Gnosis VPN HOPR tunnel disconnected cleanly.");
                    });
                } else {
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
                    this.stage_rail_clear_sign(spec, None, cx);
                }
            }),
        );
        let exit_ctrl: AnyElement = if !PrivateFundsUiState::is_synthetic_preview_mode(break_mode) {
            quiet_value(
                pick(
                    st.gnosis_selected_dest.is_empty(),
                    "Daemon offline",
                    &st.gnosis_selected_dest,
                ),
                cx,
            )
            .into_any_element()
        } else {
            let cur_dest = match st.gnosis_selected_dest.as_str() {
                "de-frankfurt-hopr-02" => "de-frankfurt-hopr-02",
                "jp-tokyo-hopr-03" => "jp-tokyo-hopr-03",
                _ => "ch-zurich-hopr-01",
            };
            choice_bar(
                "gnosis-dest",
                cur_dest,
                &[
                    ("ch-zurich-hopr-01", "Zurich, CH"),
                    ("de-frankfurt-hopr-02", "Frankfurt, DE"),
                    ("jp-tokyo-hopr-03", "Tokyo, JP"),
                ],
                &self.window_id,
                |s, d| {
                    s.gnosis_selected_dest = d.into();
                    s.invalidate_clear_sign("HOPR exit destination changed — re-stage review.");
                },
                cx,
            )
            .into_any_element()
        };
        let exit_sub = if st.gnosis_selected_dest.is_empty() {
            "No HOPR exit destinations discovered (gnosis_vpn-ctl daemon offline).".into()
        } else {
            format!("Active exit node: {}", st.gnosis_selected_dest)
        };
        grouped_rows(
            "gnosis-tor-vs-hopr",
            [
                self.rail_runtime_status_row(st, PrivateFundsRailId::GnosisVpn, cx),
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
                pf_row(
                    "SHA-256 Pinned Binaries (gnosis_vpn-{ctl,root,worker})",
                    "Requires verified SHA-256 binary pins on disk before live connect.",
                    btn(
                        "gnosis-verify-bins",
                        pick(
                            st.gnosis_binaries_verified,
                            "SHA-256 Pins Verified",
                            "Verify SHA-256 Pins",
                        ),
                        Btn::Ghost,
                        false,
                        cx.listener(|this, _, _, cx| {
                            let data_dir = this.service.data_dir();
                            this.pf_update(cx, |s| s.check_gnosis_binaries_on_disk(&data_dir));
                        }),
                    ),
                    cx,
                ),
                selectable_row(
                    "gnosis-exit-readout",
                    "Exit Destination Picker (HOPR Mixnet)",
                    exit_sub,
                    !st.gnosis_selected_dest.is_empty(),
                    exit_ctrl,
                    cx,
                ),
                kv_sub(
                    "Safe / wxHOPR / PIX / xDAI Balances (Exact Wei)",
                    "Gnosis Chain (100) · exact integer wei units",
                    mask_if_shielded(bal_str, st.privacy_shield_hidden),
                    cx,
                ),
                pf_row(
                    format!(
                        "HOPR Tunnel · Exit {}",
                        pick(
                            st.gnosis_selected_dest.is_empty(),
                            "none",
                            &st.gnosis_selected_dest
                        )
                    ),
                    "Connect binds ApprovalBindingV3; disconnect always allowed.",
                    b_tunnel,
                    cx,
                ),
            ],
            cx,
        )
    }

    fn render_safe_zodiac_group(
        &self,
        st: &PrivateFundsUiState,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let amt_micro = parse_positive_micro_usd(&st.amount_draft);
        let req_micro = amt_micro.as_ref().copied().unwrap_or(0);
        let pol = evaluate_safe_zodiac_policy(
            SAFE_MULTISEND_CALL_ONLY_V141_HEX,
            1,
            req_micro,
            st.safe_zodiac_cap_micro_usd,
        );
        let safe_res = parse_nonzero_evm_addr(&st.safe_address_draft);
        let eoa_res = parse_nonzero_evm_addr(&st.recipient_draft);
        let use_safe = st.safe_use_mode;
        let inp_el = self.inputs_or_edit(
            st,
            "signer-edit-safe-addr",
            if st.safe_address_draft.trim().is_empty() {
                "Enter Safe Address & USD Amount…".into()
            } else {
                format!(
                    "Safe: {} · Edit…",
                    middle_truncate(&st.safe_address_draft, 16)
                )
            },
            |inp| {
                wrap_bar()
                    .flex_1()
                    .child(if use_safe {
                        inp_flex("signer-safe-addr-input", 160., &inp.safe_addr)
                    } else {
                        inp_flex("signer-eoa-target-input", 160., &inp.recipient)
                    })
                    .child(inp_flex("signer-amount-input", 116., &inp.amount))
                    .into_any_element()
            },
            cx,
        );
        let addr_status = if use_safe {
            if st.safe_address_draft.trim().is_empty() {
                "Safe 0x required"
            } else {
                pick(safe_res.is_ok(), "Valid EIP-55", "Invalid 0x")
            }
        } else if st.recipient_draft.trim().is_empty() {
            "Target 0x required"
        } else {
            pick(eoa_res.is_ok(), "Valid EIP-55", "Invalid 0x")
        };
        let zero = "0x0000000000000000000000000000000000000000";
        let amt_label = amt_micro
            .as_ref()
            .map(|m| {
                format!(
                    "{} ({})",
                    format_usd_micros(*m),
                    pick(use_safe, "Zodiac Dry-Run", "EOA Dry-Run")
                )
            })
            .unwrap_or_default();
        let target_addr = if use_safe {
            SAFE_MULTISEND_CALL_ONLY_V141_HEX.to_owned()
        } else {
            eoa_res.clone().unwrap_or_default()
        };
        let mut safe_spec = RailClearSignSpec::simple(
            PrivateFundsRailId::NativeSignerDefi,
            pick(use_safe, "safe.v141.execTransaction", "evm.eoa.call"),
            pick(
                use_safe,
                "Gnosis Safe v1.4.1 MultiSendCallOnly Batch",
                "Direct EOA Clear-Sign Preview",
            ),
            (1, true),
            target_addr,
            amt_label,
            "Pinned MultiSendCallOnly verified against Zodiac cap; live nonce queried over Tor.",
        );
        safe_spec.production_opted_in = true;
        safe_spec.token = Some(("USDC".into(), 6));
        safe_spec.requested_micro_usd = amt_micro.as_ref().copied().ok();
        safe_spec.safe_tx = use_safe
            .then(|| {
                safe_res.as_ref().ok().map(|safe_addr| SafeTxInputCore {
                    chain_id: 1,
                    safe_address: safe_addr.clone(),
                    to: SAFE_MULTISEND_CALL_ONLY_V141_HEX.into(),
                    value_wei: "0".into(),
                    data_hex: "0x".into(),
                    operation: 1,
                    safe_tx_gas: "0".into(),
                    base_gas: "0".into(),
                    gas_price: "0".into(),
                    gas_token: zero.into(),
                    refund_receiver: zero.into(),
                    nonce: 0,
                })
            })
            .flatten();
        let can_stage = p.network_allowed
            && amt_micro.is_ok()
            && if use_safe {
                safe_res.is_ok()
            } else {
                eoa_res.is_ok()
            };
        let cap_sub = if st.amount_draft.trim().is_empty() {
            "Enter USD amount to evaluate against Zodiac Roles daily spend cap.".into()
        } else if let Err(ref e) = amt_micro {
            format!("Invalid amount: {e}")
        } else {
            pol.reason
        };
        let mut safe_rows = vec![
            selectable_row(
                "signer-multisend-addr",
                "Gnosis Safe v1.4.1 MultiSendCallOnly (inner DELEGATECALL blocked)",
                SAFE_MULTISEND_CALL_ONLY_V141_HEX,
                true,
                quiet_value(
                    pick(
                        amt_micro.is_err(),
                        "Enter Amount",
                        pick(pol.allowed_within_policy, "Policy OK", "Escalation"),
                    ),
                    cx,
                ),
                cx,
            ),
            input_strip(btn_pair(inp_el, quiet_value(addr_status, cx))),
            selectable_row(
                "signer-zodiac-cap-diag",
                "Zodiac Roles Daily Spend Cap",
                cap_sub,
                false,
                quiet_value(format_usd_micros(st.safe_zodiac_cap_micro_usd), cx),
                cx,
            ),
            pf_row(
                "Safe execTransaction Clear-Sign",
                "Local EIP-712 domainSeparator, structHash, safeTxHash (dry-run nonce 0).",
                btn_pair(
                    self.sbtn(
                        "signer-toggle-safe-mode",
                        pick(st.safe_use_mode, "Safe Mode: ON", "EOA Mode"),
                        false,
                        false,
                        |s| {
                            s.safe_use_mode = !s.safe_use_mode;
                            s.invalidate_clear_sign("Signer mode changed — re-stage review.");
                        },
                        cx,
                    ),
                    self.cs_btn(
                        "signer-preview-safe-exec",
                        pick(use_safe, "Review Safe Batch…", "Review EOA Call…"),
                        (true, !can_stage),
                        safe_spec,
                        None,
                        cx,
                    ),
                ),
                cx,
            ),
        ];
        if let Some(ref plan) = st.clear_sign_plan {
            let mut digest_lines = vec![format!("JCS SHA-256: {}", plan.plan_jcs_sha256)];
            if let Some(ref sh) = plan.safe_hashes {
                digest_lines.push(format!("safeTxHash: {}", sh.safe_tx_hash_hex));
            }
            safe_rows.push(selectable_row(
                "signer-staged-digest-readout",
                format!("Staged Clear-Sign Digest (Rev {})", plan.revision),
                digest_lines.join("\n"),
                true,
                quiet_value(format!("Chain {}", plan.chain_id), cx),
                cx,
            ));
        }
        grouped_rows("signer-safe-v141-group", safe_rows, cx)
    }

    fn panel_native_signer(
        &self,
        st: &PrivateFundsUiState,
        p: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let body: AnyElement = match st.signer_sub_tab {
            NativeSignerSubTab::Allowances => {
                let n = allowances_for_mode(&st.allowances, self.break_ui_mode(cx)).len();
                grouped_rows(
                    "signer-allowances-summary",
                    [
                        self.rail_runtime_status_row(st, PrivateFundsRailId::NativeSignerDefi, cx),
                        self.srow(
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
                            |s| {
                                s.active_modal = ActivePrivateModal::AllowanceManager;
                                s.pending_modal_focus = true;
                            },
                            cx,
                        ),
                    ],
                    cx,
                )
                .into_any_element()
            }
            NativeSignerSubTab::SafeZodiac => {
                self.render_safe_zodiac_group(st, p, cx).into_any_element()
            }
            NativeSignerSubTab::LocalDeFi => {
                let lbl = st.defi_module.label();
                let target_res = parse_nonzero_evm_addr(&st.recipient_draft);
                let amt_res = parse_positive_decimal_units(&st.amount_draft, 6);
                let can_stage = p.network_allowed && target_res.is_ok() && amt_res.is_ok();
                let mut defi_spec = RailClearSignSpec::simple(
                    PrivateFundsRailId::NativeSignerDefi,
                    "defi.local.plan",
                    format!("Local DeFi · {lbl}"),
                    (1, true),
                    target_res.as_deref().unwrap_or(""),
                    amt_res
                        .as_ref()
                        .map(|u| format!("{} ({lbl})", format_exact_decimal(*u, 6, true)))
                        .unwrap_or_default(),
                    "Zero webview; decoded locally with ERC-7730.",
                );
                defi_spec.production_opted_in = true;
                let inp_row = self.two_input_strip(
                    st,
                    ("signer-defi-edit", "Enter Target Contract & Amount…"),
                    ("signer-defi-target", 160., |i| &i.recipient),
                    ("signer-defi-amount", 116., |i| &i.amount),
                    cx,
                );
                let defi_sub =
                    if st.recipient_draft.trim().is_empty() && st.amount_draft.trim().is_empty() {
                        st.defi_module.description().to_owned()
                    } else if let Err(ref e) = target_res {
                        format!("Target invalid: {e}")
                    } else if let Err(ref e) = amt_res {
                        format!("Amount invalid: {e}")
                    } else if let Ok(ref addr) = target_res {
                        format!("{addr} · {}", st.defi_module.description())
                    } else {
                        st.defi_module.description().to_owned()
                    };
                let opts = [
                    LocalDefiModule::LadderCowTwap,
                    LocalDefiModule::AllowanceTools,
                    LocalDefiModule::Morpho,
                    LocalDefiModule::Ens,
                ]
                .map(|m| (m, m.label()));
                let defi_action: AnyElement = if st.defi_module == LocalDefiModule::Ens {
                    let ens_busy = st.ens_resolve_gen.is_some();
                    btn(
                        "signer-defi-resolve-ens",
                        pick(ens_busy, "Resolving Tor…", "Resolve .eth Over Tor"),
                        Btn::Primary,
                        !p.network_allowed || ens_busy,
                        cx.listener(|this, _, _, cx| {
                            this.resolve_private_ens_over_tor(
                                PrivateFundsRailId::NativeSignerDefi,
                                cx,
                            );
                        }),
                    )
                    .into_any_element()
                } else {
                    self.cs_btn(
                        "signer-defi-plan",
                        "Review Clear-Sign Plan…",
                        (true, !can_stage),
                        defi_spec,
                        None,
                        cx,
                    )
                    .into_any_element()
                };
                let defi_diag = if st.defi_module == LocalDefiModule::Ens {
                    st.ens_last_result
                        .as_ref()
                        .map(|r| {
                            format!(
                                "{} → {} (isolated Tor · resolver {})",
                                r.name,
                                r.address.as_deref().unwrap_or("none"),
                                middle_truncate(&r.resolver, 14)
                            )
                        })
                        .unwrap_or_else(|| {
                            "Enter a .eth name in Target above to resolve strictly over Private Funds Tor."
                                .into()
                        })
                } else {
                    defi_sub
                };
                col()
                    .child(choice_bar(
                        "defi-mod",
                        st.defi_module,
                        &opts,
                        &self.window_id,
                        |s, m| {
                            s.defi_module = m;
                            s.invalidate_clear_sign("DeFi module changed — re-stage review.");
                        },
                        cx,
                    ))
                    .child(grouped_rows(
                        "signer-defi-card",
                        [
                            inp_row,
                            selectable_row(
                                "signer-defi-target-diag",
                                lbl,
                                defi_diag,
                                target_res.is_ok() || st.ens_last_result.is_some(),
                                defi_action,
                                cx,
                            ),
                        ],
                        cx,
                    ))
                    .into_any_element()
            }
            NativeSignerSubTab::HardwareClearSign => {
                let mut hw_rows = vec![
                    self.srow(
                        "USB HID Hardware Signer (Ledger & Trezor)",
                        "USB-only enforcement, Nano S EOL block, honest boundary.",
                        ("signer-open-hw-btn", "Inspect Hardware", true, false),
                        |s| {
                            s.active_modal = ActivePrivateModal::HardwareSigner;
                            s.pending_modal_focus = true;
                        },
                        cx,
                    ),
                    self.srow(
                        "ERC-7730 Clear-Sign Inspector",
                        "Inspect active decoded calldata, JCS digest, mutation lock.",
                        ("signer-open-cs-btn", "Open Inspector", false, false),
                        |s| {
                            s.active_modal = ActivePrivateModal::ClearSign;
                            s.pending_modal_focus = true;
                        },
                        cx,
                    ),
                ];
                if let Some(ref plan) = st.clear_sign_plan {
                    hw_rows.push(selectable_row(
                        "signer-hw-clearsign-digest",
                        format!("Active Clear-Sign JCS Digest (Rev {})", plan.revision),
                        format!(
                            "Target: {}\nJCS SHA-256: {}",
                            plan.target_display, plan.plan_jcs_sha256
                        ),
                        true,
                        quiet_value(plan.amount_display.clone(), cx),
                        cx,
                    ));
                }
                let live_outcomes = self.service.list_clear_sign_outcomes();
                if let Some(last_live) = live_outcomes.first() {
                    let tx_note = last_live
                        .tx_hash
                        .as_deref()
                        .map(|h| format!(" · {}", middle_truncate(h, 14)))
                        .unwrap_or_default();
                    hw_rows.push(selectable_row(
                        "signer-last-live-outcome",
                        format!("Latest Live Outcome · {}", last_live.headline),
                        format!("{:?} · {}{tx_note}", last_live.outcome, last_live.detail),
                        true,
                        quiet_value(last_live.amount_display.clone(), cx),
                        cx,
                    ));
                }
                if let Some(last) = st.dry_run_records.first() {
                    hw_rows.push(selectable_row(
                        "signer-last-dryrun-receipt",
                        format!("Latest Dry-Run Receipt · {}", last.headline),
                        format!("{} · {}", last.id, last.detail),
                        true,
                        quiet_value(last.amount_display.clone(), cx),
                        cx,
                    ));
                }
                grouped_rows("signer-hw-cs-links", hw_rows, cx).into_any_element()
            }
        };
        col()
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
