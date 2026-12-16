//! Shared cross-rail overlays rendered ONCE inside `PrivateRailShell`:
//! ERC-7730 Clear-Sign, USB HID Hardware Signer, Allowance Manager (4-state), Privacy Audit.

use std::sync::Arc;

use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    AllowanceBadgeState, HARDWARE_SIGNER_BOUNDARY_NOTICE, PrivateClearSignRequest,
    PrivateFundsRailId, evaluate_safe_zodiac_policy,
};
use cloak_ui_kit::{
    NoticeTone, end_truncate, human_plural, middle_truncate, notice_banner, quiet_value,
    section_header, settings_row,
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

use super::models::{allowances_for_mode, hardware_devices_for_mode, privacy_audit_rows};
use super::shell::grouped_rows;
use super::state::{
    ActivePrivateModal, AllowanceItem, PrivateFundsUiState, ensure_window_inputs,
    update_window_state, with_window_state,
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
        let win_id = self.window_id.clone();
        v_flex()
            .id(id)
            .w_full()
            .min_w_0()
            .p_3()
            .gap_2p5()
            .rounded(px(10.))
            .bg(cx.theme().background)
            .border_1()
            .border_color(rgb(NoticeTone::InfoBlue.border_hex(cx.theme().is_dark())))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_start()
                    .justify_between()
                    .flex_wrap()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().text_sm().font_semibold().child(title))
                            .child(quiet_value(subtitle, cx)),
                    )
                    .child(
                        Button::new(format!("{id}-close"))
                            .xsmall()
                            .ghost()
                            .label("Done")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                update_window_state(cx, &win_id, |s| {
                                    s.active_modal = ActivePrivateModal::None;
                                });
                                cx.notify();
                            })),
                    ),
            )
            .child(body)
    }

    fn render_clear_sign_modal(
        &self,
        st: &PrivateFundsUiState,
        offline_or_local: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let win_id = self.window_id.clone();
        let body: AnyElement = match st.clear_sign_plan.as_ref() {
            None => notice_banner(
                NoticeTone::Neutral,
                "No ERC-7730 clear-sign plan staged",
                Some(
                    "Stage a transfer, revoke, Safe batch, or Monerium order from any rail.".into(),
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
                    settings_row(
                        "Rail & Chain",
                        Some(
                            format!("Rev {} · Policy epoch {}", plan.revision, plan.policy_epoch)
                                .into(),
                        ),
                        quiet_value(
                            format!("{} · Chain {}", plan.rail.spec().short_label, plan.chain_id),
                            cx,
                        ),
                        cx,
                    )
                    .into_any_element(),
                    settings_row(
                        "Exact Amount",
                        Some("Exact integer / U256 units (zero float rounding)".into()),
                        quiet_value(plan.amount_display.clone(), cx),
                        cx,
                    )
                    .into_any_element(),
                    settings_row(
                        "Target / Counterparty",
                        Some(plan.target_display.clone().into()),
                        quiet_value(middle_truncate(&plan.target_display, 18), cx),
                        cx,
                    )
                    .into_any_element(),
                    settings_row(
                        "RFC 8785 JCS Digest",
                        Some(plan.plan_jcs_sha256.clone().into()),
                        quiet_value(middle_truncate(&plan.plan_jcs_sha256, 20), cx),
                        cx,
                    )
                    .into_any_element(),
                ];
                if let Some(ref dec) = plan.decoded_call {
                    rows.push(
                        settings_row(
                            format!("ERC-7730 Decode · {}", dec.protocol),
                            Some(dec.summary.clone().into()),
                            quiet_value(
                                if dec.blind_calldata_warning {
                                    "Blind calldata"
                                } else {
                                    dec.action.as_str()
                                },
                                cx,
                            ),
                            cx,
                        )
                        .into_any_element(),
                    );
                }
                if let Some(ref sh) = plan.safe_hashes {
                    let pol = evaluate_safe_zodiac_policy(
                        &plan.target_display,
                        plan.safe_operation.unwrap_or(0),
                        25_000_000,
                        st.safe_zodiac_cap_micro_usd,
                    );
                    rows.push(
                        settings_row(
                            "Safe v1.4.1 EIP-712 Hash",
                            Some(pol.reason.into()),
                            quiet_value(middle_truncate(&sh.safe_tx_hash_hex, 20), cx),
                            cx,
                        )
                        .into_any_element(),
                    );
                }
                let wid_mut = win_id.clone();
                let wid_ok = win_id.clone();
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .when_some(st.clear_sign_mutated_banner.clone(), |el, msg| {
                        el.child(notice_banner(NoticeTone::ErrorRed, "Plan mutated — acks cleared", Some(msg.into()), cx))
                    })
                    .when(plan.is_mainnet, |el| {
                        el.child(notice_banner(
                            NoticeTone::SecurityOrange,
                            "Mainnet live funds guard",
                            Some("Explicit opt-in required per tx; pressing Enter never confirms.".into()),
                            cx,
                        ))
                    })
                    .child(grouped_rows("clear-sign-fields-group", rows, cx))
                    .child(notice_banner(
                        NoticeTone::Neutral,
                        "Privacy & Execution Boundary",
                        Some(format!("{} {}", plan.disclosure_note, plan.honest_execution_boundary).into()),
                        cx,
                    ))
                    .child(v_flex().gap_1p5().children(plan.required_acks.iter().map(|(id, lbl)| {
                        let aid = id.clone();
                        let wid = win_id.clone();
                        Checkbox::new(format!("pf-cs-ack-{id}"))
                            .label(lbl.clone())
                            .checked(st.clear_sign_acks.contains(id))
                            .disabled(stale)
                            .on_change(cx.listener(move |_, checked, _, cx| {
                                update_window_state(cx, &wid, |s| {
                                    if *checked {
                                        s.clear_sign_acks.insert(aid.clone());
                                    } else {
                                        s.clear_sign_acks.remove(&aid);
                                    }
                                });
                                cx.notify();
                            }))
                    })))
                    .when(st.clear_sign_dry_run_confirmed, |el| {
                        el.child(notice_banner(
                            NoticeTone::InfoBlue,
                            "Dry-run review recorded (not broadcast)",
                            Some("ApprovalBindingV3 verified locally; attach verified custody sidecar to execute.".into()),
                            cx,
                        ))
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .flex_wrap()
                            .justify_between()
                            .child(
                                Button::new("pf-cs-sim-mutation")
                                    .xsmall()
                                    .ghost()
                                    .label("Simulate Revision Mutation")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        update_window_state(cx, &wid_mut, |s| {
                                            s.clear_sign_acks.clear();
                                            s.clear_sign_dry_run_confirmed = false;
                                            s.clear_sign_revision = s.clear_sign_revision.saturating_add(1);
                                            s.clear_sign_mutated_banner = Some(format!(
                                                "Mutated to rev {}; all checkboxes cleared.",
                                                s.clear_sign_revision
                                            ));
                                        });
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("pf-cs-confirm-plan")
                                    .small()
                                    .primary()
                                    .label("Verify Plan & Record Dry-Run")
                                    .disabled(!(all_acks && !stale && !offline_or_local))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let live = this.session.read(cx).clone();
                                        let svc = this.service.clone();
                                        update_window_state(cx, &wid_ok, |s| {
                                            let Some(p) = s.clear_sign_plan.clone() else { return };
                                            let live_posture = svc.evaluate_rail_posture(
                                                p.rail,
                                                s.monerium_prod_opted_in,
                                                true,
                                            );
                                            let drifted = live.locked
                                                || live.offline_session_enforced
                                                || live.security_profile == SecurityProfile::LocalOnly
                                                || live.service_generation != p.service_generation
                                                || live.policy_epoch != p.policy_epoch
                                                || !live_posture.network_allowed;
                                            if drifted {
                                                s.clear_sign_acks.clear();
                                                s.clear_sign_dry_run_confirmed = false;
                                                s.clear_sign_mutated_banner = Some(
                                                    if !live_posture.network_allowed {
                                                        live_posture.detail
                                                    } else {
                                                        "Session or policy changed before confirm; acks cleared.".into()
                                                    },
                                                );
                                                return;
                                            }
                                            if p.rail == PrivateFundsRailId::Monerium
                                                && let Some((idem, cents, rev)) = s.monerium_staged_order.clone()
                                                && rev == p.revision
                                            {
                                                if let Err(err) = s.monerium_ledger.check_and_reserve(&idem, cents) {
                                                    s.error_banner = Some(err);
                                                    return;
                                                }
                                                s.monerium_staged_order = None;
                                            }
                                            if let Some(aid) = s.staged_revoke_allowance_id.take()
                                                && let Some(item) = s.allowances.iter_mut().find(|a| a.id == aid)
                                            {
                                                item.state = AllowanceBadgeState::RevokePending;
                                                item.amount_display = "0 (revoke staged)".into();
                                            }
                                            s.clear_sign_dry_run_confirmed = true;
                                            s.status_banner = Some("Clear-Sign dry-run recorded (not broadcast).".into());
                                        });
                                        cx.notify();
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

    fn render_hardware_signer_modal(
        &self,
        st: &PrivateFundsUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let devices = hardware_devices_for_mode(st.break_ui_mode);
        let dev_rows: Vec<AnyElement> = if devices.is_empty() {
            vec![
                settings_row(
                    "No USB HID hardware device detected",
                    Some(
                        "Connect Ledger or Trezor via USB cable (wireless bridges refused).".into(),
                    ),
                    quiet_value("USB only", cx),
                    cx,
                )
                .into_any_element(),
            ]
        } else {
            devices
                .iter()
                .map(|d| {
                    let badge = if !d.allowed {
                        "Blocked"
                    } else if d.verified {
                        "USB Verified"
                    } else {
                        "Manual verify"
                    };
                    div()
                        .id(format!("hw-dev-{}", d.id))
                        .child(settings_row(
                            format!("{} · {}", d.model, d.transport),
                            Some(format!("{} — {}", d.firmware, d.note).into()),
                            quiet_value(badge, cx),
                            cx,
                        ))
                        .into_any_element()
                })
                .collect()
        };
        let policy_rows = [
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
        ]
        .into_iter()
        .map(|(t, s, v)| settings_row(t, Some(s.into()), quiet_value(v, cx), cx).into_any_element())
        .collect();

        let body = v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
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
            .child(grouped_rows("private-hw-min-fw", policy_rows, cx))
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
        let items_arc = Arc::new(items);
        let weak_self = cx.weak_entity();

        let list_el: AnyElement = if total == 0 {
            notice_banner(
                NoticeTone::Neutral,
                "No active ERC-20 spending approvals",
                Some("Zero approvals found for the current wallet and network.".into()),
                cx,
            )
            .into_any_element()
        } else {
            let rows = Arc::clone(&items_arc);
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
                                AllowanceBadgeState::RevokePending => NoticeTone::SecurityOrange,
                                AllowanceBadgeState::RevokedVerified => NoticeTone::LiveGreen,
                            };
                            let can_rev = !offline_or_local
                                && !matches!(
                                    item.state,
                                    AllowanceBadgeState::RevokedVerified
                                        | AllowanceBadgeState::RevokePending
                                );
                            let it = item.clone();
                            let weak = weak_self.clone();
                            h_flex()
                                .id(format!("modal-allow-{idx}"))
                                .w_full()
                                .min_w_0()
                                .h(px(62.))
                                .px_2p5()
                                .gap_1p5()
                                .items_center()
                                .justify_between()
                                .border_b_1()
                                .border_color(cx.theme().border)
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .child(end_truncate(&item.spender_label, 36)),
                                        )
                                        .child(quiet_value(
                                            format!(
                                                "{} · {}",
                                                end_truncate(&item.amount_display, 24),
                                                middle_truncate(&item.spender_address, 14)
                                            ),
                                            cx,
                                        )),
                                )
                                .child(
                                    h_flex()
                                        .flex_shrink_0()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .border_1()
                                                .border_color(rgb(
                                                    tone.border_hex(cx.theme().is_dark())
                                                ))
                                                .text_xs()
                                                .child(item.state.label()),
                                        )
                                        .child(
                                            Button::new(format!("modal-allow-revoke-{idx}"))
                                                .xsmall()
                                                .primary()
                                                .label("Revoke…")
                                                .disabled(!can_rev)
                                                .on_click(move |_, window, cx| {
                                                    let item_c = it.clone();
                                                    let _ = weak.update(cx, |this, cx| {
                                                        this.stage_allowance_revoke(
                                                            &item_c, window, cx,
                                                        );
                                                    });
                                                }),
                                        ),
                                )
                        })
                        .collect()
                },
            )
            .track_scroll(&st.modal_allowance_scroll)
            .h(px(260.))
            .w_full()
            .into_any_element()
        };

        let body = v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(section_header(
                format!("Token Allowances ({})", human_plural(total, "approval", "approvals")),
                Some("Honest 4-state: Unlimited, Active · Bounded, Revoke pending, Revoked · Verified 0.".into()),
                cx,
            ))
            .child(
                div()
                    .w_full()
                    .rounded(px(10.))
                    .bg(cx.theme().secondary)
                    .border_1()
                    .border_color(cx.theme().border)
                    .overflow_hidden()
                    .child(list_el),
            )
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
                    .child(settings_row(
                        r.label,
                        Some(r.detail.into()),
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(rgb(r.tone.border_hex(cx.theme().is_dark())))
                            .child(r.status),
                        cx,
                    ))
                    .into_any_element()
            })
            .collect();
        let body = v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(grouped_rows("private-audit-checklist", rows, cx))
            .child(notice_banner(
                NoticeTone::Neutral,
                "5-Layer Cryptographic Boundary",
                Some(
                    concat!(
                        "Account auth (EIP-191/EIP-712) · Proofs (BN254 / Hash-based PQ SNARK) · ",
                        "Encryption (ML-KEM-768 + secp256k1 / AES-256-GCM) · 0600 Backups · Private Funds Tor."
                    )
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
        let calldata = if sp.len() == 40 {
            format!("0x095ea7b3{sp:0>64}{:0>64}", "0")
        } else {
            "0x095ea7b3".into()
        };
        let rev = with_window_state(cx, &win_id, |s| {
            s.clear_sign_revision = s.clear_sign_revision.saturating_add(1);
            s.staged_revoke_allowance_id = Some(item.id.clone());
            s.clear_sign_revision
        });
        let req = PrivateClearSignRequest {
            rail: PrivateFundsRailId::NativeSignerDefi,
            operation_kind: "evm.allowance.revoke".into(),
            headline: format!(
                "Revoke {} allowance for {}",
                item.token_symbol, item.spender_label
            ),
            chain_id: 1,
            is_mainnet: true,
            production_opted_in: true,
            target_address: item.token_address.clone(),
            value_wei_dec: "0".into(),
            calldata_hex: calldata,
            token_symbol: Some(item.token_symbol.clone()),
            token_decimals: Some(6),
            amount_display: format!("0 {} (Revoke)", item.token_symbol),
            disclosure_note: "Sets ERC-20 allowance strictly to 0 over Tor.".into(),
            safe_tx: None,
            revision: rev,
        };
        self.open_clear_sign_plan(&req, cx);
    }
}
