//! Unified Schema-Driven Private Funds Sphere (All 11 Rails Across 3 OSes).

mod modals;
mod models;
mod rail_panels;
mod shell;
mod state;

use std::collections::BTreeSet;
use std::path::Path;

use cloak_core::security_profile::SecurityProfile;
use cloak_core::sidecar_integrity::{locate_bundled_manifest, verify_sidecar_against_manifest};
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    HEGOTA_DEVNET_CHAIN_ID, PQAI_MAINNET_LOCKED, PrivateClearSignRequest, PrivateFundsRailId,
};
use cloak_desktop_service::{DesktopService, LifecycleEvent, ServiceError};
use cloak_platform::chrome::CloakDestination;
use cloak_ui_kit::{BreakUiMode, NoticeTone, dev_preview_banner, notice_banner, window_mount_hook};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wallet_clear_sign_core::{ReviewPlanV1, SafeTxInputCore, TxStatus, parse_checked_decimal};

use crate::workspace::WorkspaceWindow;

use self::models::rail_rows_for_mode_with_live;
use self::state::{
    ActivePrivateModal, MoneriumEnvChoice, PqaiDevnetChoice, PrivateFundsUiState,
    StagedConfirmEffect, WalletRead, ensure_window_eviction, ensure_window_inputs,
    sync_inputs_for_rail, update_window_state, with_window_state,
};

#[derive(Clone)]
pub(super) struct RailClearSignSpec {
    pub rail: PrivateFundsRailId,
    pub op_kind: &'static str,
    pub headline: String,
    pub chain_id: u64,
    pub is_mainnet: bool,
    pub production_opted_in: bool,
    pub target_address: String,
    pub value_wei_dec: Option<String>,
    pub calldata_hex: String,
    pub token: Option<(String, u8)>,
    pub amount_display: String,
    pub disclosure_note: &'static str,
    pub safe_tx: Option<SafeTxInputCore>,
    pub requested_micro_usd: Option<u64>,
}

impl RailClearSignSpec {
    pub fn simple(
        rail: PrivateFundsRailId,
        op_kind: &'static str,
        headline: impl Into<String>,
        chain: (u64, bool),
        target_address: impl Into<String>,
        amount_display: impl Into<String>,
        disclosure_note: &'static str,
    ) -> Self {
        Self {
            rail,
            op_kind,
            headline: headline.into(),
            chain_id: chain.0,
            is_mainnet: chain.1,
            production_opted_in: !chain.1,
            target_address: target_address.into(),
            value_wei_dec: None,
            calldata_hex: "0x".into(),
            token: None,
            amount_display: amount_display.into(),
            disclosure_note,
            safe_tx: None,
            requested_micro_usd: None,
        }
    }
}

