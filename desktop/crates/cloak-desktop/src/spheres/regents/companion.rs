//! Regents Account (OAuth PKCE + Techtree deliveries), Regents Agents (SIWA) modal,
//! and Phone Companion (`cloak-handoff` sidecar + shared `cloak-ui-kit` QR widget
//! + `aztec-zktls` Revolut handoff queue).

use super::schema::{
    AztecHandoffQRCodec, AztecZkTlsStatus, CLOAK_HANDOFF_BONJOUR_SERVICE,
    CLOAK_HANDOFF_CAPABILITIES, CLOAK_HANDOFF_DEFAULT_PORT, PkceDeviceLinkState,
    regents_online_allowed,
};
use super::state::RegentsWorkbenchView;
use crate::state::{AppSession, CloakSphere};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{
    Btn, NoticeTone, QrMatrix, act_btn, action_row, banner, btn, btn_pair, col, end_truncate,
    grouped_rows, human_plural, input_bar, kv_sub, middle_truncate, modal_frame, muted_card_box,
    padded_notice, pick, qr_code_card, quiet_value, row_sub, row_wrap, section_heading_xs,
    section_sub, switch_row, v_btn, v_choice, v_ghost, v_primary, v_row_btn,
};
use gpui_kit::component::{ActiveTheme as _, button::Button, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::sync::Arc;

fn format_countdown_secs(rem: i64) -> String {
    let c = rem.max(0);
    format!("{}m {:02}s", c / 60, c % 60)
}

fn qr_detail_row(
    row_id: Option<&'static str>,
    qr: (impl Into<ElementId>, Option<Arc<QrMatrix>>, f32),
    text: (impl Into<SharedString>, Option<SharedString>, &str),
    actions: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let row = h_flex()
        .px_3()
        .py_2()
        .gap_3()
        .items_center()
        .flex_wrap()
        .child(qr_code_card(qr.0, qr.1, qr.2, cx))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(160.))
                .gap_1p5()
                .child(section_heading_xs(text.0))
                .when_some(text.1, |c, m| c.child(quiet_value(m, cx)))
                .child(quiet_value(middle_truncate(text.2, 56), cx))
                .child(actions),
        );
    match row_id {
        Some(id) => row.id(id).py_2p5().into_any_element(),
        None => row.into_any_element(),
    }
}

