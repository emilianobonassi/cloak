//! Shared cross-rail overlays rendered ONCE inside `PrivateRailShell`:
//! ERC-7730 Clear-Sign, USB HID Hardware Signer, Allowance Manager (4-state), Privacy Audit.

use std::sync::Arc;

use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    AllowanceBadgeState, HARDWARE_SIGNER_BOUNDARY_NOTICE, PrivateClearSignPlan,
    PrivateFundsPostureDecision, PrivateFundsRailId, evaluate_safe_zodiac_policy,
};
#[cfg(any(test, feature = "fixture-pilot"))]
use cloak_ui_kit::act_btn;
use cloak_ui_kit::{
    Btn, NoticeTone, action_group, banner, btn, col, end_truncate, grouped_rows, human_plural,
    kv_sub, labeled_checkbox, list_or_notice, middle_truncate, modal_frame, pick, section_kv,
    section_sub, status_pill, virtual_list_frame, vlist_row, wrap_bar,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wallet_clear_sign_core::parse_eip55_or_hex_address;

use crate::workspace::WorkspaceWindow;

use super::RailClearSignSpec;
use super::models::{allowances_for_mode, hardware_devices_for_mode, privacy_audit_rows};
use super::rail_panels::ppv2_chain_meta;
use super::shell::pf_row;
use super::state::{
    ActivePrivateModal, AllowanceItem, LocalDryRunRecord, MoneriumEnvChoice, PrivateFundsUiState,
    StagedConfirmEffect, ensure_window_inputs, parse_nonzero_evm_addr,
};

struct ClearSignGuard {
    posture: PrivateFundsPostureDecision,
    posture_blocked: bool,
    stale: bool,
    zama_revoked: bool,
}

fn eval_clear_sign_guard(
    svc: &cloak_desktop_service::DesktopService,
    st: &PrivateFundsUiState,
    plan: &PrivateClearSignPlan,
    live_gen: u64,
    live_epoch: u64,
) -> ClearSignGuard {
    let posture =
        svc.evaluate_rail_posture(plan.rail, plan.is_mainnet, st.monerium_prod_opted_in, true);
    let zama_revoked = plan.rail == PrivateFundsRailId::Zama && st.zama_wrapper_revoked;
    let posture_blocked = zama_revoked
        || if plan.rail == PrivateFundsRailId::PqaiEthereum {
            posture.requires_hard_teardown
        } else {
            !posture.network_allowed || !posture.writes_allowed
        };
    let env_drifted = (plan.rail == PrivateFundsRailId::Monerium
        && ((st.monerium_env == MoneriumEnvChoice::Production) != plan.is_mainnet))
        || (plan.rail == PrivateFundsRailId::PrivacyPoolsV2
            && ppv2_chain_meta(st.ppv2_chain).0 != plan.chain_id);
    let stale = st.clear_sign_mutated_banner.is_some()
        || plan.revision != st.clear_sign_revision
        || plan.service_generation != live_gen
        || plan.policy_epoch != live_epoch
        || env_drifted;
    ClearSignGuard {
        posture,
        posture_blocked,
        stale,
        zama_revoked,
    }
}

impl WorkspaceWindow {
    pub(super) fn render_active_private_modal(
        &self,
        st: &PrivateFundsUiState,
        tor_available: bool,
        offline_or_local: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match st.active_modal {
            ActivePrivateModal::None => None,
            ActivePrivateModal::ClearSign => Some(
                self.render_clear_sign_modal(st, offline_or_local, cx)
                    .into_any_element(),
            ),
            ActivePrivateModal::HardwareSigner => {
                Some(self.render_hardware_signer_modal(st, cx).into_any_element())
            }
            ActivePrivateModal::AllowanceManager => Some(
                self.render_allowance_manager_modal(st, offline_or_local, cx)
                    .into_any_element(),
            ),
            ActivePrivateModal::PrivacyAudit => Some(
                self.render_privacy_audit_modal(tor_available, offline_or_local, cx)
                    .into_any_element(),
            ),
        }
    }

    fn modal_chrome(
        &self,
        id: &'static str,
        title: &'static str,
        subtitle: &'static str,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        modal_frame(
            id,
            title,
            Some(subtitle.into()),
            format!("{id}-close"),
            cx.listener(|this, _, _, cx| {
                this.pf_update(cx, |s| s.active_modal = ActivePrivateModal::None);
            }),
            cx,
        )
        .child(body)
    }

    fn render_clear_sign_modal(
        &self,
        st: &PrivateFundsUiState,
        offline_or_local: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let body: AnyElement = match st.clear_sign_plan.as_ref() {
            None => banner(
                NoticeTone::Neutral,
                "No ERC-7730 clear-sign plan staged",
                "Stage a transfer, revoke, Safe batch, HOPR connect, or Monerium order.",
                cx,
            )
            .into_any_element(),
            Some(plan) => {
                let all_acks = plan
                    .required_acks
                    .iter()
                    .all(|(id, _)| st.clear_sign_acks.contains(id));
                let g = eval_clear_sign_guard(
                    &self.service,
                    st,
                    plan,
                    st.last_service_generation,
                    st.last_policy_epoch,
                );
                let mut rows = vec![
                    kv_sub(
                        "Rail & Chain",
                        format!("Rev {} · Policy epoch {}", plan.revision, plan.policy_epoch),
                        format!("{} · Chain {}", plan.rail.spec().short_label, plan.chain_id),
                        cx,
                    ),
                    kv_sub(
                        "Exact Amount",
                        "Exact integer / U256 units (zero float rounding)",
                        plan.amount_display.clone(),
                        cx,
                    ),
                    kv_sub(
                        "Target / Counterparty",
                        middle_truncate(&plan.target_display, 34),
                        middle_truncate(&plan.target_display, 18),
                        cx,
                    ),
                    kv_sub(
                        "RFC 8785 JCS Digest",
                        middle_truncate(&plan.plan_jcs_sha256, 34),
                        middle_truncate(&plan.plan_jcs_sha256, 18),
                        cx,
                    ),
                ];
                if let Some(ref dec) = plan.decoded_call {
                    rows.push(kv_sub(
                        format!("ERC-7730 Decode · {}", dec.protocol),
                        dec.summary.clone(),
                        pick(dec.blind_calldata_warning, "Blind calldata", &dec.action),
                        cx,
                    ));
                }
                if let Some(ref sh) = plan.safe_hashes {
                    let pol = evaluate_safe_zodiac_policy(
                        &plan.target_display,
                        plan.safe_operation.unwrap_or(0),
                        plan.requested_micro_usd.unwrap_or(0),
                        st.safe_zodiac_cap_micro_usd,
                    );
                    rows.push(kv_sub(
                        "Safe v1.4.1 EIP-712 Hash",
                        pol.reason,
                        middle_truncate(&sh.safe_tx_hash_hex, 20),
                        cx,
                    ));
                }
                let can_confirm = all_acks
                    && !g.stale
                    && !offline_or_local
                    && !g.posture_blocked
                    && !st.clear_sign_dry_run_confirmed;
                let confirm_btn = btn(
                    "pf-cs-confirm-plan",
                    pick(
                        st.clear_sign_dry_run_confirmed,
                        "Dry-Run Recorded",
                        "Verify Plan & Record Dry-Run",
                    ),
                    Btn::Primary,
                    !can_confirm,
                    cx.listener(|this, _, _, cx| this.confirm_staged_clear_sign(cx)),
                )
                .small();
                let mut actions = wrap_bar();
                #[cfg(any(test, feature = "fixture-pilot"))]
                if self.service.is_fixture_mode() {
                    actions = actions.justify_between().child(act_btn(
                        "pf-cs-sim-mutation",
                        "Simulate Revision Mutation",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.pf_update(cx, |s| {
                                s.clear_sign_revision = s.clear_sign_revision.saturating_add(1);
                                let rev = s.clear_sign_revision;
                                s.invalidate_clear_sign(&format!(
                                    "Mutated to rev {rev}; all checkboxes cleared."
                                ));
                            });
                        }),
                    ));
                } else {
                    actions = actions.justify_end();
                }
                #[cfg(not(any(test, feature = "fixture-pilot")))]
                {
                    actions = actions.justify_end();
                }
                actions = actions.child(confirm_btn);
                col()
                    .when_some(st.clear_sign_mutated_banner.clone(), |el, msg| {
                        el.child(banner(NoticeTone::ErrorRed, "Plan mutated — acks cleared", msg, cx))
                    })
                    .when(g.posture_blocked && !g.stale, |el| {
                        let (head, det) = if g.zama_revoked {
                            (
                                "Zama wrapper revoked — action blocked".to_owned(),
                                "Revoked wrapper contracts are blocked even with a staged plan."
                                    .to_owned(),
                            )
                        } else {
                            (g.posture.headline.clone(), g.posture.detail.clone())
                        };
                        el.child(banner(NoticeTone::SecurityOrange, head, det, cx))
                    })
                    .when(plan.is_mainnet, |el| {
                        el.child(banner(
                            NoticeTone::SecurityOrange,
                            "Mainnet live funds guard",
                            "Explicit opt-in required per tx; pressing Enter never confirms.",
                            cx,
                        ))
                    })
                    .child(grouped_rows("clear-sign-fields-group", rows, cx))
                    .child(banner(
                        NoticeTone::Neutral,
                        "Privacy & Execution Boundary",
                        format!("{} {}", plan.disclosure_note, plan.honest_execution_boundary),
                        cx,
                    ))
                    .child(v_flex().gap_1p5().children(plan.required_acks.iter().map(|(id, lbl)| {
                        let aid = id.clone();
                        labeled_checkbox(
                            format!("pf-cs-ack-{id}"),
                            lbl.clone(),
                            st.clear_sign_acks.contains(id),
                            g.stale || g.posture_blocked || st.clear_sign_dry_run_confirmed,
                            cx.listener(move |this, checked, _, cx| {
                                let (id_c, c) = (aid.clone(), *checked);
                                this.pf_update(cx, |s| {
                                    if c {
                                        s.clear_sign_acks.insert(id_c);
                                    } else {
                                        s.clear_sign_acks.remove(&id_c);
                                    }
                                });
                            }),
                        )
                    })))
                    .when(st.clear_sign_dry_run_confirmed, |el| {
                        el.child(banner(
                            NoticeTone::InfoBlue,
                            "Dry-run review recorded (not broadcast)",
                            "ApprovalBindingV3 verified locally; attach verified custody sidecar to execute.",
                            cx,
                        ))
                    })
                    .child(actions)
                    .into_any_element()
            }
        };
        self.modal_chrome(
            "private-clear-sign-modal",
            "ERC-7730 Clear-Sign Review",
            "Local calldata decoder, Safe v1.4.1 EIP-712 verifier, and ApprovalBindingV3 digest.",
            body,
            cx,
        )
    }

    fn confirm_staged_clear_sign(&mut self, cx: &mut Context<Self>) {
        let svc = self.service.clone();
        let snap = match svc.snapshot() {
            Ok(s) => s,
            Err(err) => {
                self.pf_update(cx, |s| {
                    s.set_error(format!("Cannot verify live session posture: {err}"));
                });
                return;
            }
        };
        self.pf_update(cx, |s| {
            let Some(p) = s.clear_sign_plan.clone() else {
                return;
            };
            let all_acks = p
                .required_acks
                .iter()
                .all(|(id, _)| s.clear_sign_acks.contains(id));
            if s.clear_sign_dry_run_confirmed || s.clear_sign_mutated_banner.is_some() || !all_acks
            {
                return;
            }
            let g = eval_clear_sign_guard(&svc, s, &p, snap.service_generation, snap.policy_epoch);
            let drifted = snap.locked
                || snap.offline_session_enforced
                || snap.security_profile == SecurityProfile::LocalOnly
                || g.stale
                || g.posture_blocked;
            if drifted {
                s.clear_sign_acks.clear();
                s.clear_sign_dry_run_confirmed = false;
                s.staged_effect = None;
                s.clear_sign_mutated_banner = Some(if g.zama_revoked {
                    "Zama wrapper revoked before confirm; acknowledgments cleared.".into()
                } else if g.posture_blocked {
                    g.posture.detail
                } else {
                    "Session, revision, environment, or policy changed before confirm; acks cleared."
                        .into()
                });
                return;
            }
            if let Some((rev, eff)) = s.staged_effect.clone()
                && rev == p.revision
            {
                let StagedConfirmEffect::MoneriumOrder {
                    idem,
                    cents,
                    is_prod,
                } = eff;
                if let Err(err) = s.monerium_ledger_for(is_prod).check_would_fit(&idem, cents) {
                    s.set_error(err);
                    return;
                }
                s.staged_effect = None;
            }
            s.dry_run_records.insert(
                0,
                LocalDryRunRecord {
                    id: format!("dryrun-r{}-{}", p.revision, s.dry_run_records.len()),
                    rail: p.rail,
                    headline: p.headline.clone(),
                    detail: format!(
                        "JCS {} · Chain {} · Not broadcast",
                        middle_truncate(&p.plan_jcs_sha256, 18),
                        p.chain_id
                    ),
                    amount_display: p.amount_display.clone(),
                },
            );
            s.dry_run_records.truncate(64);
            s.clear_sign_dry_run_confirmed = true;
            s.set_status("Clear-Sign dry-run recorded (not broadcast).");
        });
    }

    fn render_hardware_signer_modal(
        &self,
        st: &PrivateFundsUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let devices = hardware_devices_for_mode(st.break_ui_mode);
        let dev_rows: Vec<AnyElement> = if devices.is_empty() {
            vec![kv_sub(
                "No USB HID hardware device detected",
                "Connect Ledger or Trezor via USB cable (wireless bridges refused).",
                "USB only",
                cx,
            )]
        } else {
            devices
                .iter()
                .map(|d| {
                    let badge = if !d.allowed {
                        "Blocked"
                    } else {
                        pick(d.verified, "USB Verified", "Manual verify")
                    };
                    div()
                        .id(format!("hw-dev-{}", d.id))
                        .child(kv_sub(
                            format!("{} · {}", d.model, d.transport),
                            format!("{} — {}", d.firmware, d.note),
                            badge,
                            cx,
                        ))
                        .into_any_element()
                })
                .collect()
        };
        let body = col()
            .child(banner(
                NoticeTone::SecurityOrange,
                "Honest Hardware Protocol Boundary",
                HARDWARE_SIGNER_BOUNDARY_NOTICE,
                cx,
            ))
            .child(action_group(
                "private-hw-devices-group",
                format!(
                    "Detected Devices ({})",
                    human_plural(devices.len(), "device", "devices")
                ),
                None,
                dev_rows,
                cx,
            ))
            .child(section_kv(
                "private-hw-min-fw",
                "Minimum Firmware Policy",
                None,
                [
                    (
                        "Ledger Nano S",
                        "End-of-life hardware blocked from derivation & clear-sign",
                        "Blocked (EOL)",
                    ),
                    (
                        "Ledger Nano S Plus / X / Stax / Flex",
                        "USB cable only · Ethereum App >= 1.11.0",
                        "USB HID",
                    ),
                    (
                        "Trezor One / T / Safe 3 / Safe 5",
                        "USB HID messages 452/464 vector-verified",
                        "USB HID",
                    ),
                ],
                cx,
            ))
            .into_any_element();

        self.modal_chrome(
            "private-hardware-modal",
            "USB HID Hardware Signer (Ledger & Trezor)",
            "Direct USB cable only; wireless bridges and EOL Nano S are blocked.",
            body,
            cx,
        )
    }

    fn render_allowance_manager_modal(
        &self,
        st: &PrivateFundsUiState,
        offline_or_local: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let items = allowances_for_mode(&st.allowances, st.break_ui_mode);
        let total = items.len();
        let rows = Arc::new(items);
        let weak_self = cx.weak_entity();
        let list_el = list_or_notice(
            total == 0,
            "No ERC-20 spending approvals loaded",
            "Attach a verified Tor RPC scanner to inspect live token approvals.",
            cx,
            |cx| {
                virtual_list_frame(
                    "private-modal-allowance-frame",
                    264.0,
                    uniform_list(
                        "private-modal-allowance-list",
                        total,
                        move |range, _, cx| {
                            range
                                .map(|idx| {
                                    let item = &rows[idx];
                                    let tone = match item.state {
                                        AllowanceBadgeState::UnlimitedRisk => NoticeTone::ErrorRed,
                                        AllowanceBadgeState::BoundedActive => NoticeTone::InfoBlue,
                                        AllowanceBadgeState::RevokePending => {
                                            NoticeTone::SecurityOrange
                                        }
                                        AllowanceBadgeState::RevokedVerified => {
                                            NoticeTone::LiveGreen
                                        }
                                    };
                                    let can_rev = !offline_or_local
                                        && !matches!(
                                            item.state,
                                            AllowanceBadgeState::RevokedVerified
                                                | AllowanceBadgeState::RevokePending
                                        );
                                    let (it, weak) = (item.clone(), weak_self.clone());
                                    let right = h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            status_pill(item.state.label(), tone, cx)
                                                .id(format!("modal-allow-badge-{idx}")),
                                        )
                                        .child(btn(
                                            format!("modal-allow-revoke-{idx}"),
                                            "Revoke…",
                                            Btn::Primary,
                                            !can_rev,
                                            move |_, window, cx| {
                                                let item_c = it.clone();
                                                let _ = weak.update(cx, |this, cx| {
                                                    this.stage_allowance_revoke(
                                                        &item_c, window, cx,
                                                    );
                                                });
                                            },
                                        ));
                                    vlist_row(
                                        format!("modal-allow-{idx}"),
                                        66.0,
                                        cx.theme().border,
                                        end_truncate(&item.spender_label, 32),
                                        Some(
                                            format!(
                                                "{} · {}",
                                                middle_truncate(&item.amount_display, 26),
                                                middle_truncate(&item.spender_address, 12)
                                            )
                                            .into(),
                                        ),
                                        right,
                                        cx,
                                    )
                                })
                                .collect()
                        },
                    )
                    .track_scroll(&st.modal_allowance_scroll)
                    .size_full(),
                    cx,
                )
            },
        );

        let body = col()
            .child(section_sub(
                format!("Token Allowances ({})", human_plural(total, "approval", "approvals")),
                "Honest 4-state: Unlimited, Active · Bounded, Revoke pending, Revoked · Verified 0.",
                cx,
            ))
            .child(list_el)
            .into_any_element();

        self.modal_chrome(
            "private-allowance-modal",
            "Allowance Manager & Clear-Signed Revoke",
            "Virtualized over Tor — revokes encode exact approve(spender, 0) calldata.",
            body,
            cx,
        )
    }

    fn render_privacy_audit_modal(
        &self,
        tor_available: bool,
        offline_or_local: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows = privacy_audit_rows(tor_available, offline_or_local)
            .into_iter()
            .map(|r| {
                div()
                    .id(format!("audit-row-{}", r.id))
                    .child(pf_row(
                        r.label,
                        r.detail,
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(rgb(r.tone.border_hex(cx.theme().is_dark())))
                            .child(r.status),
                        cx,
                    ))
                    .into_any_element()
            });
        let body = col()
            .child(grouped_rows("private-audit-checklist", rows, cx))
            .child(banner(
                NoticeTone::Neutral,
                "5-Layer Cryptographic Boundary",
                "Account auth (EIP-191/712) · Proofs (BN254/PQ SNARK) · ML-KEM-768/AES-GCM · 0600 Backups · Tor.",
                cx,
            ))
            .into_any_element();

        self.modal_chrome(
            "private-audit-modal",
            "Live Privacy Self-Audit",
            "Local verification of vault encryption, pinned artifacts, Tor isolation, and EOA separation.",
            body,
            cx,
        )
    }

    pub(super) fn stage_allowance_revoke(
        &mut self,
        item: &AllowanceItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let win_id = self.window_id.clone();
        ensure_window_inputs(window, cx, &win_id);
        let Ok(sp_bytes) = parse_eip55_or_hex_address(&item.spender_address) else {
            self.pf_update(cx, |s| {
                s.set_error("Invalid spender address for allowance revoke.");
            });
            return;
        };
        if sp_bytes == [0u8; 20] {
            self.pf_update(cx, |s| s.set_error("Zero spender address is blocked."));
            return;
        }
        let Ok(token_addr) = parse_nonzero_evm_addr(&item.token_address) else {
            self.pf_update(cx, |s| {
                s.set_error("Invalid or zero token address for allowance revoke.");
            });
            return;
        };
        let sp: String = sp_bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut spec = RailClearSignSpec::simple(
            PrivateFundsRailId::NativeSignerDefi,
            "evm.allowance.revoke",
            format!(
                "Revoke {} allowance for {}",
                item.token_symbol, item.spender_label
            ),
            (1, true),
            token_addr,
            format!("0 {} (Revoke)", item.token_symbol),
            "Sets ERC-20 allowance strictly to 0 over Tor.",
        );
        spec.production_opted_in = true;
        spec.calldata_hex = format!("0x095ea7b3{sp:0>64}{:0>64}", "0");
        spec.token = Some((item.token_symbol.clone(), item.token_decimals));
        spec.requested_micro_usd = Some(0);
        self.stage_rail_clear_sign(spec, None, cx);
    }
}
