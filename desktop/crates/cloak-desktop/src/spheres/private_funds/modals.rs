//! Shared cross-rail overlays rendered ONCE inside `PrivateRailShell`:
//! ERC-7730 Clear-Sign, USB HID Hardware Signer, Allowance Manager (4-state), Privacy Audit.

use std::sync::Arc;

use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    AllowanceBadgeState, HARDWARE_SIGNER_BOUNDARY_NOTICE, PrivateFundsRailId,
    evaluate_safe_zodiac_policy,
};
use cloak_ui_kit::{
    Btn, NoticeTone, act_btn, btn, col, end_truncate, grouped_rows, human_plural, kv_group, kv_sub,
    middle_truncate, modal_frame, notice_banner, pick, section_header, status_pill,
    virtual_list_frame, vlist_row,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::workspace::WorkspaceWindow;

use super::RailClearSignSpec;
use super::models::{allowances_for_mode, hardware_devices_for_mode, privacy_audit_rows};
use super::shell::pf_row;
use super::state::{
    ActivePrivateModal, AllowanceItem, LocalDryRunRecord, MoneriumEnvChoice, PrivateFundsUiState,
    StagedConfirmEffect, ensure_window_inputs,
};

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
            None => notice_banner(
                NoticeTone::Neutral,
                "No ERC-7730 clear-sign plan staged",
                Some(
                    "Stage a transfer, revoke, Safe batch, HOPR connect, or Monerium order.".into(),
                ),
                cx,
            )
            .into_any_element(),
            Some(plan) => {
                let all_acks = plan
                    .required_acks
                    .iter()
                    .all(|(id, _)| st.clear_sign_acks.contains(id));
                let stale = st.clear_sign_mutated_banner.is_some()
                    || plan.service_generation != st.last_service_generation
                    || plan.policy_epoch != st.last_policy_epoch;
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
                let can_confirm =
                    all_acks && !stale && !offline_or_local && !st.clear_sign_dry_run_confirmed;
                col()
                    .when_some(st.clear_sign_mutated_banner.clone(), |el, msg| {
                        el.child(notice_banner(
                            NoticeTone::ErrorRed,
                            "Plan mutated — acks cleared",
                            Some(msg.into()),
                            cx,
                        ))
                    })
                    .when(plan.is_mainnet, |el| {
                        el.child(notice_banner(
                            NoticeTone::SecurityOrange,
                            "Mainnet live funds guard",
                            Some(
                                "Explicit opt-in required per tx; pressing Enter never confirms."
                                    .into(),
                            ),
                            cx,
                        ))
                    })
                    .child(grouped_rows("clear-sign-fields-group", rows, cx))
                    .child(notice_banner(
                        NoticeTone::Neutral,
                        "Privacy & Execution Boundary",
                        Some(
                            format!("{} {}", plan.disclosure_note, plan.honest_execution_boundary)
                                .into(),
                        ),
                        cx,
                    ))
                    .child(
                        v_flex()
                            .gap_1p5()
                            .children(plan.required_acks.iter().map(|(id, lbl)| {
                                let aid = id.clone();
                                Checkbox::new(format!("pf-cs-ack-{id}"))
                                    .label(lbl.clone())
                                    .checked(st.clear_sign_acks.contains(id))
                                    .disabled(stale || st.clear_sign_dry_run_confirmed)
                                    .on_change(cx.listener(move |this, checked, _, cx| {
                                        let id_c = aid.clone();
                                        let c = *checked;
                                        this.pf_update(cx, |s| {
                                            if c {
                                                s.clear_sign_acks.insert(id_c);
                                            } else {
                                                s.clear_sign_acks.remove(&id_c);
                                            }
                                        });
                                    }))
                            })),
                    )
                    .when(st.clear_sign_dry_run_confirmed, |el| {
                        el.child(notice_banner(
                            NoticeTone::InfoBlue,
                            "Dry-run review recorded (not broadcast)",
                            Some(
                                "ApprovalBindingV3 verified locally; attach verified custody sidecar to execute."
                                    .into(),
                            ),
                            cx,
                        ))
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .flex_wrap()
                            .justify_between()
                            .child(act_btn(
                                "pf-cs-sim-mutation",
                                "Simulate Revision Mutation",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.pf_update(cx, |s| {
                                        s.clear_sign_revision =
                                            s.clear_sign_revision.saturating_add(1);
                                        let rev = s.clear_sign_revision;
                                        s.invalidate_clear_sign(&format!(
                                            "Mutated to rev {rev}; all checkboxes cleared."
                                        ));
                                    });
                                }),
                            ))
                            .child(
                                Button::new("pf-cs-confirm-plan")
                                    .small()
                                    .primary()
                                    .label(pick(
                                        st.clear_sign_dry_run_confirmed,
                                        "Dry-Run Recorded",
                                        "Verify Plan & Record Dry-Run",
                                    ))
                                    .disabled(!can_confirm)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_staged_clear_sign(cx);
                                    })),
                            ),
                    )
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
        let live = self.session.read(cx).clone();
        let svc = self.service.clone();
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
            let live_posture =
                svc.evaluate_rail_posture(p.rail, p.is_mainnet, s.monerium_prod_opted_in, true);
            let env_drifted = p.rail == PrivateFundsRailId::Monerium
                && ((s.monerium_env == MoneriumEnvChoice::Production) != p.is_mainnet);
            let posture_blocked = if p.rail == PrivateFundsRailId::PqaiEthereum {
                live_posture.requires_hard_teardown
            } else {
                !live_posture.network_allowed || !live_posture.writes_allowed
            };
            let drifted = live.locked
                || live.offline_session_enforced
                || live.security_profile == SecurityProfile::LocalOnly
                || live.service_generation != p.service_generation
                || live.policy_epoch != p.policy_epoch
                || env_drifted
                || posture_blocked;
            if drifted {
                s.clear_sign_acks.clear();
                s.clear_sign_dry_run_confirmed = false;
                s.staged_effect = None;
                s.clear_sign_mutated_banner = Some(if posture_blocked {
                    live_posture.detail
                } else {
                    "Session, environment, or policy changed before confirm; acks cleared.".into()
                });
                return;
            }
            if let Some((rev, eff)) = s.staged_effect.clone()
                && rev == p.revision
            {
                match eff {
                    StagedConfirmEffect::MoneriumOrder {
                        idem,
                        cents,
                        is_prod,
                        ..
                    } => {
                        if let Err(err) = s
                            .active_monerium_ledger_mut(is_prod)
                            .check_and_reserve(&idem, cents)
                        {
                            s.error_banner = Some(err);
                            return;
                        }
                    }
                    StagedConfirmEffect::AllowanceRevoke { allowance_id } => {
                        if let Some(item) = s.allowances.iter_mut().find(|a| a.id == allowance_id) {
                            item.state = AllowanceBadgeState::RevokePending;
                            item.amount_display =
                                format!("0 {} (revoke staged)", item.token_symbol);
                        }
                    }
                    StagedConfirmEffect::ZamaFinalizeUnwrap => {
                        s.zama_interrupted_reconcile_count = 0;
                        s.zama_unwrap_ready_to_finish = false;
                    }
                    StagedConfirmEffect::ZamaSetAclGrant { active } => {
                        s.zama_auditor_grant_active = active;
                    }
                    StagedConfirmEffect::GnosisConnect { dest, connect_gen } => {
                        s.gnosis_selected_dest = dest;
                        s.gnosis_connected = true;
                        s.gnosis_connecting_gen = Some(connect_gen);
                    }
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
            s.status_banner = Some("Clear-Sign dry-run recorded (not broadcast).".into());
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
            .child(notice_banner(
                NoticeTone::SecurityOrange,
                "Honest Hardware Protocol Boundary",
                Some(HARDWARE_SIGNER_BOUNDARY_NOTICE.into()),
                cx,
            ))
            .child(section_header(
                format!(
                    "Detected Devices ({})",
                    human_plural(devices.len(), "device", "devices")
                ),
                None,
                cx,
            ))
            .child(grouped_rows("private-hw-devices-group", dev_rows, cx))
            .child(section_header("Minimum Firmware Policy", None, cx))
            .child(kv_group(
                "private-hw-min-fw",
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
        let list_el: AnyElement = if total == 0 {
            notice_banner(
                NoticeTone::Neutral,
                "No ERC-20 spending approvals loaded",
                Some("Attach a verified Tor RPC scanner to inspect live token approvals.".into()),
                cx,
            )
            .into_any_element()
        } else {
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
                                    AllowanceBadgeState::RevokedVerified => NoticeTone::LiveGreen,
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
                                                this.stage_allowance_revoke(&item_c, window, cx);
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
            .into_any_element()
        };

        let body = col()
            .child(section_header(
                format!(
                    "Token Allowances ({})",
                    human_plural(total, "approval", "approvals")
                ),
                Some(
                    "Honest 4-state: Unlimited, Active · Bounded, Revoke pending, Revoked · Verified 0."
                        .into(),
                ),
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
            .child(notice_banner(
                NoticeTone::Neutral,
                "5-Layer Cryptographic Boundary",
                Some(
                    "Account auth (EIP-191/712) · Proofs (BN254/PQ SNARK) · ML-KEM-768/AES-GCM · 0600 Backups · Tor."
                        .into(),
                ),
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
        let sp = item
            .spender_address
            .trim()
            .trim_start_matches("0x")
            .to_ascii_lowercase();
        let mut spec = RailClearSignSpec::simple(
            PrivateFundsRailId::NativeSignerDefi,
            "evm.allowance.revoke",
            format!(
                "Revoke {} allowance for {}",
                item.token_symbol, item.spender_label
            ),
            (1, true),
            &item.token_address,
            format!("0 {} (Revoke)", item.token_symbol),
            "Sets ERC-20 allowance strictly to 0 over Tor.",
        );
        spec.production_opted_in = true;
        spec.calldata_hex = if sp.len() == 40 {
            format!("0x095ea7b3{sp:0>64}{:0>64}", "0")
        } else {
            "0x095ea7b3".into()
        };
        spec.token = Some((item.token_symbol.clone(), item.token_decimals));
        spec.requested_micro_usd = Some(0);
        self.stage_rail_clear_sign(
            spec,
            Some(StagedConfirmEffect::AllowanceRevoke {
                allowance_id: item.id.clone(),
            }),
            cx,
        );
    }
}