impl RegentsWorkbenchView {
    fn copy_link_btn(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        url: String,
        notice: &'static str,
        cx: &mut Context<Self>,
    ) -> Button {
        v_ghost(
            id,
            label,
            move |t, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                t.status_notice = Some(notice.into());
                cx.notify();
            },
            cx,
        )
    }

    pub(crate) fn render_regents_account_card(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let allowed = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        let now = chrono::Utc::now().timestamp();
        let connected = matches!(self.account_state, PkceDeviceLinkState::Connected { .. });
        let mut acct_rows: Vec<AnyElement> = vec![switch_row(
            "Route Regents lookups & SIWA over Tor",
            "Optional Tor circuit for regents.sh public reads & SIWA RFC 9421 checks. \
             While on, direct-HTTPS Regents Account / Techtree order sync is blocked \
             (zero clearnet bypass).",
            ("regents-tor-switch", self.regents_via_tor, sess.locked),
            cx.listener(|this, v: &bool, _, cx| {
                if !this.service.snapshot().is_ok_and(|s| !s.locked) {
                    return;
                }
                this.regents_via_tor = *v;
                this.invalidate_in_flight();
                this.siwa_abort.abort_now();
                this.siwa_gen = this.siwa_gen.saturating_add(1);
                this.siwa_busy = false;
                if *v {
                    this.cancel_account_and_order_ops_for_tor();
                }
                cx.notify();
            }),
            cx,
        )];
        match &self.account_state {
            PkceDeviceLinkState::Disconnected => acct_rows.push(v_row_btn(
                "Link Regents Account",
                "Not connected · Single-use RFC 7636 PKCE S256 + Ed25519 device link",
                (
                    "regents-start-pkce",
                    pick(
                        self.account_busy,
                        "Starting Link…",
                        "Connect Regents Account…",
                    ),
                    Btn::Primary,
                    !allowed || sess.locked || self.account_busy || self.regents_via_tor,
                ),
                |t, cx| t.start_pkce_device_link(cx),
                cx,
            )),
            PkceDeviceLinkState::Pending {
                link_id,
                short_code,
                qr_url,
                expires_at_unix,
                poll_interval_secs,
            } => {
                let rem = expires_at_unix - now;
                let sub = if rem > 0 {
                    format!(
                        "Code {short_code} · Link {} · Expires in {} · Polling every {poll_interval_secs}s",
                        middle_truncate(link_id, 18),
                        format_countdown_secs(rem),
                    )
                } else {
                    "PKCE challenge expired — cancel and start a fresh link.".into()
                };
                acct_rows.push(v_row_btn(
                    format!("Approve Regents Link ({short_code})"),
                    sub,
                    ("regents-cancel-pkce", "Cancel", Btn::Ghost, false),
                    |t, cx| t.cancel_pkce_device_link(cx),
                    cx,
                ));
                if rem > 0 {
                    let copy = self.copy_link_btn(
                        "regents-copy-pkce-url",
                        "Copy Link",
                        qr_url.clone(),
                        "Copied PKCE device link to clipboard.",
                        cx,
                    );
                    acct_rows.push(qr_detail_row(
                        None,
                        ("regents-pkce-qr-card", self.pkce_qr_matrix.clone(), 148.0),
                        ("Scan with Regents Mobile or open in browser", None, qr_url),
                        copy,
                        cx,
                    ));
                }
            }
            PkceDeviceLinkState::Connected {
                device_id,
                account_label,
                linked_wallet_count,
                linked_device_count,
                ..
            } => {
                acct_rows.push(row_sub(
                    format!("Connected: {account_label}"),
                    format!(
                        "Device {} · {} · {} (read-only)",
                        middle_truncate(device_id, 18),
                        human_plural(*linked_device_count, "device", "devices"),
                        human_plural(*linked_wallet_count, "linked wallet", "linked wallets"),
                    ),
                    btn_pair(
                        v_btn(
                            "regents-refresh-orders-acct",
                            pick(self.orders_busy, "Syncing…", "Refresh Orders"),
                            Btn::Ghost,
                            !allowed || sess.locked || self.orders_busy || self.regents_via_tor,
                            |t, cx| t.refresh_techtree_orders(cx),
                            cx,
                        ),
                        v_btn(
                            "regents-disconnect-acct",
                            pick(self.account_busy, "Disconnecting…", "Disconnect"),
                            Btn::Danger,
                            sess.locked || self.account_busy,
                            |t, cx| t.disconnect_regents_account(cx),
                            cx,
                        ),
                    ),
                    cx,
                ));
            }
        }

        let mut order_rows = vec![row_sub(
            "Techtree Skill & Environment Uplift Orders",
            "Live authenticated orders from regents.sh with verified SHA-256 .tar.gz downloads.",
            btn_pair(
                quiet_value(
                    human_plural(self.techtree_orders.len(), "order", "orders"),
                    cx,
                ),
                v_btn(
                    "regents-refresh-orders",
                    pick(self.orders_busy, "Syncing…", "Sync Live Orders"),
                    Btn::Ghost,
                    !allowed
                        || sess.locked
                        || !connected
                        || self.orders_busy
                        || self.regents_via_tor,
                    |t, cx| t.refresh_techtree_orders(cx),
                    cx,
                ),
            ),
            cx,
        )];
        for order in &self.techtree_orders {
            let oid = order.id.clone();
            let sub = match (&order.verified_saved_path, &order.package_sha256) {
                (Some(path), Some(sha)) => format!(
                    "{} · {} · Verified {}… -> {}",
                    order.payment_rail,
                    order.verdict,
                    sha.chars().take(10).collect::<String>(),
                    middle_truncate(path, 34)
                ),
                _ => format!("{} · {}", order.payment_rail, order.verdict),
            };
            let right = if order.package_ready {
                v_primary(
                    format!("tt-download-{}", order.id),
                    pick(self.orders_busy, "Downloading…", "Download & Verify"),
                    !allowed || sess.locked || self.orders_busy || self.regents_via_tor,
                    move |t, cx| t.verify_and_download_techtree_order(&oid, cx),
                    cx,
                )
                .into_any_element()
            } else {
                quiet_value(order.verdict.clone(), cx).into_any_element()
            };
            order_rows.push(row_sub(order.title.clone(), sub, right, cx));
        }

        col()
            .id("regents-account-card")
            .child(section_sub(
                "Regents Account & Techtree Deliveries",
                "OAuth PKCE device link across web and Regents Mobile. Local AI, Library, \
                 Anonymous Cloud, and local wallets need no account.",
                cx,
            ))
            .when(!allowed, |el| {
                el.child(banner(
                    NoticeTone::SecurityOrange,
                    "Regents Account network sync paused by global privacy mode",
                    "Switch global Settings to Cloud allowed (with Offline Session off) to link an account or download Techtree packages.",
                    cx,
                ))
            })
            .child(grouped_rows("regents-acct-group", acct_rows, cx))
            .child(grouped_rows("regents-techtree-orders", order_rows, cx))
    }

    fn build_companion_status_rows(
        &self,
        sess: &AppSession,
        online: bool,
        now: i64,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let comp = &self.companion;
        let has_bin = comp.sidecar_path.is_some();
        let persisted = comp.bridge.has_persisted_pairing();
        let can_pair = has_bin && online && !sess.locked && comp.busy.is_none();

        let title = if !has_bin {
            "Phone Companion sidecar not installed".to_owned()
        } else if let Some(b) = comp.busy {
            b.to_owned()
        } else if let Some(p) = &comp.pending_device {
            format!("Pairing request waiting: {p}")
        } else if !comp.devices.is_empty() {
            format!(
                "Paired ({})",
                human_plural(comp.devices.len(), "device", "devices")
            )
        } else if let Some(d) = &comp.paired_device {
            format!("Paired: {d}")
        } else if persisted {
            "Saved phone pairing on disk (click Refresh to connect)".to_owned()
        } else {
            "Ready to pair (no phone paired yet)".to_owned()
        };
        let sub = if !has_bin {
            "Build `handoff` (`cloak-handoff`) or install a signed Cloak bundle to enable LAN/Tailscale phone pairing.".to_owned()
        } else if !online {
            "Paused by Local only, Anonymous cloud, or Offline Session (sidecar stopped)."
                .to_owned()
        } else {
            format!(
                "LAN {} · Failover {} · FP {} · {}",
                comp.lan_origin.as_deref().unwrap_or("detecting on check"),
                comp.tailscale_origin.as_deref().unwrap_or("none"),
                comp.fingerprint.as_deref().unwrap_or("pending"),
                end_truncate(CLOAK_HANDOFF_CAPABILITIES, 42)
            )
        };
        let hdr_btns = row_wrap()
            .gap_1()
            .child(v_btn(
                "phone-refresh-status",
                "Refresh",
                Btn::Ghost,
                !can_pair,
                |t, cx| t.refresh_companion_status(false, cx),
                cx,
            ))
            .child(v_primary(
                "phone-create-qr",
                pick(comp.invite.is_some(), "Regenerate QR", "Prepare 5m QR"),
                !can_pair,
                |t, cx| t.start_companion_pairing_invite(cx),
                cx,
            ));
        let mut rows: Vec<AnyElement> = vec![row_sub(title, sub, hdr_btns, cx)];

        if let Some(err) = &comp.error {
            rows.push(padded_notice(
                NoticeTone::ErrorRed,
                "Phone Companion Error",
                Some(err.clone().into()),
                cx,
            ));
        }

        if let Some(inv) = &comp.invite {
            let rem = inv.expires_at_unix - now;
            if rem <= 0 {
                let acts = btn_pair(
                    v_primary(
                        "phone-regen-expired-qr",
                        "Regenerate",
                        !can_pair,
                        |t, cx| t.start_companion_pairing_invite(cx),
                        cx,
                    ),
                    v_ghost(
                        "phone-clear-qr",
                        "Cancel",
                        |t, cx| t.cancel_companion_invite(cx),
                        cx,
                    ),
                );
                rows.push(row_sub(
                    "Pairing QR Expired",
                    "This 5-minute pairing invitation expired. Generate a fresh QR to pair your \
                     phone.",
                    acts,
                    cx,
                ));
            } else {
                let pin = inv
                    .spki_pin
                    .as_deref()
                    .map(|p| format!(" · TLS pin {}…", p.chars().take(12).collect::<String>()))
                    .unwrap_or_default();
                let addr = inv
                    .lan_origin
                    .as_deref()
                    .or(inv.tailscale_origin.as_deref())
                    .unwrap_or("LAN");
                let qr_acts = row_wrap()
                    .gap_1()
                    .child(v_ghost(
                        "phone-copy-qr-link",
                        "Copy Pairing Link",
                        |t, cx| t.copy_companion_invite_url(cx),
                        cx,
                    ))
                    .child(v_btn(
                        "phone-regen-qr",
                        "Regenerate",
                        Btn::Ghost,
                        !can_pair,
                        |t, cx| t.start_companion_pairing_invite(cx),
                        cx,
                    ))
                    .child(v_ghost(
                        "phone-clear-qr",
                        "Cancel",
                        |t, cx| t.cancel_companion_invite(cx),
                        cx,
                    ));
                rows.push(qr_detail_row(
                    Some("phone-companion-qr-panel"),
                    ("phone-companion-qr-canvas", inv.qr_matrix.clone(), 196.0),
                    (
                        format!(
                            "5-Minute Pairing QR · Expires in {}",
                            format_countdown_secs(rem)
                        ),
                        Some(format!("{addr}{pin} · Single-use invitation").into()),
                        &inv.url,
                    ),
                    qr_acts,
                    cx,
                ));
            }
        }

        if let Some(pending) = &comp.pending_device {
            let req = comp
                .pending_request_id
                .as_deref()
                .map(|r| middle_truncate(r, 18))
                .unwrap_or_else(|| "pending".into());
            let acts = btn_pair(
                v_primary(
                    "phone-approve-pending",
                    "Allow",
                    !can_pair,
                    |t, cx| t.resolve_pending_companion_device(true, cx),
                    cx,
                ),
                v_btn(
                    "phone-deny-pending",
                    "Deny",
                    Btn::Ghost,
                    !can_pair,
                    |t, cx| t.resolve_pending_companion_device(false, cx),
                    cx,
                ),
            );
            rows.push(row_sub(
                format!("Pending Phone Request: {pending}"),
                format!(
                    "Request ID {req} · Verify device name matches your phone before allowing."
                ),
                acts,
                cx,
            ));
        }

        let unpair_dis = sess.locked || comp.busy.is_some();
        for dev in &comp.devices {
            let did = dev.id.clone();
            let caps_txt = if dev.capabilities.is_empty() {
                "standard".to_owned()
            } else {
                end_truncate(&dev.capabilities.join(", "), 44)
            };
            let short_id: String = dev.id.chars().take(8).collect();
            let kind = pick(dev.device_kind.is_empty(), "phone", &dev.device_kind);
            rows.push(v_row_btn(
                format!("{} ({kind})", dev.name),
                format!(
                    "ID {} · {caps_txt} · key={}",
                    middle_truncate(&dev.id, 16),
                    pick(dev.has_public_key, "pinned", "token")
                ),
                (
                    format!("phone-unpair-{short_id}"),
                    "Unpair",
                    Btn::Ghost,
                    unpair_dis,
                ),
                move |t, cx| t.unpair_companion_device(Some(did.clone()), cx),
                cx,
            ));
        }
        if comp.devices.is_empty() && (comp.paired_device.is_some() || persisted) {
            rows.push(v_row_btn(
                "Paired Companion Session",
                "Disconnect removes the paired phone token from the encrypted companion store.",
                ("phone-unpair-all", "Unpair", Btn::Ghost, unpair_dis),
                |t, cx| t.unpair_companion_device(None, cx),
                cx,
            ));
        }

        rows.push(action_row(
            "Guardian Vault Encrypted Backup",
            pick(
                self.guardian_vault_staged,
                "Encrypted wallet backup staged for paired phone (plaintext keys stay local).",
                "No encrypted backup staged yet (plaintext keys never leave desktop).",
            ),
            (
                "phone-guardian-open",
                "Stage Backup…",
                Btn::Ghost,
                sess.locked,
            ),
            cx.listener(|this, _, window, cx| {
                this.guardian_modal_open = !this.guardian_modal_open;
                if !this.guardian_modal_open
                    && let Some(inp) = &this.guardian_pass_input
                {
                    inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                }
                cx.notify();
            }),
            cx,
        ));
        if self.guardian_modal_open {
            rows.push(
                input_bar(
                    "guardian-pass-input",
                    self.guardian_pass_input.as_ref(),
                    btn(
                        "guardian-stage-confirm",
                        "Validate Passphrase",
                        Btn::Primary,
                        sess.locked,
                        cx.listener(|this, _, w, cx| this.stage_guardian_vault_backup(w, cx)),
                    ),
                )
                .px_3()
                .py_2()
                .into_any_element(),
            );
        }

        rows.push(kv_sub(
            "Cloak Mesh Peers (Pinned TLS SPKI + Ed25519)",
            "Remote GPU hosts pinned via 64-hex SPKI SHA-256 and Ed25519 public key.",
            human_plural(self.mesh_peers.len(), "mesh peer", "mesh peers"),
            cx,
        ));
        for peer in &self.mesh_peers {
            let pid = peer.id.clone();
            let state = pick(!online, "Paused", pick(peer.enabled, "Ready", "Disabled"));
            rows.push(v_row_btn(
                format!("{} ({})", peer.name, peer.id),
                format!(
                    "{} · spki:{}… · ed25519:{}… · {state}",
                    peer.base_url,
                    &peer.spki_sha256_pin[..12.min(peer.spki_sha256_pin.len())],
                    &peer.ed25519_pubkey_hex[..12.min(peer.ed25519_pubkey_hex.len())]
                ),
                (
                    format!("mesh-unpair-{}", peer.id),
                    "Remove",
                    Btn::Ghost,
                    sess.locked,
                ),
                move |t, cx| t.unpair_mesh_peer(&pid, cx),
                cx,
            ));
        }
        rows
    }

    fn build_aztec_queue_rows(
        &self,
        sess: &AppSession,
        is_macos: bool,
        now: i64,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let sum = self.aztec_companion_summary(sess);
        let can_net = !sess.locked
            && !sess.offline_session_enforced
            && sess.security_profile != SecurityProfile::LocalOnly
            && sess.tor_available;
        let hdr_right = row_wrap()
            .gap_1()
            .child(quiet_value(
                human_plural(
                    sum.pending_handoff_count,
                    "active handoff",
                    "active handoffs",
                ),
                cx,
            ))
            .child(v_btn(
                "aztec-create-handoff",
                "New Intent",
                Btn::Ghost,
                !can_net,
                |t, cx| t.create_aztec_zktls_handoff(cx),
                cx,
            ));
        let mut rows: Vec<AnyElement> = vec![row_sub(
            format!(
                "aztec-zktls Revolut Handoff Queue ({}{})",
                sum.network,
                pick(sum.is_preview_network, " · Preview", "")
            ),
            format!(
                "Status: {} · Tor: {} · PXE ready: {} · Revolut rail: {} · {}",
                sum.status,
                sum.tor_posture,
                sum.pxe_ready,
                sum.revolut_rail_enabled,
                sum.shielded_balance_text
                    .as_deref()
                    .unwrap_or("No active shielded balance")
            ),
            hdr_right,
            cx,
        )];

        for h in &self.aztec_handoffs {
            let eff = h.effective_status(now);
            let (sid, sid_p, sid_d, sid_q) = (
                h.session_id.clone(),
                h.session_id.clone(),
                h.session_id.clone(),
                h.session_id.clone(),
            );
            let valid_url = h
                .qr_url
                .as_deref()
                .filter(|u| AztecHandoffQRCodec::parse_url(u).is_some())
                .map(str::to_owned);
            let cached_qr = self
                .expanded_aztec_qr
                .as_ref()
                .filter(|(id, _)| id == &h.session_id)
                .map(|(_, m)| Arc::clone(m));
            let staged = self.staged_aztec_ids.contains(&h.session_id);
            let can_proof =
                eff == AztecZkTlsStatus::IntentReady && !h.local_proof_verified && can_net;
            let can_approve = eff == AztecZkTlsStatus::AwaitingDesktopApproval
                && h.local_proof_verified
                && !staged
                && can_net
                && is_macos;
            let proof_note = h
                .proof_commitment
                .as_deref()
                .map(|p| format!("proof {}", middle_truncate(p, 18)))
                .unwrap_or_else(|| "awaiting mobile zkTLS proof".into());
            let actions = if !eff.is_terminal() {
                let qr_open = cached_qr.is_some();
                row_wrap()
                    .gap_1()
                    .when_some(valid_url.clone(), |r, u| {
                        r.child(v_ghost(
                            format!("aztec-qr-toggle-{}", h.session_id),
                            pick(qr_open, "Hide QR", "Show QR"),
                            move |t, cx| t.toggle_aztec_qr(sid_q.clone(), &u, cx),
                            cx,
                        ))
                    })
                    .when(!h.local_proof_verified, |r| {
                        r.child(v_btn(
                            format!("aztec-proof-{}", h.session_id),
                            "Stage Proof",
                            Btn::Ghost,
                            !can_proof,
                            move |t, cx| t.submit_aztec_zktls_proof(&sid_p, cx),
                            cx,
                        ))
                    })
                    .child(v_primary(
                        format!("aztec-approve-{}", h.session_id),
                        pick(staged, "Staged", "Stage Settlement"),
                        !can_approve,
                        move |t, cx| t.reconcile_aztec_handoff(&sid, true, cx),
                        cx,
                    ))
                    .child(v_btn(
                        format!("aztec-decline-{}", h.session_id),
                        "Decline",
                        Btn::Ghost,
                        sess.locked,
                        move |t, cx| t.reconcile_aztec_handoff(&sid_d, false, cx),
                        cx,
                    ))
                    .into_any_element()
            } else {
                quiet_value(eff.display_label(), cx).into_any_element()
            };
            rows.push(row_sub(
                format!(
                    "{} ({})",
                    h.expected_amount_display,
                    h.revolut_revtag.as_deref().unwrap_or("Revolut")
                ),
                format!(
                    "{} · {} · rev {} · {proof_note} · {}",
                    h.zk_tls_scheme.display_label(),
                    pick(staged, "Preview Staged", eff.display_label()),
                    h.revision,
                    h.aztec_recipient_short.as_deref().unwrap_or("no recipient")
                ),
                actions,
                cx,
            ));
            if let Some(qr_matrix) = cached_qr
                && !eff.is_terminal()
                && let Some(qr_url) = valid_url
            {
                let copy = self.copy_link_btn(
                    format!("aztec-copy-qr-{}", h.session_id),
                    "Copy Handoff Link",
                    qr_url.clone(),
                    "Copied aztec-zktls handoff link.",
                    cx,
                );
                rows.push(qr_detail_row(
                    None,
                    (
                        format!("aztec-qr-canvas-{}", h.session_id),
                        Some(qr_matrix),
                        156.0,
                    ),
                    ("aztec-zktls Mobile Handoff QR", None, &qr_url),
                    copy,
                    cx,
                ));
            }
        }
        rows
    }

    pub(crate) fn render_phone_companion_card(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let caps = self.service.platform_capabilities();
        let online = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        let now = chrono::Utc::now().timestamp();
        let comp_rows = self.build_companion_status_rows(sess, online, now, cx);
        let aztec_rows = self.build_aztec_queue_rows(sess, caps.os == "macos", now, cx);
        col()
            .id("regents-phone-companion-card")
            .child(section_sub(
                "Phone Companion (cloak-handoff) & aztec-zktls Revolut Queue",
                format!(
                    "Bonjour {CLOAK_HANDOFF_BONJOUR_SERVICE} (port {CLOAK_HANDOFF_DEFAULT_PORT}) \
                     · iOS (29229ad8) & Android (75f398ec)."
                ),
                cx,
            ))
            .when(caps.os != "macos", |el| {
                el.child(banner(
                    NoticeTone::Neutral,
                    "Aztec Revolut zkTLS handoffs are preview-only on Windows/Linux until the runtime pack ships",
                    format!(
                        "Running on {}/{}. Phone Companion LAN/Tailscale pairing, Guardian Vault, \
                         and Mesh peers work cross-platform.",
                        caps.os, caps.arch
                    ),
                    cx,
                ))
            })
            .child(grouped_rows("phone-companion-status-group", comp_rows, cx))
            .child(grouped_rows("aztec-zktls-queue-group", aztec_rows, cx))
    }

    pub(crate) fn render_agents_modal(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let online = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        let has_code = self
            .siwa_code_input
            .as_ref()
            .is_some_and(|i| !i.read(cx).value().trim().is_empty());
        let selected = self
            .selected_siwa_id
            .as_deref()
            .and_then(|id| self.siwa_agents.iter().find(|a| a.agent_id == id));

        modal_frame(
            "regents-agents-modal",
            "Regents Agents (SIWA)",
            Some("Create local identities offline or pair with your Regents account.".into()),
            "agents-modal-done",
            cx.listener(|this, _, w, cx| {
                this.close_agents_modal(w, cx);
                cx.notify();
            }),
            cx,
        )
        .border_color(rgb(NoticeTone::InfoBlue.border_hex(cx.theme().is_dark())))
        .child(if self.siwa_agents.is_empty() {
            quiet_value("No local SIWA identities found in this profile yet.", cx)
                .into_any_element()
        } else {
            row_wrap()
                .w_full()
                .children(self.siwa_agents.iter().map(|a| {
                    let aid = a.agent_id.clone();
                    let short = end_truncate(&a.name, 32);
                    let lbl = if a.paired {
                        format!("{short} · Paired")
                    } else {
                        short
                    };
                    v_choice(
                        format!("siwa-select-{}", a.agent_id),
                        lbl,
                        self.selected_siwa_id.as_deref() == Some(a.agent_id.as_str()),
                        move |t, cx| {
                            t.selected_siwa_id = Some(aid.clone());
                            cx.notify();
                        },
                        cx,
                    )
                }))
                .into_any_element()
        })
        .when_some(selected, |el, a| {
            el.child(
                muted_card_box("siwa-selected-agent-panel", cx)
                    .p_2p5()
                    .gap_1()
                    .child(section_heading_xs(format!(
                        "{} · {} · {}",
                        a.name,
                        a.status,
                        pick(a.paired, "Pairing recorded", "On this device")
                    )))
                    .child(quiet_value(
                        format!(
                            "{} · {}",
                            middle_truncate(&a.address, 18),
                            a.active_grants_summary
                        ),
                        cx,
                    ))
                    .child(v_btn(
                        "siwa-check-status-btn",
                        pick(self.siwa_busy, "Checking…", "Check Remote SIWA Status"),
                        Btn::Ghost,
                        !online || sess.locked || self.siwa_busy,
                        |t, cx| t.check_selected_siwa_status(cx),
                        cx,
                    )),
            )
        })
        .child(input_bar(
            "siwa-agent-name-input",
            self.siwa_name_input.as_ref(),
            btn(
                "siwa-create-agent-btn",
                pick(self.siwa_busy, "Working…", "Create Local Agent"),
                Btn::Ghost,
                sess.locked || self.siwa_busy,
                cx.listener(|t, _, w, cx| t.create_local_siwa_agent(w, cx)),
            ),
        ))
        .child(input_bar(
            "siwa-pair-code-input",
            self.siwa_code_input.as_ref(),
            btn(
                "siwa-pair-agent-btn",
                pick(self.siwa_busy, "Pairing…", "Pair Agent"),
                Btn::Primary,
                !online || sess.locked || !has_code || selected.is_none() || self.siwa_busy,
                cx.listener(|t, _, w, cx| t.pair_selected_siwa_agent(w, cx)),
            ),
        ))
        .child(btn_pair(
            act_btn(
                "agents-open-incognito",
                "Open Cloak Incognito",
                Btn::Ghost,
                cx.listener(|t, _, w, cx| {
                    t.close_agents_modal(w, cx);
                    t.open_sphere(CloakSphere::Apps, w, cx);
                }),
            ),
            act_btn(
                "agents-open-private-funds",
                "Open Private Funds",
                Btn::Ghost,
                cx.listener(|t, _, w, cx| {
                    t.close_agents_modal(w, cx);
                    t.open_sphere(CloakSphere::PrivateFunds, w, cx);
                }),
            ),
        ))
    }
}
