//! Shared cross-rail overlays rendered ONCE inside `PrivateRailShell`:
//! ERC-7730 Clear-Sign, USB HID Hardware Signer, Allowance Manager (4-state), Privacy Audit.

use std::path::PathBuf;
use std::sync::Arc;

use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::domains::wallet_review::custody_bridge::LiveClearSignDispatchOutcome;
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    AllowanceBadgeState, HARDWARE_SIGNER_BOUNDARY_NOTICE, PrivateClearSignPlan,
    PrivateFundsPostureDecision, PrivateFundsRailId, evaluate_safe_zodiac_policy,
};
#[cfg(any(test, feature = "fixture-pilot"))]
use cloak_ui_kit::act_btn;
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, action_group, banner, btn, btn_pair, col, end_truncate,
    grouped_rows, header_bar, human_plural, kv_sub, labeled_checkbox, list_or_notice,
    middle_truncate, modal_frame, pick, quiet_value, section_kv, selectable_row, status_pill,
    virtual_list_frame, vlist_row, wrap_bar,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, input::Input, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wallet_clear_sign_core::parse_eip55_or_hex_address;

use crate::workspace::WorkspaceWindow;

use super::RailClearSignSpec;
use super::models::{allowances_for_mode, hardware_devices_for_mode, privacy_audit_rows};
use super::rail_panels::ppv2_chain_meta;
use super::shell::{input_strip, pf_row};
use super::state::{
    ActivePrivateModal, AllowanceItem, LocalDryRunRecord, MoneriumEnvChoice, PrivateFundsUiState,
    StagedConfirmEffect, ensure_window_inputs, parse_nonzero_evm_addr, wipe_opt_secret,
    wipe_secret_string, with_window_state,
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

fn is_live_custody_clear_sign_op(op: &str) -> bool {
    matches!(
        op,
        "evm.allowance.revoke"
            | "safe.v141.execTransaction"
            | "ppv2.deposit"
            | "ppv2.relayed_withdraw"
            | "evm.eoa.call"
            | "defi.local.plan"
    )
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
                self.render_allowance_manager_modal(st, tor_available, offline_or_local, cx)
                    .into_any_element(),
            ),
            ActivePrivateModal::PrivacyAudit => Some(
                self.render_privacy_audit_modal(tor_available, offline_or_local, cx)
                    .into_any_element(),
            ),
            ActivePrivateModal::SeedRecovery => Some(
                self.render_seed_recovery_modal(st, tor_available, offline_or_local, cx)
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
                let had_seed = with_window_state(cx, &this.window_id, |s| {
                    let revealed =
                        s.seed_phrase_revealed.is_some() || s.zcash_seed_revealed.is_some();
                    wipe_opt_secret(&mut s.seed_phrase_revealed);
                    wipe_opt_secret(&mut s.zcash_seed_revealed);
                    wipe_secret_string(&mut s.seed_import_draft);
                    wipe_secret_string(&mut s.vault_passphrase_draft);
                    s.pending_input_sync = Some(s.active_rail);
                    s.active_modal = ActivePrivateModal::None;
                    revealed
                });
                if had_seed {
                    let _ = this.service.set_owned_clipboard_secret(None);
                }
                cx.notify();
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
                let selected_hw = st.selected_hardware_device();
                let sidecar_ready = st.wallet_sidecar_ready();
                let live_custody_path = !self.service.is_fixture_mode()
                    && !st.is_synthetic_preview_mode()
                    && sidecar_ready
                    && is_live_custody_clear_sign_op(&plan.operation_kind);
                let dispatching = st.clear_sign_dispatch_gen.is_some();
                rows.push(kv_sub(
                    "Custody Sidecar",
                    if sidecar_ready {
                        "Verified cloak-wallet sidecar staged (Tor-only broadcast)."
                    } else {
                        "Custody sidecar not staged — local Clear-Sign dry-run review only."
                    },
                    pick(sidecar_ready, "Staged · Verified", "Not staged"),
                    cx,
                ));
                if let Some(ref hw) = selected_hw {
                    rows.push(kv_sub(
                        "USB Hardware Signer",
                        format!("{} {} · FW {}", hw.vendor, hw.model, hw.firmware_version),
                        hw.transport.clone(),
                        cx,
                    ));
                }
                let can_confirm = all_acks
                    && !g.stale
                    && !offline_or_local
                    && !g.posture_blocked
                    && !dispatching
                    && !st.clear_sign_dry_run_confirmed;
                let confirm_lbl = if dispatching {
                    "Authorizing & Broadcasting…"
                } else if st.clear_sign_dry_run_confirmed {
                    if st.clear_sign_live_receipt.is_some() {
                        "Dispatched to Sidecar"
                    } else {
                        "Dry-Run Recorded"
                    }
                } else if live_custody_path {
                    "Confirm with Owner Presence & Broadcast"
                } else {
                    "Verify Plan & Record Dry-Run"
                };
                let confirm_btn = btn(
                    "pf-cs-confirm-plan",
                    confirm_lbl,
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
                    .when_some(st.clear_sign_live_receipt.clone(), |el, rec| {
                        let tone = if rec.receipt_verified {
                            NoticeTone::LiveGreen
                        } else {
                            NoticeTone::SecurityOrange
                        };
                        let head = if rec.receipt_verified {
                            "Sidecar Receipt Verified On Chain"
                        } else {
                            "Broadcast Submitted (Receipt Pending)"
                        };
                        el.child(banner(tone, head, rec.summary, cx))
                    })
                    .when(
                        st.clear_sign_dry_run_confirmed && st.clear_sign_live_receipt.is_none(),
                        |el| {
                            el.child(banner(
                                NoticeTone::InfoBlue,
                                "Dry-run review recorded (not broadcast)",
                                "ApprovalBindingV3 verified locally; attach verified custody sidecar to execute.",
                                cx,
                            ))
                        },
                    )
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
        let win_id = self.window_id.clone();
        let live_prep = with_window_state(cx, &win_id, |s| {
            let p = s.clear_sign_plan.clone()?;
            let all_acks = p
                .required_acks
                .iter()
                .all(|(id, _)| s.clear_sign_acks.contains(id));
            if s.clear_sign_dry_run_confirmed
                || s.clear_sign_dispatch_gen.is_some()
                || s.clear_sign_mutated_banner.is_some()
                || !all_acks
            {
                return None;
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
                return None;
            }
            let use_live = !svc.is_fixture_mode()
                && !s.is_synthetic_preview_mode()
                && s.wallet_sidecar_ready()
                && is_live_custody_clear_sign_op(&p.operation_kind);
            if !use_live {
                if let Some((rev, eff)) = s.staged_effect.clone()
                    && rev == p.revision
                {
                    match eff {
                        StagedConfirmEffect::MoneriumOrder {
                            idem,
                            cents,
                            is_prod,
                        } => {
                            if let Err(err) =
                                s.monerium_ledger_for(is_prod).check_would_fit(&idem, cents)
                            {
                                s.set_error(err);
                                return None;
                            }
                            s.staged_effect = None;
                        }
                        StagedConfirmEffect::AllowanceRevoke { .. } => {
                            s.staged_effect = None;
                        }
                    }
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
                return None;
            }
            let seq = s.next_async_seq();
            s.clear_sign_dispatch_gen = Some(seq);
            let hw = s.selected_hardware_device();
            let eff = s
                .staged_effect
                .as_ref()
                .filter(|(rev, _)| *rev == p.revision)
                .map(|(_, e)| e.clone());
            s.set_status("Requesting fresh OS Owner Presence to sign and broadcast over Tor…");
            Some((s.ui_generation, seq, p, hw, eff))
        });
        cx.notify();
        let Some((ui_gen, seq, plan, selected_hw, staged_eff)) = live_prep else {
            return;
        };

        let sgen = snap.service_generation;
        let epoch = snap.policy_epoch;
        let prompt = format!("Confirm it is you to authorize {}", plan.headline);
        let rx = svc.request_owner_presence_async(prompt, sgen);
        cx.spawn(async move |weak, cx| {
            let auth_res = rx.recv().await;
            let presence = match auth_res {
                Ok(Ok(p)) => p,
                Ok(Err(err)) => {
                    let _ = weak.update(cx, |this, cx| {
                        this.pf_update(cx, |s| {
                            if s.ui_generation == ui_gen && s.clear_sign_dispatch_gen == Some(seq) {
                                s.clear_sign_dispatch_gen = None;
                                s.set_error(err.to_string());
                            }
                        });
                    });
                    return;
                }
                Err(_) => {
                    let _ = weak.update(cx, |this, cx| {
                        this.pf_update(cx, |s| {
                            if s.ui_generation == ui_gen && s.clear_sign_dispatch_gen == Some(seq) {
                                s.clear_sign_dispatch_gen = None;
                                s.set_error("Owner authentication did not complete.");
                            }
                        });
                    });
                    return;
                }
            };

            let proceed = weak
                .update(cx, |this, cx| {
                    let Ok(now) = this.service.snapshot() else {
                        return false;
                    };
                    if now.locked
                        || now.offline_session_enforced
                        || now.security_profile == SecurityProfile::LocalOnly
                        || now.service_generation != sgen
                        || now.policy_epoch != epoch
                    {
                        this.service
                            .teardown_custody_sidecars("Posture changed during Owner Presence");
                        return false;
                    }
                    let ok = with_window_state(cx, &win_id, |s| {
                        let matches = s.ui_generation == ui_gen
                            && s.clear_sign_dispatch_gen == Some(seq)
                            && s.clear_sign_plan
                                .as_ref()
                                .is_some_and(|p| p.revision == plan.revision);
                        if !matches {
                            return false;
                        }
                        if let Some(StagedConfirmEffect::AllowanceRevoke {
                            ref allowance_id, ..
                        }) = staged_eff
                            && let Some(item) =
                                s.allowances.iter_mut().find(|a| a.id == *allowance_id)
                        {
                            item.state = AllowanceBadgeState::RevokePending;
                        }
                        s.set_status("Dispatching signed request to verified custody sidecar…");
                        true
                    });
                    cx.notify();
                    ok
                })
                .unwrap_or(false);
            if !proceed {
                return;
            }

            let svc_bg = svc.clone();
            let plan_bg = plan.clone();
            let hw_bg = selected_hw.clone();
            let outcome: Result<LiveClearSignDispatchOutcome, _> = cx
                .background_executor()
                .spawn(async move {
                    svc_bg.dispatch_live_clear_sign_plan(&plan_bg, &presence, hw_bg.as_ref(), None)
                })
                .await;

            let _ = weak.update(cx, |this, cx| {
                let Ok(now) = this.service.snapshot() else {
                    return;
                };
                if now.service_generation != sgen || now.policy_epoch != epoch {
                    return;
                }
                this.pf_update(cx, |s| {
                    if s.ui_generation != ui_gen || s.clear_sign_dispatch_gen != Some(seq) {
                        return;
                    }
                    s.clear_sign_dispatch_gen = None;
                    match outcome {
                        Ok(rec) => {
                            if let Some(StagedConfirmEffect::AllowanceRevoke {
                                ref allowance_id,
                                ..
                            }) = staged_eff
                                && let Some(item) =
                                    s.allowances.iter_mut().find(|a| a.id == *allowance_id)
                            {
                                item.state = if rec.receipt_verified {
                                    AllowanceBadgeState::RevokedVerified
                                } else {
                                    AllowanceBadgeState::RevokePending
                                };
                            }
                            let tx_tag = rec
                                .tx_hash
                                .as_deref()
                                .map(|h| middle_truncate(h, 18))
                                .unwrap_or_else(|| "pending-hash".into());
                            let status_tag = if rec.receipt_verified {
                                "Receipt verified"
                            } else {
                                "Broadcast · Receipt pending"
                            };
                            s.dry_run_records.insert(
                                0,
                                LocalDryRunRecord {
                                    id: rec.attempt_id.clone(),
                                    rail: plan.rail,
                                    headline: plan.headline.clone(),
                                    detail: format!(
                                        "{tx_tag} · Chain {} · {status_tag}",
                                        plan.chain_id
                                    ),
                                    amount_display: plan.amount_display.clone(),
                                },
                            );
                            s.dry_run_records.truncate(64);
                            s.staged_effect = None;
                            s.clear_sign_dry_run_confirmed = true;
                            s.set_status(rec.summary.clone());
                            s.clear_sign_live_receipt = Some(rec);
                        }
                        Err(err) => {
                            if let Some(StagedConfirmEffect::AllowanceRevoke {
                                ref allowance_id,
                                prior_state,
                            }) = staged_eff
                                && let Some(item) =
                                    s.allowances.iter_mut().find(|a| a.id == *allowance_id)
                            {
                                item.state = prior_state;
                            }
                            s.set_error(err.to_string());
                        }
                    }
                });
                this.refresh_all_stores(cx);
            });
        })
        .detach();
    }

    /// Scans USB HID hardware signers off the UI thread via `cloak-wallet`'s `hardwareDevices` RPC.
    pub(super) fn scan_hardware_devices_live(&self, cx: &mut Context<Self>) {
        let Ok(live) = self.service.snapshot() else {
            return;
        };
        if live.locked
            || live.offline_session_enforced
            || live.security_profile == SecurityProfile::LocalOnly
        {
            self.pf_update(cx, |s| {
                s.hw_scan_status = Some(
                    "USB hardware scan blocked while locked, Offline Session, or Local only."
                        .into(),
                );
            });
            return;
        }
        let win_id = self.window_id.clone();
        let (ui_gen, seq) = with_window_state(cx, &win_id, |s| {
            let seq = s.next_async_seq();
            s.hw_scan_gen = Some(seq);
            s.hw_scan_status = Some("Scanning USB HID devices via cloak-wallet…".into());
            (s.ui_generation, seq)
        });
        cx.notify();
        let svc = self.service.clone();
        let sgen = live.service_generation;
        let epoch = live.policy_epoch;
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { svc.scan_hardware_devices(0) })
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
                    return;
                }
                this.pf_update(cx, |s| {
                    if s.ui_generation != ui_gen || s.hw_scan_gen != Some(seq) {
                        return;
                    }
                    s.hw_scan_gen = None;
                    s.hw_scanned_once = true;
                    match res {
                        Ok(report) => {
                            s.hw_sidecar_staged = Some(report.sidecar_staged);
                            s.hw_challenge_message = Some(report.challenge_message);
                            s.hw_derivation_path = Some(report.derivation_path);
                            s.hw_scan_status = Some(report.status_message);
                            s.hw_live_devices = report.devices;
                            if let Some(ref sel) = s.hw_selected_device_id
                                && !s
                                    .hw_live_devices
                                    .iter()
                                    .any(|d| &d.device_id == sel && d.version_allowed)
                            {
                                s.hw_selected_device_id = None;
                            }
                        }
                        Err(err) => {
                            s.hw_live_devices.clear();
                            s.hw_selected_device_id = None;
                            s.hw_scan_status = Some(err.to_string());
                        }
                    }
                });
            });
        })
        .detach();
    }

    fn render_hardware_signer_modal(
        &self,
        st: &PrivateFundsUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let scanning = st.hw_scan_gen.is_some();
        let is_preview = st.is_synthetic_preview_mode();
        let (device_count, dev_rows): (usize, Vec<AnyElement>) = if is_preview {
            let devices = hardware_devices_for_mode(st.break_ui_mode);
            let rows = devices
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
                .collect();
            (devices.len(), rows)
        } else if st.break_ui_mode == BreakUiMode::Empty || st.hw_live_devices.is_empty() {
            let (title, detail, tag) = if st.hw_sidecar_staged == Some(false) {
                (
                    "Custody sidecar not staged",
                    st.hw_scan_status.clone().unwrap_or_else(|| {
                        "Install signed cloak-wallet binary to enumerate USB HID hardware signers."
                            .into()
                    }),
                    "Not staged",
                )
            } else if st.hw_scanned_once {
                (
                    "No Ledger/Trezor detected over USB",
                    st.hw_scan_status.clone().unwrap_or_else(|| {
                        "Connect a supported Ledger or Trezor over USB cable and unlock the device."
                            .into()
                    }),
                    "0 devices",
                )
            } else {
                (
                    "No USB HID hardware device scanned yet",
                    "Click Scan USB Devices to query cloak-wallet over direct USB HID (wireless bridges refused)."
                        .into(),
                    "USB only",
                )
            };
            (0, vec![kv_sub(title, detail, tag, cx)])
        } else {
            let selected_id = st.hw_selected_device_id.clone();
            let rows = st
                .hw_live_devices
                .iter()
                .enumerate()
                .map(|(idx, d)| {
                    let dev_id = d.device_id.clone();
                    let is_sel = selected_id.as_deref() == Some(d.device_id.as_str());
                    let fw_sub = match (&d.app_version, &d.block_reason) {
                        (Some(app), Some(reason)) => {
                            format!("FW {} · App {app} — {reason}", d.firmware_version)
                        }
                        (Some(app), None) => format!("FW {} · App {app}", d.firmware_version),
                        (None, Some(reason)) => format!("FW {} — {reason}", d.firmware_version),
                        (None, None) => format!("FW {} · Verified USB HID", d.firmware_version),
                    };
                    let right: AnyElement = if d.version_allowed {
                        btn(
                            format!("hw-select-{idx}"),
                            pick(is_sel, "Selected for Clear-Sign", "Use USB Signer"),
                            if is_sel { Btn::Primary } else { Btn::Ghost },
                            false,
                            cx.listener(move |this, _, _, cx| {
                                let target = dev_id.clone();
                                this.pf_update(cx, |s| {
                                    if s.hw_selected_device_id.as_deref() == Some(target.as_str()) {
                                        s.hw_selected_device_id = None;
                                    } else {
                                        s.hw_selected_device_id = Some(target);
                                    }
                                });
                            }),
                        )
                        .into_any_element()
                    } else {
                        status_pill("Blocked", NoticeTone::ErrorRed, cx).into_any_element()
                    };
                    div()
                        .id(format!("hw-dev-{idx}"))
                        .child(pf_row(
                            format!("{} {} · {}", d.vendor, d.model, d.transport),
                            fw_sub,
                            right,
                            cx,
                        ))
                        .into_any_element()
                })
                .collect();
            (st.hw_live_devices.len(), rows)
        };
        let scan_btn = btn(
            "pf-hw-scan-usb",
            pick(scanning, "Scanning USB…", "Scan USB Devices"),
            Btn::Primary,
            scanning,
            cx.listener(|this, _, _, cx| this.scan_hardware_devices_live(cx)),
        )
        .into_any_element();
        let body = col()
            .child(banner(
                NoticeTone::SecurityOrange,
                "Honest Hardware Protocol Boundary",
                HARDWARE_SIGNER_BOUNDARY_NOTICE,
                cx,
            ))
            .child(header_bar(
                format!(
                    "Detected Devices ({})",
                    human_plural(device_count, "device", "devices")
                ),
                st.hw_derivation_path
                    .as_ref()
                    .map(|p| format!("Derivation {p} · USB HID only").into()),
                Some(scan_btn),
                cx,
            ))
            .when_some(st.hw_scan_status.clone(), |el, msg| {
                let tone = if st.hw_sidecar_staged == Some(false) {
                    NoticeTone::SecurityOrange
                } else if st.hw_live_devices.iter().any(|d| d.version_allowed) {
                    NoticeTone::LiveGreen
                } else {
                    NoticeTone::Neutral
                };
                el.child(banner(tone, "USB HID Scan Status", msg, cx))
            })
            .child(action_group(
                "private-hw-devices-group",
                "USB HID Hardware Devices",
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

    fn scan_allowances_over_tor(&self, cx: &mut Context<Self>) {
        let Ok(live) = self.service.snapshot() else {
            return;
        };
        if live.locked
            || live.offline_session_enforced
            || live.security_profile == SecurityProfile::LocalOnly
            || !live.tor_available
        {
            self.pf_update(cx, |s| {
                s.allowance_scan_status = Some(
                    "Allowance scan requires an unlocked session and active Private Funds Tor circuit."
                        .into(),
                );
            });
            return;
        }
        let win_id = self.window_id.clone();
        let (ui_gen, seq, owner) = with_window_state(cx, &win_id, |s| {
            let seq = s.next_async_seq();
            s.allowance_scan_gen = Some(seq);
            s.allowance_scan_status =
                Some("Scanning live ERC-20 spending approvals over Tor…".into());
            (s.ui_generation, seq, s.wallet_public_address.clone())
        });
        cx.notify();
        let svc = self.service.clone();
        let sgen = live.service_generation;
        let epoch = live.policy_epoch;
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { svc.scan_token_allowances(owner.as_deref()) })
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
                    return;
                }
                this.pf_update(cx, |s| {
                    if s.ui_generation != ui_gen || s.allowance_scan_gen != Some(seq) {
                        return;
                    }
                    s.allowance_scan_gen = None;
                    match res {
                        Ok(entries) => {
                            let count = entries.len();
                            s.allowances = entries
                                .into_iter()
                                .map(|e| AllowanceItem {
                                    id: e.id,
                                    token_symbol: e.token_symbol,
                                    token_decimals: e.token_decimals,
                                    token_address: e.token_address,
                                    spender_label: e.spender_label,
                                    spender_address: e.spender_address,
                                    amount_display: e.amount_display,
                                    state: e.state,
                                })
                                .collect();
                            s.allowance_scan_status = Some(format!(
                                "Scanned over Tor: {} active ERC-20 spending approval(s).",
                                count
                            ));
                        }
                        Err(err) => {
                            s.allowance_scan_status = Some(err.to_string());
                        }
                    }
                });
            });
        })
        .detach();
    }

    fn render_allowance_manager_modal(
        &self,
        st: &PrivateFundsUiState,
        tor_available: bool,
        offline_or_local: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let items = allowances_for_mode(&st.allowances, st.break_ui_mode);
        let total = items.len();
        let rows = Arc::new(items);
        let weak_self = cx.weak_entity();
        let scanning = st.allowance_scan_gen.is_some();
        let scan_btn = btn(
            "pf-allow-scan-tor",
            pick(scanning, "Scanning Tor…", "Scan Allowances (Tor)"),
            Btn::Primary,
            offline_or_local || !tor_available || scanning,
            cx.listener(|this, _, _, cx| this.scan_allowances_over_tor(cx)),
        )
        .into_any_element();
        let list_el = list_or_notice(
            total == 0,
            "No ERC-20 spending approvals loaded",
            "Click Scan Allowances (Tor) with a staged cloak-wallet sidecar to inspect live token approvals.",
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
            .child(header_bar(
                format!("Token Allowances ({})", human_plural(total, "approval", "approvals")),
                Some(
                    "Honest 4-state: Unlimited, Active · Bounded, Revoke pending, Revoked · Verified 0."
                        .into(),
                ),
                Some(scan_btn),
                cx,
            ))
            .when_some(st.allowance_scan_status.clone(), |el, msg| {
                el.child(banner(NoticeTone::Neutral, "Allowance Scan", msg, cx))
            })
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

    fn run_presence_gated_seed_op<F, T, Apply>(
        &self,
        prompt: &'static str,
        require_tor: bool,
        work: F,
        apply: Apply,
        cx: &mut Context<Self>,
    ) where
        F: FnOnce(
                cloak_desktop_service::DesktopService,
                cloak_desktop_service::PresenceEvidence,
            ) -> Result<T, cloak_desktop_service::ServiceError>
            + Send
            + 'static,
        T: Send + 'static,
        Apply: FnOnce(
                &mut Self,
                &mut PrivateFundsUiState,
                Result<T, cloak_desktop_service::ServiceError>,
            ) + 'static,
    {
        let Ok(live) = self.service.snapshot() else {
            return;
        };
        if live.locked
            || live.offline_session_enforced
            || live.security_profile == SecurityProfile::LocalOnly
        {
            self.pf_update(cx, |s| {
                s.seed_status_note = Some(
                    "Seed and recovery operations require an unlocked session (not Local only / Offline)."
                        .into(),
                );
            });
            return;
        }
        if require_tor && !live.tor_available {
            self.pf_update(cx, |s| {
                s.seed_status_note = Some(
                    "Private Funds Tor SOCKS5 circuit must be verified before opening or restoring a seed."
                        .into(),
                );
            });
            return;
        }
        let win_id = self.window_id.clone();
        let (ui_gen, seq) = with_window_state(cx, &win_id, |s| {
            let seq = s.next_async_seq();
            s.seed_busy_gen = Some(seq);
            s.seed_status_note = Some("Confirm your identity to continue…".into());
            (s.ui_generation, seq)
        });
        cx.notify();
        let svc = self.service.clone();
        let sgen = live.service_generation;
        let epoch = live.policy_epoch;
        let rx = svc.request_owner_presence_async(prompt, sgen);
        cx.spawn(async move |weak, cx| {
            let auth_res = rx.recv().await;
            let presence = match auth_res {
                Ok(Ok(p)) => p,
                Ok(Err(err)) => {
                    let _ = weak.update(cx, |this, cx| {
                        this.pf_update(cx, |s| {
                            if s.ui_generation == ui_gen && s.seed_busy_gen == Some(seq) {
                                s.seed_busy_gen = None;
                                s.seed_status_note = Some(err.to_string());
                            }
                        });
                    });
                    return;
                }
                Err(_) => {
                    let _ = weak.update(cx, |this, cx| {
                        this.pf_update(cx, |s| {
                            if s.ui_generation == ui_gen && s.seed_busy_gen == Some(seq) {
                                s.seed_busy_gen = None;
                                s.seed_status_note =
                                    Some("Owner authentication did not complete.".into());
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
                    !now.locked
                        && !now.offline_session_enforced
                        && now.security_profile != SecurityProfile::LocalOnly
                        && (!require_tor || now.tor_available)
                        && now.service_generation == sgen
                        && now.policy_epoch == epoch
                        && with_window_state(cx, &win_id, |s| {
                            s.ui_generation == ui_gen && s.seed_busy_gen == Some(seq)
                        })
                })
                .unwrap_or(false);
            if !still_live {
                return;
            }
            let svc_bg = svc.clone();
            let res = cx
                .background_executor()
                .spawn(async move { work(svc_bg, presence) })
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
                    return;
                }
                let mut should_refresh = false;
                let mut res_opt = Some(res);
                with_window_state(cx, &win_id, |s| {
                    if s.ui_generation != ui_gen || s.seed_busy_gen != Some(seq) {
                        return;
                    }
                    s.seed_busy_gen = None;
                    if let Some(r) = res_opt.take() {
                        should_refresh = r.is_ok();
                        apply(this, s, r);
                    }
                });
                if should_refresh {
                    this.refresh_private_rails_runtime_status(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn take_and_clear_seed_draft(&self, cx: &mut Context<Self>) -> String {
        let val = with_window_state(cx, &self.window_id, |s| {
            let out = s.seed_import_draft.trim().to_owned();
            wipe_secret_string(&mut s.seed_import_draft);
            s.pending_input_sync = Some(s.active_rail);
            out
        });
        cx.notify();
        val
    }

    fn take_and_clear_passphrase_draft(&self, cx: &mut Context<Self>) -> String {
        let val = with_window_state(cx, &self.window_id, |s| {
            let out = s.vault_passphrase_draft.clone();
            wipe_secret_string(&mut s.vault_passphrase_draft);
            s.pending_input_sync = Some(s.active_rail);
            out
        });
        cx.notify();
        val
    }

    fn render_seed_recovery_modal(
        &self,
        st: &PrivateFundsUiState,
        tor_available: bool,
        offline_or_local: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let busy = st.seed_busy_gen.is_some();
        let gated = offline_or_local || busy;
        let inp_row: AnyElement = match st.inputs.as_ref() {
            Some(inp) => col()
                .gap_2()
                .child(input_strip(div().flex_1().min_w(px(240.)).child(
                    Input::new(&inp.seed_import).id("pf-seed-import-input"),
                )))
                .child(input_strip(
                    wrap_bar()
                        .flex_1()
                        .child(div().flex_1().min_w(px(160.)).child(
                            Input::new(&inp.vault_passphrase).id("pf-vault-passphrase-input"),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(180.))
                                .child(Input::new(&inp.vault_path).id("pf-vault-path-input")),
                        ),
                ))
                .into_any_element(),
            None => input_strip(btn(
                "pf-seed-init-inputs",
                "Open Recovery Input Fields…",
                Btn::Ghost,
                false,
                cx.listener(|this, _, w, cx| {
                    let wid = this.window_id.clone();
                    ensure_window_inputs(w, cx, &wid);
                    cx.notify();
                }),
            )),
        };

        let evm_seed_row: AnyElement = if let Some(ref phrase) = st.seed_phrase_revealed {
            let copy_val = phrase.clone();
            selectable_row(
                "pf-seed-evm-revealed",
                "12-Word EVM Shielded Seed (Volatile RAM Only)",
                phrase.clone(),
                true,
                btn_pair(
                    btn(
                        "pf-seed-evm-copy",
                        "Copy (Auto-Scrub)",
                        Btn::Ghost,
                        offline_or_local,
                        cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_val.clone()));
                            let _ = this
                                .service
                                .set_owned_clipboard_secret(Some(copy_val.clone()));
                            this.pf_update(cx, |s| {
                                s.seed_status_note = Some(
                                    "Copied 12-word phrase to Cloak-owned clipboard (scrubs on lock/teardown)."
                                        .into(),
                                );
                            });
                        }),
                    ),
                    btn(
                        "pf-seed-evm-hide",
                        "Hide & Wipe",
                        Btn::Danger,
                        false,
                        cx.listener(|this, _, _, cx| {
                            let _ = this.service.set_owned_clipboard_secret(None);
                            this.pf_update(cx, |s| {
                                wipe_opt_secret(&mut s.seed_phrase_revealed);
                                s.seed_status_note =
                                    Some("Wiped 12-word phrase from RAM and owned clipboard.".into());
                            });
                        }),
                    ),
                ),
                cx,
            )
        } else {
            pf_row(
                "12-Word EVM Shielded Seed (cloak-wallet)",
                "Generated via verified custody sidecar; zero plaintext seed written to disk or logs.",
                btn_pair(
                    btn(
                        "pf-seed-evm-create",
                        "Create 12-Word Seed",
                        Btn::Primary,
                        gated,
                        cx.listener(|this, _, _, cx| {
                            this.run_presence_gated_seed_op(
                                "Confirm it is you to generate a 12-word EVM shielded seed.",
                                false,
                                |svc, pres| svc.create_evm_shielded_seed(&pres),
                                |_this, s, res| match res {
                                    Ok(created) => {
                                        s.seed_phrase_revealed = Some(created.phrase);
                                        s.seed_status_note = Some(format!(
                                            "Generated {}-word EVM seed in volatile RAM. Record it offline, then wipe.",
                                            created.word_count
                                        ));
                                    }
                                    Err(err) => s.seed_status_note = Some(err.to_string()),
                                },
                                cx,
                            );
                        }),
                    ),
                    btn(
                        "pf-seed-evm-import",
                        "Import & Open (Tor)",
                        Btn::Ghost,
                        gated || !tor_available,
                        cx.listener(|this, _, _, cx| {
                            let mut phrase = this.take_and_clear_seed_draft(cx);
                            if phrase.split_whitespace().count() != 12 {
                                wipe_secret_string(&mut phrase);
                                this.pf_update(cx, |s| {
                                    s.seed_status_note = Some(
                                        "Enter an exact 12-word EVM recovery phrase above first."
                                            .into(),
                                    );
                                });
                                return;
                            }
                            let chain_id = ppv2_chain_meta(
                                with_window_state(cx, &this.window_id, |s| s.ppv2_chain),
                            )
                            .0;
                            this.run_presence_gated_seed_op(
                                "Confirm it is you to import and open a 12-word EVM wallet over Tor.",
                                true,
                                move |svc, pres| {
                                    let res = svc.import_evm_shielded_seed(&phrase, chain_id, &pres);
                                    wipe_secret_string(&mut phrase);
                                    res
                                },
                                |_this, s, res| match res {
                                    Ok(opened) => {
                                        s.wallet_public_address = opened.public_address.clone();
                                        s.wallet_private_address =
                                            (!opened.private_address.is_empty())
                                                .then_some(opened.private_address.clone());
                                        s.seed_status_note = Some(format!(
                                            "Opened EVM shielded wallet {} (chain {}, block {}).",
                                            opened.wallet_id, opened.chain_id, opened.synced_block
                                        ));
                                    }
                                    Err(err) => s.seed_status_note = Some(err.to_string()),
                                },
                                cx,
                            );
                        }),
                    ),
                ),
                cx,
            )
        };

        let zcash_seed_row: AnyElement = if let Some(ref phrase) = st.zcash_seed_revealed {
            let copy_val = phrase.clone();
            selectable_row(
                "pf-seed-zcash-revealed",
                "24-Word Zcash Orchard Seed (Volatile RAM Only)",
                phrase.clone(),
                true,
                btn_pair(
                    btn(
                        "pf-seed-zcash-copy",
                        "Copy (Auto-Scrub)",
                        Btn::Ghost,
                        offline_or_local,
                        cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_val.clone()));
                            let _ = this
                                .service
                                .set_owned_clipboard_secret(Some(copy_val.clone()));
                            this.pf_update(cx, |s| {
                                s.seed_status_note = Some(
                                    "Copied 24-word Zcash phrase to Cloak-owned clipboard.".into(),
                                );
                            });
                        }),
                    ),
                    btn(
                        "pf-seed-zcash-hide",
                        "Hide & Wipe",
                        Btn::Danger,
                        false,
                        cx.listener(|this, _, _, cx| {
                            let _ = this.service.set_owned_clipboard_secret(None);
                            this.pf_update(cx, |s| {
                                wipe_opt_secret(&mut s.zcash_seed_revealed);
                                s.seed_status_note = Some(
                                    "Wiped 24-word Zcash phrase from RAM and owned clipboard."
                                        .into(),
                                );
                            });
                        }),
                    ),
                ),
                cx,
            )
        } else {
            pf_row(
                "24-Word Zcash Orchard Seed (cloak-zcash-wallet)",
                "Isolated Zcash Orchard mnemonic (separate from EVM; transparent t-addresses blocked).",
                btn_pair(
                    btn(
                        "pf-seed-zcash-create",
                        "Create 24-Word Seed",
                        Btn::Ghost,
                        gated,
                        cx.listener(|this, _, _, cx| {
                            this.run_presence_gated_seed_op(
                                "Confirm it is you to create an isolated 24-word Zcash Orchard seed.",
                                false,
                                |svc, pres| svc.create_zcash_seed(&pres),
                                |_this, s, res| match res {
                                    Ok(created) => {
                                        s.zcash_seed_revealed = Some(created.mnemonic24);
                                        s.zcash_unified_address = (!created.unified_address.is_empty())
                                            .then_some(created.unified_address);
                                        s.zcash_synced_height = created.birthday_height;
                                        s.zcash_tip_height = created.birthday_height;
                                        s.seed_status_note = Some(format!(
                                            "Created 24-word Zcash Orchard seed (birthday {}). Record offline, then wipe.",
                                            created.birthday_height
                                        ));
                                    }
                                    Err(err) => s.seed_status_note = Some(err.to_string()),
                                },
                                cx,
                            );
                        }),
                    ),
                    btn(
                        "pf-seed-zcash-restore",
                        "Restore 24-Word (Tor)",
                        Btn::Ghost,
                        gated || !tor_available,
                        cx.listener(|this, _, _, cx| {
                            let mut phrase = this.take_and_clear_seed_draft(cx);
                            if phrase.split_whitespace().count() != 24 {
                                wipe_secret_string(&mut phrase);
                                this.pf_update(cx, |s| {
                                    s.seed_status_note = Some(
                                        "Enter an exact 24-word Zcash recovery phrase above first."
                                            .into(),
                                    );
                                });
                                return;
                            }
                            this.run_presence_gated_seed_op(
                                "Confirm it is you to restore a 24-word Zcash Orchard wallet over Tor.",
                                true,
                                move |svc, pres| {
                                    let res = svc.restore_zcash_seed(&phrase, None, &pres);
                                    wipe_secret_string(&mut phrase);
                                    res
                                },
                                |_this, s, res| match res {
                                    Ok(restored) => {
                                        s.zcash_unified_address = (!restored.unified_address.is_empty())
                                            .then_some(restored.unified_address);
                                        s.zcash_synced_height = restored.birthday_height;
                                        s.zcash_tip_height = restored.birthday_height;
                                        if !restored.pending_txids.is_empty() {
                                            s.zcash_unknown_outcome_txs = restored.pending_txids;
                                        }
                                        s.seed_status_note = Some(format!(
                                            "Restored Zcash Orchard wallet ({}, birthday {}).",
                                            restored.network, restored.birthday_height
                                        ));
                                    }
                                    Err(err) => s.seed_status_note = Some(err.to_string()),
                                },
                                cx,
                            );
                        }),
                    ),
                ),
                cx,
            )
        };

        let vault_rows = vec![
            evm_seed_row,
            zcash_seed_row,
            pf_row(
                "Encrypted .cloakvault Backup (PBKDF2 600k + ChaCha20-Poly1305)",
                "Exports owner-only 0600 encrypted archive into Cloak's backups folder; zero plaintext secrets.",
                btn_pair(
                    btn(
                        "pf-vault-export",
                        "Export .cloakvault (0600)",
                        Btn::Primary,
                        gated,
                        cx.listener(|this, _, _, cx| {
                            let mut pass = this.take_and_clear_passphrase_draft(cx);
                            if pass.trim().chars().count() < 12 {
                                wipe_secret_string(&mut pass);
                                this.pf_update(cx, |s| {
                                    s.seed_status_note = Some(
                                        "Enter a backup passphrase of at least 12 characters first."
                                            .into(),
                                    );
                                });
                                return;
                            }
                            this.run_presence_gated_seed_op(
                                "Confirm it is you to export an encrypted 0600 .cloakvault backup.",
                                false,
                                move |svc, pres| {
                                    let res = svc.export_cloakvault_backup(&pass, &pres);
                                    wipe_secret_string(&mut pass);
                                    res
                                },
                                |_this, s, res| match res {
                                    Ok(bkp) => {
                                        s.seed_status_note = Some(format!(
                                            "{} (SHA-256 {}…)",
                                            bkp.summary, bkp.sha256_prefix
                                        ));
                                        s.vault_last_backup = Some(bkp);
                                    }
                                    Err(err) => s.seed_status_note = Some(err.to_string()),
                                },
                                cx,
                            );
                        }),
                    ),
                    btn(
                        "pf-vault-restore",
                        "Restore .cloakvault",
                        Btn::Ghost,
                        gated,
                        cx.listener(|this, _, _, cx| {
                            let mut pass = this.take_and_clear_passphrase_draft(cx);
                            let raw_path = with_window_state(cx, &this.window_id, |s| {
                                s.vault_restore_path_draft.trim().to_owned()
                            });
                            if raw_path.is_empty() || pass.trim().is_empty() {
                                wipe_secret_string(&mut pass);
                                this.pf_update(cx, |s| {
                                    s.seed_status_note = Some(
                                        "Enter both the .cloakvault file path and passphrase above."
                                            .into(),
                                    );
                                });
                                return;
                            }
                            let path = PathBuf::from(raw_path);
                            this.run_presence_gated_seed_op(
                                "Confirm it is you to decrypt and restore a .cloakvault backup.",
                                false,
                                move |svc, pres| {
                                    let res = svc.restore_cloakvault_backup(&path, &pass, &pres);
                                    wipe_secret_string(&mut pass);
                                    res
                                },
                                |_this, s, res| match res {
                                    Ok(restored) => {
                                        s.seed_status_note = Some(format!(
                                            "Restored {} wallet(s) ({} duplicate skipped; {} total in store).",
                                            restored.imported_count,
                                            restored.skipped_duplicates,
                                            restored.total_wallets
                                        ));
                                    }
                                    Err(err) => s.seed_status_note = Some(err.to_string()),
                                },
                                cx,
                            );
                        }),
                    ),
                ),
                cx,
            ),
            pf_row(
                "Encrypted 0600 Zcash Recovery Envelope",
                "Exports an encrypted .cloakzcash recovery file via cloak-zcash-wallet using the passphrase above.",
                btn(
                    "pf-seed-zcash-export",
                    "Export .cloakzcash",
                    Btn::Ghost,
                    gated,
                    cx.listener(|this, _, _, cx| {
                        let mut pass = this.take_and_clear_passphrase_draft(cx);
                        if pass.trim().chars().count() < 12 {
                            wipe_secret_string(&mut pass);
                            this.pf_update(cx, |s| {
                                s.seed_status_note = Some(
                                    "Enter a passphrase of at least 12 characters for .cloakzcash export."
                                        .into(),
                                );
                            });
                            return;
                        }
                        this.run_presence_gated_seed_op(
                            "Confirm it is you to export an encrypted 0600 Zcash recovery backup.",
                            false,
                            move |svc, pres| {
                                let res = svc.export_zcash_recovery_backup(&pass, &pres);
                                wipe_secret_string(&mut pass);
                                res
                            },
                            |_this, s, res| match res {
                                Ok(bkp) => {
                                    s.seed_status_note = Some(format!(
                                        "{} (SHA-256 {}…)",
                                        bkp.summary, bkp.sha256_prefix
                                    ));
                                    s.vault_last_backup = Some(bkp);
                                }
                                Err(err) => s.seed_status_note = Some(err.to_string()),
                            },
                            cx,
                        );
                    }),
                ),
                cx,
            ),
        ];

        let mut body = col()
            .child(banner(
                NoticeTone::SecurityOrange,
                "Fresh OS Owner Presence & Zero Plaintext Disk Storage",
                "Every seed creation, import, and encrypted backup export requires fresh Owner Presence. \
                 Revealed seeds stay strictly in volatile RAM and wipe on close, lock, or rail switch.",
                cx,
            ))
            .when_some(st.seed_status_note.clone(), |el, note| {
                el.child(banner(NoticeTone::InfoBlue, "Vault & Seed Status", note, cx))
            })
            .child(inp_row)
            .child(grouped_rows("private-seed-recovery-group", vault_rows, cx));

        if let Some(ref bkp) = st.vault_last_backup {
            body = body.child(selectable_row(
                "pf-vault-last-backup",
                "Latest Encrypted 0600 Backup",
                format!("{} · SHA-256 {}…", bkp.path, bkp.sha256_prefix),
                true,
                quiet_value(human_plural(bkp.entry_count, "entry", "entries"), cx),
                cx,
            ));
        }

        self.modal_chrome(
            "private-seed-recovery-modal",
            "Seed Creation, Import & .cloakvault Recovery",
            "12-word EVM shielded seed, 24-word Zcash Orchard seed, and 0600 encrypted backups.",
            body.into_any_element(),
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
        self.stage_rail_clear_sign(
            spec,
            Some(StagedConfirmEffect::AllowanceRevoke {
                allowance_id: item.id.clone(),
                prior_state: item.state,
            }),
            cx,
        );
    }
}