impl WorkspaceWindow {
    pub(super) fn pf_update(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut PrivateFundsUiState),
    ) {
        update_window_state(cx, &self.window_id, f);
        cx.notify();
    }

    pub fn apply_private_funds_sub_route(
        &mut self,
        sub: Option<&str>,
        item_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let win_id = self.window_id.clone();
        let switched = with_window_state(cx, &win_id, |s| s.apply_sub_route(sub, item_id));
        if let Some(target) = switched {
            self.apply_rail_change_lifecycle(target, cx);
            let sess = self.session.read(cx).clone();
            ensure_window_inputs(window, cx, &win_id);
            sync_inputs_for_rail(window, cx, &win_id, target);
            update_window_state(cx, &win_id, |s| {
                s.pending_input_sync = None;
                s.mark_session_synced(&sess);
            });
            self.active_review = None;
        }
        cx.notify();
    }

    pub(crate) fn sync_private_funds_from_router(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(CloakDestination::PrivateFunds { sub }) =
            crate::router::consume_destination_for_window(&self.window_id, cx, |d| {
                matches!(d, CloakDestination::PrivateFunds { .. })
            })
        else {
            return false;
        };
        self.apply_private_funds_sub_route(Some(sub.canonical_slug()), None, window, cx);
        true
    }

    fn apply_rail_change_lifecycle(&self, target: PrivateFundsRailId, cx: &mut Context<Self>) {
        let _ = self
            .service
            .handle_lifecycle_event(LifecycleEvent::RailChanged {
                new_rail: target.key().into(),
            });
        let snap = self.service.snapshot().ok();
        if let Some(ref s) = snap {
            self.session.update(cx, |sess, _| sess.apply_snapshot(s));
        }
        self.funds.update(cx, |f, _| {
            if let Some(ref s) = snap {
                f.apply_snapshot(s);
            }
            f.selected_rail = target.key().into();
            f.deactivated_message = Some(format!(
                "Previous rail deactivated and owned clipboard cleared on switch to {}.",
                target.spec().short_label
            ));
        });
    }

    pub(crate) fn teardown_private_funds_on_leave(&mut self, cx: &mut Context<Self>) {
        let wid = self.window_id.clone();
        state::teardown_window_if_present(cx, &wid);
        self.evict_private_funds_qr_slot(cx);
        self.service
            .teardown_custody_sidecars("Left Private Funds surface");
    }

    pub(crate) fn render_private_funds_sphere(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let win_id = self.window_id.clone();
        let pending_sub = crate::router::consume_destination_for_window(&win_id, cx, |d| {
            matches!(d, CloakDestination::PrivateFunds { .. })
        })
        .and_then(|d| match d {
            CloakDestination::PrivateFunds { sub } => Some(sub.canonical_slug()),
            _ => None,
        });
        let switched_rail = pending_sub
            .and_then(|sub| with_window_state(cx, &win_id, |s| s.apply_sub_route(Some(sub), None)));
        if let Some(target) = switched_rail {
            self.apply_rail_change_lifecycle(target, cx);
            let weak = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.active_review = None;
                    cx.notify();
                });
            });
        }

        let sess = self.session.read(cx).clone();
        let funds = self.funds.read(cx).clone();
        let st = with_window_state(cx, &win_id, |s| {
            s.sync_with_session(&sess);
            s.clone()
        });
        let win_hook = win_id.clone();
        let weak_ws = cx.weak_entity();

        if !st.terms_accepted {
            return div()
                .id("private-funds-surface")
                .size_full()
                .child(window_mount_hook(move |w, cx| {
                    ensure_window_eviction(&win_hook, w, cx);
                    if let Some(rail) =
                        with_window_state(cx, &win_hook, |s| s.pending_input_sync.take())
                    {
                        let _ = weak_ws.update(cx, |_, cx| {
                            ensure_window_inputs(w, cx, &win_hook);
                            sync_inputs_for_rail(w, cx, &win_hook, rail);
                        });
                    }
                }))
                .child(self.render_terms_gate(cx))
                .into_any_element();
        }

        let is_prod = st.monerium_env == MoneriumEnvChoice::Production;
        let posture = self.service.evaluate_rail_posture(
            st.active_rail,
            is_prod,
            st.monerium_prod_opted_in,
            false,
        );
        let locked_or_off = sess.offline_session_enforced
            || sess.security_profile == SecurityProfile::LocalOnly
            || sess.locked;

        let show_sidebar = st.rail_sidebar_open && window.viewport_size().width >= px(900.);
        let toolbar_el = self
            .render_shared_toolbar(&st, &sess, &posture, show_sidebar, cx)
            .into_any_element();
        let modal_el = self.render_active_private_modal(&st, sess.tor_available, locked_or_off, cx);
        let content_el = self.render_active_rail_content(&st, &sess, &funds, &posture, cx);
        let shared_list_el = st
            .active_rail
            .spec()
            .list_heading
            .filter(|_| !locked_or_off)
            .map(|heading| {
                let live_outcomes = self.service.list_clear_sign_outcomes();
                let rows = rail_rows_for_mode_with_live(
                    &st,
                    st.active_rail,
                    self.break_ui_mode(cx),
                    &live_outcomes,
                );
                self.render_virtualized_rail_rows(
                    &st,
                    heading,
                    st.active_rail.spec().list_empty,
                    rows,
                    cx,
                )
                .into_any_element()
            });

        v_flex()
            .id("private-funds-surface")
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .when_some(st.inputs.as_ref(), |el, inp| {
                el.track_focus(&inp.surface_focus)
            })
            .child(window_mount_hook(move |w, cx| {
                ensure_window_eviction(&win_hook, w, cx);
                let (sync_rail, need_focus) = with_window_state(cx, &win_hook, |s| {
                    (
                        s.pending_input_sync.take(),
                        std::mem::take(&mut s.pending_modal_focus),
                    )
                });
                if sync_rail.is_some() || need_focus {
                    let _ = weak_ws.update(cx, |_, cx| {
                        ensure_window_inputs(w, cx, &win_hook);
                        if let Some(rail) = sync_rail {
                            sync_inputs_for_rail(w, cx, &win_hook, rail);
                        }
                    });
                }
                if need_focus
                    && let Some(fh) = with_window_state(cx, &win_hook, |s| {
                        s.inputs.as_ref().map(|i| i.surface_focus.clone())
                    })
                {
                    w.focus(&fh, cx);
                }
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" && this.close_private_modal(cx) {
                    cx.stop_propagation();
                }
            }))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .when(show_sidebar, |el| {
                        el.child(self.render_rail_sidebar(st.active_rail, cx))
                    })
                    .child(
                        div()
                            .id("private-funds-main-pane")
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .overflow_y_scroll()
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .p_3()
                                    .gap_3()
                                    .child(toolbar_el)
                                    .when(self.break_ui_mode(cx) != BreakUiMode::Normal, |el| {
                                        el.child(dev_preview_banner(
                                            self.break_ui_mode(cx),
                                            "Synthetic preview rows & hardware devices shown (not live balances).",
                                            cx,
                                        ))
                                    })
                                    .when_some(funds.deactivated_message, |el, msg| {
                                        el.child(notice_banner(
                                            NoticeTone::Neutral,
                                            "Lifecycle Teardown",
                                            Some(msg.into()),
                                            cx,
                                        ))
                                    })
                                    .when_some(st.status_banner.clone(), |el, msg| {
                                        el.child(notice_banner(
                                            NoticeTone::InfoBlue,
                                            "Status",
                                            Some(msg.into()),
                                            cx,
                                        ))
                                    })
                                    .when_some(st.error_banner.clone(), |el, err| {
                                        el.child(notice_banner(
                                            NoticeTone::ErrorRed,
                                            "Action Blocked",
                                            Some(err.into()),
                                            cx,
                                        ))
                                    })
                                    .when_some(modal_el, |el, modal| el.child(modal))
                                    .child(content_el)
                                    .when_some(shared_list_el, |el, list| el.child(list)),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn on_private_funds_break_ui_mode_changed(
        &mut self,
        prev: BreakUiMode,
        next: BreakUiMode,
        cx: &mut Context<Self>,
    ) {
        if cx
            .try_global::<state::PrivateFundsUiRegistry>()
            .is_some_and(|g| g.0.windows.contains_key(&self.window_id))
        {
            self.pf_update(cx, |s| s.on_break_ui_mode_changed(prev, next));
        }
    }

    fn load_wallet_view<T: Send + 'static>(
        &self,
        kind: WalletRead,
        read: impl FnOnce(&DesktopService) -> Result<T, ServiceError> + Send + 'static,
        apply: impl FnOnce(&mut PrivateFundsUiState, T) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.break_ui_mode(cx) != BreakUiMode::Normal || self.service.is_fixture_mode() {
            return;
        }
        let request = with_window_state(cx, &self.window_id, |s| {
            if s.privacy_shield_hidden || s.wallet_views.pending.is_some() {
                return None;
            }
            match kind {
                WalletRead::Quote => {
                    s.clear_sign_plan
                        .as_ref()
                        .filter(|p| p.rail == PrivateFundsRailId::Overview)?;
                    s.wallet_views.quote = None;
                }
                WalletRead::Pool => s.wallet_views.pool = None,
                WalletRead::Vaults => {
                    s.wallet_views.vaults = None;
                    s.wallet_views.sweep = None;
                }
                WalletRead::Sweep(_) => s.wallet_views.sweep = None,
            }
            let seq = s.next_async_seq();
            s.wallet_views.pending = Some((kind, seq));
            s.error_banner = None;
            Some((
                s.ui_generation,
                seq,
                s.last_service_generation,
                s.last_policy_epoch,
            ))
        });
        let Some((ui_gen, seq, generation, epoch)) = request else {
            return;
        };
        cx.notify();
        let current = move |svc: &DesktopService| {
            svc.snapshot().is_ok_and(|s| {
                !s.locked
                    && !s.offline_session_enforced
                    && s.tor_available
                    && s.security_profile != SecurityProfile::LocalOnly
                    && s.service_generation == generation
                    && s.policy_epoch == epoch
            })
        };
        let svc = self.service.clone();
        let work = cx
            .background_executor()
            .spawn(async move { current(&svc).then(|| read(&svc)) });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                let valid = this.break_ui_mode(cx) == BreakUiMode::Normal && current(&this.service);
                let mut expiry = None;
                this.pf_update(cx, |s| {
                    if s.wallet_views.pending != Some((kind, seq)) {
                        return;
                    }
                    s.wallet_views.pending = None;
                    let Some(result) = result
                        .filter(|_| valid && s.ui_generation == ui_gen && !s.privacy_shield_hidden)
                    else {
                        s.clear_overview_data();
                        return;
                    };
                    match result {
                        Ok(value) => {
                            apply(s, value);
                            if kind == WalletRead::Quote
                                && let Some(plan) = s.clear_sign_plan.clone()
                            {
                                expiry = state::quote_expiry(&plan, s.wallet_views.quote.as_ref());
                                if expiry.is_some() {
                                    s.record_local_preview(&plan);
                                }
                            }
                        }
                        Err(err) => {
                            if kind == WalletRead::Quote {
                                s.discard_quote();
                            } else if matches!(kind, WalletRead::Sweep(_)) {
                                s.wallet_views.vaults = None;
                            }
                            s.set_error(err.to_string());
                        }
                    }
                });
                if let Some(deadline) = expiry {
                    Self::repaint_at_expiry(deadline, cx);
                }
            });
        })
        .detach();
    }

    fn repaint_at_expiry(deadline: chrono::DateTime<chrono::Utc>, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            let lifetime = (deadline - chrono::Utc::now()).to_std().unwrap_or_default();
            cx.background_executor().timer(lifetime).await;
            let _ = weak.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub(super) fn load_wallet_activity(&self, st: &PrivateFundsUiState, cx: &mut Context<Self>) {
        use state::ActivityLoad::*;
        let seq = with_window_state(cx, &self.window_id, |s| {
            let seq = s.next_async_seq();
            s.activity.load = Reading(seq);
            seq
        });
        let (generation, epoch) = (st.last_service_generation, st.last_policy_epoch);
        let service = self.service.clone();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { models::wallet_activity(&service) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let stale = this.pf_posture_stale(generation, epoch);
                this.pf_update(cx, |s| {
                    if matches!(s.activity.load, Reading(current) if current == seq) {
                        s.activity.load = match result {
                            Ok(rows) if !stale => Ready(rows.into()),
                            _ => Failed,
                        };
                    }
                });
            });
        })
        .detach();
    }

    pub(super) fn export_wallet_activity(&self, csv: String, cx: &mut Context<Self>) {
        use cloak_core::storage::{reject_symlink_path, set_owner_only_file_permissions};
        use std::io::Write;
        let (generation, epoch, ui) = with_window_state(cx, &self.window_id, |s| {
            (
                s.last_service_generation,
                s.last_policy_epoch,
                s.ui_generation,
            )
        });
        let picker = cx.prompt_for_new_path(&self.service.data_dir(), Some("wallet-activity.csv"));
        cx.spawn(async move |weak, cx| {
            let Ok(Ok(Some(path))) = picker.await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.pf_posture_stale(generation, epoch)
                    || this.break_ui_mode(cx) != BreakUiMode::Normal
                {
                    return;
                }
                this.pf_update(cx, |s| {
                    if s.ui_generation != ui
                        || s.privacy_shield_hidden
                        || s.overview_tab != state::OverviewTab::Activity
                    {
                        return;
                    }
                    let save = || -> std::io::Result<()> {
                        reject_symlink_path(&path)?;
                        let mut file = tempfile::NamedTempFile::new_in(
                            path.parent().unwrap_or(Path::new(".")),
                        )?;
                        set_owner_only_file_permissions(file.path())?;
                        file.write_all(csv.as_bytes())?;
                        file.persist_noclobber(&path)?;
                        Ok(())
                    };
                    match save() {
                        Ok(()) => s.set_status(
                            "Saved matching activity without addresses, hashes or memos.",
                        ),
                        Err(_) => s.set_error(
                            "Couldn’t save activity. Choose a new filename in a writable folder.",
                        ),
                    }
                });
            });
        })
        .detach();
    }

    pub(super) fn switch_private_rail(
        &mut self,
        target: PrivateFundsRailId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let win_id = self.window_id.clone();
        let prev = with_window_state(cx, &win_id, |s| s.active_rail);
        if prev != target {
            self.apply_rail_change_lifecycle(target, cx);
            self.active_review = None;
            self.refresh_all_stores(cx);
        }
        let sess = self.session.read(cx).clone();
        update_window_state(cx, &win_id, |s| {
            if prev != target {
                s.force_volatile_teardown(None, true);
                s.pending_input_sync = None;
                s.filter_query.clear();
                s.active_modal = ActivePrivateModal::None;
                s.status_banner = None;
                s.error_banner = None;
                s.mark_session_synced(&sess);
            }
            s.active_rail = target;
        });
        ensure_window_inputs(window, cx, &win_id);
        if prev != target {
            sync_inputs_for_rail(window, cx, &win_id, target);
        }
        cx.notify();
    }

    pub(super) fn lock_and_wipe_private_funds(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self
            .service
            .handle_lifecycle_event(LifecycleEvent::SessionLock);
        self.active_review = None;
        self.refresh_all_stores(cx);
        let sess = self.session.read(cx).clone();
        let win_id = self.window_id.clone();
        let active_rail = with_window_state(cx, &win_id, |s| {
            s.force_volatile_teardown(
                Some("Locked and wiped viewing keys, sensitive drafts, previews, and owned clipboard."),
                true,
            );
            s.pending_input_sync = None;
            s.mark_session_synced(&sess);
            s.active_rail
        });
        sync_inputs_for_rail(window, cx, &win_id, active_rail);
        cx.notify();
    }

    pub(super) fn check_offline_pack_installed(&self, pack_id: &str) -> bool {
        let snap = self.service.readonly_host_snapshot();
        if snap
            .offline_packs
            .iter()
            .any(|p| p.id == pack_id && p.total_files > 0 && p.installed_files >= p.total_files)
        {
            return true;
        }
        let Some(manifest) = std::env::current_exe()
            .ok()
            .and_then(|exe| locate_bundled_manifest(Some(&exe)))
        else {
            return false;
        };
        let node = if cfg!(windows) { "node.exe" } else { "node" };
        let zcash = if cfg!(windows) {
            "cloak-zcash-wallet.exe"
        } else {
            "cloak-zcash-wallet"
        };
        let aztec = if cfg!(windows) {
            "cloak-aztec-helper.exe"
        } else {
            "cloak-aztec-helper"
        };
        let required: &[&str] = match pack_id {
            "anon_funds_ppv2" => &[node, "worker/src/worker.mjs"],
            "anon_funds_zcash" => &[zcash],
            "anon_funds_aztec" => &[aztec],
            _ => return false,
        };
        let data_dir = self.service.data_dir();
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let mut bases = vec![
            data_dir.join("runtime-packs").join(pack_id),
            data_dir.join("packs").join(pack_id),
        ];
        if let Some(d) = exe_dir {
            bases.push(d.join("../Resources").join(pack_id));
            bases.push(d.join(pack_id));
        }
        bases.iter().any(|base| {
            required.iter().all(|rel| {
                let p = base.join(rel);
                std::fs::symlink_metadata(&p).is_ok_and(|m| {
                    !m.file_type().is_symlink() && m.file_type().is_file() && m.len() > 0
                }) && verify_sidecar_against_manifest(&p, &manifest).is_ok()
            })
        })
    }

    pub(super) fn run_pqai_offline_structural_check(&mut self, cx: &mut Context<Self>) {
        self.pf_update(cx, |s| {
            if s.pqai_devnet == PqaiDevnetChoice::DaisugiArchived {
                s.pqai_dry_run_note = Some(
                    "daisugi-devnet-0 is archived (read-only); select hegota-devnet-0 for checks."
                        .into(),
                );
                s.set_error("Archived devnet selected; dry-run structural check skipped.");
                return;
            }
            let lock_str = if PQAI_MAINNET_LOCKED {
                "Mainnet/Base/Sepolia compile-locked off"
            } else {
                "Mainnet audit override active"
            };
            s.pqai_dry_run_note = Some(format!(
                "Offline structural policy check OK: hegota-devnet-0 (Chain {HEGOTA_DEVNET_CHAIN_ID}), \
                 {lock_str}; no prover sidecar attached (zero broadcast)."
            ));
            s.set_status("PQAI offline structural policy verified (zero network I/O, zero broadcast).");
        });
    }

    /// Reconciles pending unknown-outcome items strictly against rail-matched durable
    /// `DesktopService` ledger receipts/holds. Never clears pending flags without verified settlement.
    pub(super) fn reconcile_private_rail_pending(
        &mut self,
        rail: PrivateFundsRailId,
        tx_ref: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let (is_prod, opted) = with_window_state(cx, &self.window_id, |s| {
            (
                s.monerium_env == MoneriumEnvChoice::Production,
                s.monerium_prod_opted_in,
            )
        });
        let posture = self
            .service
            .evaluate_rail_posture(rail, is_prod, opted, false);
        if !posture.network_allowed {
            self.pf_update(cx, |s| {
                s.set_error(format!(
                    "Cannot reconcile while offline, locked, or without Tor: {}",
                    posture.detail
                ));
            });
            return;
        }
        let snap = match self.service.snapshot() {
            Ok(s) => s,
            Err(err) => {
                self.pf_update(cx, |s| {
                    s.set_error(format!(
                        "Reconciliation blocked — could not read durable ledger: {err}"
                    ));
                });
                return;
            }
        };
        if snap.locked
            || snap.offline_session_enforced
            || snap.security_profile == SecurityProfile::LocalOnly
        {
            self.pf_update(cx, |s| {
                s.set_error("Reconciliation blocked while locked, Offline Session, or Local only.");
            });
            return;
        }

        let all_held_ops: BTreeSet<String> = snap
            .positions
            .iter()
            .flat_map(|p| p.holds.iter())
            .map(|h| h.operation_id.clone())
            .collect();
        let mut verified_settled_refs = BTreeSet::new();
        let mut rail_has_unresolved = false;
        for item in &snap.inbox {
            let Ok(proj) = self.service.open_owner_review(&item.proposal_id) else {
                continue;
            };
            if !proposal_matches_rail(&proj.plan, rail) {
                continue;
            }
            let Some(op) = proj.operation else {
                continue;
            };
            let still_held = op
                .attempt_id
                .as_ref()
                .is_some_and(|aid| all_held_ops.contains(aid));
            let settled = matches!(
                op.execution_stage.as_str(),
                "confirmed" | "reverted_with_fees"
            ) && !still_held
                && !op.transactions.is_empty()
                && op.transactions.iter().all(|tx| {
                    tx.receipt_verified
                        && matches!(tx.status, TxStatus::Confirmed | TxStatus::RevertedWithFees)
                });
            if settled {
                for tx in &op.transactions {
                    verified_settled_refs.insert(tx.tx_ref.clone());
                }
            } else if still_held
                || matches!(
                    op.execution_stage.as_str(),
                    "outcome_unknown" | "reorged_missing" | "submitted" | "dispatch_claimed"
                )
            {
                rail_has_unresolved = true;
            }
        }

        let req_ref = tx_ref.filter(|r| !r.is_empty());
        self.pf_update(cx, |s| match rail {
            PrivateFundsRailId::PrivacyPoolsV2 => {
                let matched = match req_ref {
                    Some(r) => verified_settled_refs.contains(r),
                    None => !verified_settled_refs.is_empty(),
                };
                if matched && !rail_has_unresolved {
                    s.ppv2_unknown_outcome_pending = false;
                    s.set_status("Privacy Pools v2 pending exit verified settled in durable ledger.");
                } else {
                    s.set_error(
                        "Cannot mark Privacy Pools v2 pending exit settled: no verified custody \
                         sidecar receipt confirmed settlement in the durable ledger. Pending guard \
                         remains active to prevent duplicate exits; verify receipt over Tor first.",
                    );
                }
            }
            PrivateFundsRailId::Zcash => {
                if let Some(target_ref) = req_ref {
                    if verified_settled_refs.contains(target_ref) {
                        s.zcash_unknown_outcome_txs.retain(|tx| tx != target_ref);
                        if s.zcash_unknown_outcome_txs.is_empty() {
                            s.set_status(
                                "Zcash pending transaction verified settled in durable ledger.",
                            );
                        } else {
                            let rem = s.zcash_unknown_outcome_txs.len();
                            s.set_status(format!(
                                "Verified Zcash tx {target_ref} settled; {rem} pending tx(s) remain protected."
                            ));
                        }
                    } else {
                        s.set_error(format!(
                            "Cannot mark Zcash tx {target_ref} settled: no verified custody \
                             sidecar receipt confirmed block inclusion in the durable ledger. \
                             Pending holds remain protected."
                        ));
                    }
                    return;
                }
                let before = s.zcash_unknown_outcome_txs.len();
                s.zcash_unknown_outcome_txs
                    .retain(|tx| !verified_settled_refs.contains(tx));
                let cleared = before.saturating_sub(s.zcash_unknown_outcome_txs.len());
                if cleared > 0 && s.zcash_unknown_outcome_txs.is_empty() {
                    s.set_status("Zcash pending transaction verified settled in durable ledger.");
                } else if cleared > 0 {
                    let rem = s.zcash_unknown_outcome_txs.len();
                    s.set_status(format!(
                        "Verified {cleared} settled Zcash tx(s); {rem} pending tx(s) remain protected until confirmed."
                    ));
                } else {
                    s.set_error(
                        "Cannot mark Zcash pending transaction(s) settled: no verified custody \
                         sidecar receipt confirmed block inclusion in the durable ledger. Pending \
                         holds remain protected; attach pinned cloak-zcash-wallet over Tor first.",
                    );
                }
            }
            _ => {
                s.set_error(format!(
                    "Cannot mark {} item reconciled: no verified custody sidecar receipt confirmed \
                     settlement in the durable ledger.",
                    rail.spec().short_label
                ));
            }
        });
    }

    pub(super) fn stage_rail_clear_sign(
        &mut self,
        spec: RailClearSignSpec,
        effect: Option<StagedConfirmEffect>,
        cx: &mut Context<Self>,
    ) {
        let rev = with_window_state(cx, &self.window_id, |s| {
            s.clear_sign_revision = s.clear_sign_revision.saturating_add(1);
            s.clear_sign_revision
        });
        let value_wei_dec = resolve_rail_value_wei_dec(&spec);
        let (token_symbol, token_decimals) = match spec.token {
            Some((sym, dec)) => (Some(sym), Some(dec)),
            None => (None, None),
        };
        let req = PrivateClearSignRequest {
            rail: spec.rail,
            operation_kind: spec.op_kind.into(),
            headline: spec.headline,
            chain_id: spec.chain_id,
            is_mainnet: spec.is_mainnet,
            production_opted_in: spec.production_opted_in,
            target_address: spec.target_address,
            value_wei_dec,
            calldata_hex: spec.calldata_hex,
            token_symbol,
            token_decimals,
            amount_display: spec.amount_display,
            disclosure_note: spec.disclosure_note.into(),
            safe_tx: spec.safe_tx,
            requested_micro_usd: spec.requested_micro_usd,
            revision: rev,
        };
        self.open_clear_sign_plan(&req, effect, cx);
    }

    pub(super) fn open_clear_sign_plan(
        &mut self,
        req: &PrivateClearSignRequest,
        effect: Option<StagedConfirmEffect>,
        cx: &mut Context<Self>,
    ) {
        let res = self.service.build_private_clear_sign_review(req);
        if let Ok(plan) = &res
            && plan.rail == PrivateFundsRailId::Overview
            && let Some(deadline) = state::quote_expiry(plan, None)
        {
            // Repaint at expiry. Session sync checks the current plan, including any replacement.
            Self::repaint_at_expiry(deadline, cx);
        }
        self.pf_update(cx, |s| match res {
            Ok(plan) => {
                let rev = plan.revision;
                s.discard_quote();
                if plan.rail == PrivateFundsRailId::Overview && self.service.is_fixture_mode() {
                    s.record_local_preview(&plan);
                }
                s.clear_sign_plan = Some(plan);
                s.clear_sign_acks.clear();
                s.clear_sign_mutated_banner = None;
                s.clear_sign_dry_run_confirmed = false;
                s.staged_effect = effect.map(|e| (rev, e));
                s.error_banner = None;
                s.active_modal = ActivePrivateModal::ClearSign;
                s.pending_modal_focus = true;
            }
            Err(err) => {
                s.discard_quote();
                s.staged_effect = None;
                s.error_banner = Some(err.to_string());
            }
        });
    }

    pub(super) fn handle_rail_row_action(
        &mut self,
        rail: PrivateFundsRailId,
        action_label: &str,
        payload: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (rail, action_label) {
            (PrivateFundsRailId::GnosisVpn, "Select Exit") => {
                self.pf_update(cx, |s| {
                    s.gnosis_selected_dest = payload.to_owned();
                    s.invalidate_clear_sign("HOPR exit destination changed — re-stage review.");
                    s.set_status(format!("Selected HOPR exit destination {payload}."));
                });
            }
            (PrivateFundsRailId::PqaiEthereum, "Dry-Run") => {
                self.run_pqai_offline_structural_check(cx);
            }
            (_, "Reconcile") => {
                self.reconcile_private_rail_pending(rail, Some(payload), cx);
            }
            _ => {
                self.pf_update(cx, |s| {
                    s.set_status(format!(
                        "{}: {action_label} ({payload}) requires an attached verified custody sidecar.",
                        rail.spec().short_label
                    ));
                });
            }
        }
    }
}

fn resolve_rail_value_wei_dec(spec: &RailClearSignSpec) -> String {
    if let Some(raw) = spec.value_wei_dec.as_deref().map(str::trim)
        && !raw.is_empty()
    {
        return raw.to_owned();
    }
    if let Some(stx) = spec.safe_tx.as_ref() {
        let raw = stx.value_wei.trim();
        if !raw.is_empty() {
            return raw.to_owned();
        }
    }
    if spec.token.is_none()
        && let Some(wei) = parse_native_wei_from_display(&spec.amount_display)
    {
        return wei;
    }
    "0".to_owned()
}

fn native_unit_decimals(unit: &str) -> Option<u8> {
    match unit.to_ascii_uppercase().as_str() {
        "ETH" | "XDAI" | "POL" | "MATIC" => Some(18),
        "GWEI" => Some(9),
        "WEI" => Some(0),
        _ => None,
    }
}

fn mentions_native_unit(display: &str) -> bool {
    display
        .split(|c: char| !c.is_ascii_alphabetic())
        .any(|word| native_unit_decimals(word).is_some())
}

fn parse_native_wei_from_display(display: &str) -> Option<String> {
    let mut parts = display.split_whitespace();
    if let (Some(raw_num), Some(raw_unit), None) = (parts.next(), parts.next(), parts.next())
        && let Some(decimals) = native_unit_decimals(raw_unit)
    {
        return Some(match parse_checked_decimal(raw_num, decimals) {
            Ok(u) => u.to_dec_string(),
            Err(_) => format!("invalid-amount:{display}"),
        });
    }
    mentions_native_unit(display).then(|| format!("invalid-amount:{display}"))
}

fn proposal_matches_rail(plan: &ReviewPlanV1, rail: PrivateFundsRailId) -> bool {
    let op = plan.operation_kind.to_ascii_lowercase();
    let caip2 = plan.chain_context.caip2.to_ascii_lowercase();
    match rail {
        PrivateFundsRailId::PrivacyPoolsV2 => op.starts_with("ppv2."),
        PrivateFundsRailId::Zcash => op.starts_with("zcash.") || caip2.starts_with("zcash:"),
        _ => op.starts_with(rail.key()),
    }
}
