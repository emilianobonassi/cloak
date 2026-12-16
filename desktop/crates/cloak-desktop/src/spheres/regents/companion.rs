//! Regents Account (OAuth PKCE + Techtree deliveries), Regents Agents (SIWA) modal,
//! and Phone Companion (real `cloak-handoff` sidecar + scannable monochrome quiet-zone QR
//! + `aztec-zktls` Revolut handoff queue).

use super::qr_matrix::QrMatrix;
use super::schema::{
    AztecHandoffQRCodec, AztecZkTlsStatus, CLOAK_HANDOFF_BONJOUR_SERVICE,
    CLOAK_HANDOFF_CAPABILITIES, CLOAK_HANDOFF_DEFAULT_PORT, PkceDeviceLinkState,
    regents_online_allowed,
};
use super::state::RegentsWorkbenchView;
use crate::state::{AppSession, CloakSphere};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{
    Btn, NoticeTone, act_btn, action_row, banner, btn, btn_pair, choice_btn, col, end_truncate,
    grouped_rows, human_plural, input_bar, kv_sub, middle_truncate, modal_frame, muted_card_box,
    notice_banner, pick, quiet_value, row_sub, row_wrap, section_heading_xs, section_sub,
};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::sync::Arc;

const QR_QUIET_MODULES: usize = 4;

fn format_countdown_secs(remaining: i64) -> String {
    let clamped = remaining.max(0);
    format!("{}m {:02}s", clamped / 60, clamped % 60)
}

/// Renders a pre-encoded, camera-scannable monochrome QR symbol on a solid white card with a full
/// ISO/IEC 18004 4-module quiet zone on all four sides (never inverted in dark mode).
fn render_qr_matrix_card(
    id: impl Into<ElementId>,
    matrix: Option<Arc<QrMatrix>>,
    target_px: f32,
    cx: &App,
) -> AnyElement {
    let Some(matrix) = matrix else {
        return quiet_value("QR payload exceeds capacity — copy link instead.", cx)
            .into_any_element();
    };
    let total_mods = matrix.size + QR_QUIET_MODULES * 2;
    let cell_px = (target_px / total_mods as f32).floor().max(2.0);
    let side_px = cell_px * total_mods as f32;

    let qr_canvas = canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let white = rgb(0xFFFFFF);
            let black = rgb(0x000000);
            window.paint_quad(fill(bounds, white));
            let n = matrix.size;
            for y in 0..n {
                let mut x = 0usize;
                while x < n {
                    if !matrix.get(x, y) {
                        x += 1;
                        continue;
                    }
                    let start = x;
                    while x < n && matrix.get(x, y) {
                        x += 1;
                    }
                    let rx = bounds.origin.x + px((QR_QUIET_MODULES + start) as f32 * cell_px);
                    let ry = bounds.origin.y + px((QR_QUIET_MODULES + y) as f32 * cell_px);
                    let rw = px((x - start) as f32 * cell_px);
                    let rh = px(cell_px);
                    window.paint_quad(fill(Bounds::new(point(rx, ry), size(rw, rh)), black));
                }
            }
        },
    )
    .w(px(side_px))
    .h(px(side_px))
    .flex_shrink_0();

    div()
        .id(id)
        .p_1p5()
        .rounded(px(10.))
        .bg(rgb(0xFFFFFF))
        .border_1()
        .border_color(cx.theme().border)
        .flex_shrink_0()
        .child(qr_canvas)
        .into_any_element()
}

impl RegentsWorkbenchView {
    pub(crate) fn render_regents_account_card(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let allowed = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        let now_unix = chrono::Utc::now().timestamp();
        let mut acct_rows: Vec<AnyElement> = Vec::new();
        match &self.account_state {
            PkceDeviceLinkState::Disconnected => {
                acct_rows.push(action_row(
                    "Link Regents Account",
                    "Not connected · Single-use RFC 7636 PKCE S256 device code",
                    (
                        "regents-start-pkce",
                        "Prepare PKCE Link…",
                        Btn::Primary,
                        !allowed || sess.locked,
                    ),
                    cx.listener(|this, _, _, cx| this.start_pkce_device_link(cx)),
                    cx,
                ));
            }
            PkceDeviceLinkState::Pending {
                code_challenge_s256,
                expires_at_unix,
                poll_interval_secs,
            } => {
                let remaining = expires_at_unix - now_unix;
                let pkce_url = format!(
                    "https://regents.sh/account/link?code_challenge={code_challenge_s256}&code_challenge_method=S256"
                );
                let pkce_copy = pkce_url.clone();
                let sub = if remaining > 0 {
                    format!(
                        "S256 {} · Expires in {} · Poll {}s",
                        middle_truncate(code_challenge_s256, 22),
                        format_countdown_secs(remaining),
                        poll_interval_secs
                    )
                } else {
                    "PKCE challenge expired — cancel and prepare a fresh link.".into()
                };
                acct_rows.push(action_row(
                    "PKCE S256 Challenge Prepared",
                    sub,
                    ("regents-cancel-pkce", "Cancel", Btn::Ghost, false),
                    cx.listener(|this, _, _, cx| this.cancel_pkce_device_link(cx)),
                    cx,
                ));
                if remaining > 0 {
                    acct_rows.push(
                        h_flex()
                            .px_3()
                            .py_2()
                            .gap_3()
                            .items_center()
                            .flex_wrap()
                            .child(render_qr_matrix_card(
                                "regents-pkce-qr-card",
                                self.pkce_qr_matrix.clone(),
                                148.0,
                                cx,
                            ))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(160.))
                                    .gap_1p5()
                                    .child(section_heading_xs("Scan with Regents Mobile"))
                                    .child(quiet_value(middle_truncate(&pkce_url, 56), cx))
                                    .child(act_btn(
                                        "regents-copy-pkce-url",
                                        "Copy Link",
                                        Btn::Ghost,
                                        cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                pkce_copy.clone(),
                                            ));
                                            this.status_notice = Some(
                                                "Copied PKCE device link to clipboard.".into(),
                                            );
                                            cx.notify();
                                        }),
                                    )),
                            )
                            .into_any_element(),
                    );
                }
            }
        }
        let mut order_rows = vec![kv_sub(
            "Techtree Skill & Environment Uplift Orders",
            "Base x402 and Tempo MPP verified .tar.gz deliverables with SHA-256 checks.",
            human_plural(self.techtree_orders.len(), "order", "orders"),
            cx,
        )];
        for order in &self.techtree_orders {
            let oid = order.id.clone();
            let sub = match (&order.verified_saved_path, &order.package_sha256) {
                (Some(path), Some(sha)) => {
                    let sha_short: String = sha.chars().take(10).collect();
                    format!(
                        "{} · {} · Verified {sha_short}… -> {}",
                        order.payment_rail,
                        order.verdict,
                        middle_truncate(path, 34)
                    )
                }
                _ => format!("{} · {}", order.payment_rail, order.verdict),
            };
            let right = if order.package_ready {
                btn(
                    format!("tt-download-{}", order.id),
                    "Verify Digest",
                    Btn::Primary,
                    !allowed || sess.locked,
                    cx.listener(move |this, _, _, cx| {
                        this.verify_and_download_techtree_order(&oid, cx)
                    }),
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
                concat!(
                    "OAuth PKCE device link across web and Regents Mobile. ",
                    "Local AI, Library, Anonymous Cloud, and local wallets need no account."
                ),
                cx,
            ))
            .when(!allowed, |el| {
                el.child(banner(
                    NoticeTone::SecurityOrange,
                    "Regents Account network sync paused by global privacy mode",
                    concat!(
                        "Switch global Settings to Cloud allowed (with Offline Session off) ",
                        "to link an account or download Techtree packages."
                    ),
                    cx,
                ))
            })
            .child(grouped_rows("regents-acct-group", acct_rows, cx))
            .child(grouped_rows("regents-techtree-orders", order_rows, cx))
    }

    pub(crate) fn render_phone_companion_card(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let caps = self.service.platform_capabilities();
        let online = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        let sidecar_present = self.companion_sidecar_path.is_some();
        let aztec_summary = self.aztec_companion_summary(sess);
        let now_unix = chrono::Utc::now().timestamp();
        let can_aztec_net = !sess.locked
            && !sess.offline_session_enforced
            && sess.security_profile != SecurityProfile::LocalOnly
            && sess.tor_available;

        let persisted_pairing = self.companion_bridge.has_persisted_pairing();
        let mut comp_rows: Vec<AnyElement> = Vec::new();
        let header_title = if !sidecar_present {
            "Phone Companion sidecar not installed".to_owned()
        } else if let Some(busy) = self.companion_busy {
            busy.to_owned()
        } else if let Some(pending) = &self.companion_pending_device {
            format!("Pairing request waiting: {pending}")
        } else if !self.companion_devices.is_empty() {
            format!(
                "Paired ({})",
                human_plural(self.companion_devices.len(), "device", "devices")
            )
        } else if let Some(dev) = &self.companion_paired_device {
            format!("Paired: {dev}")
        } else if persisted_pairing {
            "Saved phone pairing on disk (click Refresh to connect)".to_owned()
        } else {
            "Ready to pair (no phone paired yet)".to_owned()
        };

        let header_sub = if !sidecar_present {
            "Build `handoff` (`cloak-handoff`) or install a signed Cloak bundle to enable LAN/Tailscale phone pairing."
                .to_owned()
        } else if !online {
            "Paused by Local only, Anonymous cloud, or Offline Session (sidecar stopped)."
                .to_owned()
        } else {
            format!(
                "LAN {} · Failover {} · FP {} · {}",
                self.companion_lan_origin
                    .as_deref()
                    .unwrap_or("detecting on check"),
                self.companion_tailscale_origin.as_deref().unwrap_or("none"),
                self.companion_fingerprint.as_deref().unwrap_or("pending"),
                end_truncate(CLOAK_HANDOFF_CAPABILITIES, 42)
            )
        };

        let can_pair = sidecar_present && online && !sess.locked && self.companion_busy.is_none();
        comp_rows.push(row_sub(
            header_title,
            header_sub,
            h_flex()
                .gap_1()
                .flex_wrap()
                .child(btn(
                    "phone-refresh-status",
                    "Refresh",
                    Btn::Ghost,
                    !can_pair,
                    cx.listener(|this, _, _, cx| this.refresh_companion_status(false, cx)),
                ))
                .child(btn(
                    "phone-create-qr",
                    pick(
                        self.companion_invite.is_some(),
                        "Regenerate QR",
                        "Prepare 5m QR",
                    ),
                    Btn::Primary,
                    !can_pair,
                    cx.listener(|this, _, _, cx| this.start_companion_pairing_invite(cx)),
                )),
            cx,
        ));

        if let Some(err) = &self.companion_error {
            comp_rows.push(
                div()
                    .px_3()
                    .py_2()
                    .child(notice_banner(
                        NoticeTone::ErrorRed,
                        "Phone Companion Error",
                        Some(err.clone().into()),
                        cx,
                    ))
                    .into_any_element(),
            );
        }

        if let Some(inv) = &self.companion_invite {
            let remaining = inv.expires_at_unix - now_unix;
            let expired = remaining <= 0;
            if expired {
                comp_rows.push(row_sub(
                    "Pairing QR Expired",
                    "This 5-minute pairing invitation expired. Generate a fresh QR to pair your phone.",
                    h_flex()
                        .gap_1()
                        .child(btn(
                            "phone-regen-expired-qr",
                            "Regenerate",
                            Btn::Primary,
                            !can_pair,
                            cx.listener(|this, _, _, cx| this.start_companion_pairing_invite(cx)),
                        ))
                        .child(act_btn(
                            "phone-clear-qr",
                            "Cancel",
                            Btn::Ghost,
                            cx.listener(|this, _, _, cx| this.cancel_companion_invite(cx)),
                        )),
                    cx,
                ));
            } else {
                let pin_note = inv
                    .spki_pin
                    .as_deref()
                    .map(|p| {
                        let short: String = p.chars().take(12).collect();
                        format!(" · TLS pin {short}…")
                    })
                    .unwrap_or_default();
                let addr_note = inv
                    .lan_origin
                    .as_deref()
                    .or(inv.tailscale_origin.as_deref())
                    .unwrap_or("LAN");
                comp_rows.push(
                    h_flex()
                        .id("phone-companion-qr-panel")
                        .px_3()
                        .py_2p5()
                        .gap_3()
                        .items_center()
                        .flex_wrap()
                        .child(render_qr_matrix_card(
                            "phone-companion-qr-canvas",
                            inv.qr_matrix.clone(),
                            196.0,
                            cx,
                        ))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(180.))
                                .gap_1p5()
                                .child(section_heading_xs(format!(
                                    "5-Minute Pairing QR · Expires in {}",
                                    format_countdown_secs(remaining)
                                )))
                                .child(quiet_value(
                                    format!("{addr_note}{pin_note} · Single-use invitation"),
                                    cx,
                                ))
                                .child(quiet_value(middle_truncate(&inv.url, 56), cx))
                                .child(
                                    row_wrap()
                                        .gap_1()
                                        .child(act_btn(
                                            "phone-copy-qr-link",
                                            "Copy Pairing Link",
                                            Btn::Ghost,
                                            cx.listener(|this, _, _, cx| {
                                                this.copy_companion_invite_url(cx)
                                            }),
                                        ))
                                        .child(btn(
                                            "phone-regen-qr",
                                            "Regenerate",
                                            Btn::Ghost,
                                            !can_pair,
                                            cx.listener(|this, _, _, cx| {
                                                this.start_companion_pairing_invite(cx)
                                            }),
                                        ))
                                        .child(act_btn(
                                            "phone-clear-qr",
                                            "Cancel",
                                            Btn::Ghost,
                                            cx.listener(|this, _, _, cx| {
                                                this.cancel_companion_invite(cx)
                                            }),
                                        )),
                                ),
                        )
                        .into_any_element(),
                );
            }
        }

        if let Some(pending_name) = &self.companion_pending_device {
            let req_short = self
                .companion_pending_request_id
                .as_deref()
                .map(|r| middle_truncate(r, 18))
                .unwrap_or_else(|| "pending".into());
            comp_rows.push(row_sub(
                format!("Pending Phone Request: {pending_name}"),
                format!("Request ID {req_short} · Verify device name matches your phone before allowing."),
                h_flex()
                    .gap_1()
                    .child(btn(
                        "phone-approve-pending",
                        "Allow",
                        Btn::Primary,
                        !can_pair,
                        cx.listener(|this, _, _, cx| {
                            this.resolve_pending_companion_device(true, cx)
                        }),
                    ))
                    .child(btn(
                        "phone-deny-pending",
                        "Deny",
                        Btn::Ghost,
                        !can_pair,
                        cx.listener(|this, _, _, cx| {
                            this.resolve_pending_companion_device(false, cx)
                        }),
                    )),
                cx,
            ));
        }

        for dev in &self.companion_devices {
            let dev_id = dev.id.clone();
            let caps_summary = if dev.capabilities.is_empty() {
                "standard".to_owned()
            } else {
                end_truncate(&dev.capabilities.join(", "), 44)
            };
            let short_id: String = dev.id.chars().take(8).collect();
            comp_rows.push(action_row(
                format!(
                    "{} ({})",
                    dev.name,
                    if dev.device_kind.is_empty() {
                        "phone"
                    } else {
                        &dev.device_kind
                    }
                ),
                format!(
                    "ID {} · {} · key={}",
                    middle_truncate(&dev.id, 16),
                    caps_summary,
                    pick(dev.has_public_key, "pinned", "token")
                ),
                (
                    format!("phone-unpair-{short_id}"),
                    "Unpair",
                    Btn::Ghost,
                    sess.locked || self.companion_busy.is_some(),
                ),
                cx.listener(move |this, _, _, cx| {
                    this.unpair_companion_device(Some(dev_id.clone()), cx)
                }),
                cx,
            ));
        }
        if self.companion_devices.is_empty()
            && (self.companion_paired_device.is_some() || persisted_pairing)
        {
            comp_rows.push(action_row(
                "Paired Companion Session",
                "Disconnect removes the paired phone token from the encrypted companion store.",
                (
                    "phone-unpair-all",
                    "Unpair",
                    Btn::Ghost,
                    sess.locked || self.companion_busy.is_some(),
                ),
                cx.listener(|this, _, _, cx| this.unpair_companion_device(None, cx)),
                cx,
            ));
        }

        comp_rows.push(action_row(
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
            comp_rows.push(
                input_bar(
                    "guardian-pass-input",
                    self.guardian_pass_input.as_ref(),
                    btn(
                        "guardian-stage-confirm",
                        "Validate Passphrase",
                        Btn::Primary,
                        sess.locked,
                        cx.listener(|this, _, window, cx| {
                            this.stage_guardian_vault_backup(window, cx)
                        }),
                    ),
                )
                .px_3()
                .py_2()
                .into_any_element(),
            );
        }
        comp_rows.push(kv_sub(
            "Cloak Mesh Peers (Pinned TLS SPKI + Ed25519)",
            "Remote GPU hosts pinned via 64-hex SPKI SHA-256 and Ed25519 public key.",
            human_plural(self.mesh_peers.len(), "mesh peer", "mesh peers"),
            cx,
        ));
        for peer in &self.mesh_peers {
            let pid = peer.id.clone();
            let state = if !online {
                "Paused"
            } else {
                pick(peer.enabled, "Ready", "Disabled")
            };
            comp_rows.push(action_row(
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
                cx.listener(move |this, _, _, cx| this.unpair_mesh_peer(&pid, cx)),
                cx,
            ));
        }

        let mut aztec_rows: Vec<AnyElement> = vec![row_sub(
            format!(
                "aztec-zktls Revolut Handoff Queue ({}{})",
                aztec_summary.network,
                pick(aztec_summary.is_preview_network, " · Preview", "")
            ),
            format!(
                "Status: {} · Tor: {} · PXE ready: {} · Revolut rail: {} · {}",
                aztec_summary.status,
                aztec_summary.tor_posture,
                aztec_summary.pxe_ready,
                aztec_summary.revolut_rail_enabled,
                aztec_summary
                    .shielded_balance_text
                    .as_deref()
                    .unwrap_or("No active shielded balance")
            ),
            h_flex()
                .gap_1()
                .child(quiet_value(
                    human_plural(
                        aztec_summary.pending_handoff_count,
                        "active handoff",
                        "active handoffs",
                    ),
                    cx,
                ))
                .child(btn(
                    "aztec-create-handoff",
                    "New Intent",
                    Btn::Ghost,
                    !can_aztec_net,
                    cx.listener(|this, _, _, cx| this.create_aztec_zktls_handoff(cx)),
                )),
            cx,
        )];

        for h in &self.aztec_handoffs {
            let eff = h.effective_status(now_unix);
            let (sid, sid_proof, sid_dec, sid_qr) = (
                h.session_id.clone(),
                h.session_id.clone(),
                h.session_id.clone(),
                h.session_id.clone(),
            );
            let valid_qr_url = h
                .qr_url
                .as_deref()
                .filter(|u| AztecHandoffQRCodec::parse_url(u).is_some())
                .map(str::to_owned);
            let cached_aztec_qr = self
                .expanded_aztec_qr
                .as_ref()
                .filter(|(id, _)| id == &h.session_id)
                .map(|(_, m)| Arc::clone(m));
            let qr_open = cached_aztec_qr.is_some();
            let staged = self.staged_aztec_ids.contains(&h.session_id);
            let can_proof =
                eff == AztecZkTlsStatus::IntentReady && !h.local_proof_verified && can_aztec_net;
            let can_approve = eff == AztecZkTlsStatus::AwaitingDesktopApproval
                && h.local_proof_verified
                && !staged
                && can_aztec_net
                && caps.os == "macos";
            let proof_note = h
                .proof_commitment
                .as_deref()
                .map(|p| format!("proof {}", middle_truncate(p, 18)))
                .unwrap_or_else(|| "awaiting mobile zkTLS proof".into());
            let actions = if !eff.is_terminal() {
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .when_some(valid_qr_url.clone(), |row, toggle_url| {
                        row.child(act_btn(
                            format!("aztec-qr-toggle-{}", h.session_id),
                            pick(qr_open, "Hide QR", "Show QR"),
                            Btn::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                this.toggle_aztec_qr(sid_qr.clone(), &toggle_url, cx);
                            }),
                        ))
                    })
                    .when(!h.local_proof_verified, |row| {
                        row.child(btn(
                            format!("aztec-proof-{}", h.session_id),
                            "Stage Proof",
                            Btn::Ghost,
                            !can_proof,
                            cx.listener(move |this, _, _, cx| {
                                this.submit_aztec_zktls_proof(&sid_proof, cx)
                            }),
                        ))
                    })
                    .child(btn(
                        format!("aztec-approve-{}", h.session_id),
                        pick(staged, "Staged", "Stage Settlement"),
                        Btn::Primary,
                        !can_approve,
                        cx.listener(move |this, _, _, cx| {
                            this.reconcile_aztec_handoff(&sid, true, cx)
                        }),
                    ))
                    .child(btn(
                        format!("aztec-decline-{}", h.session_id),
                        "Decline",
                        Btn::Ghost,
                        sess.locked,
                        cx.listener(move |this, _, _, cx| {
                            this.reconcile_aztec_handoff(&sid_dec, false, cx)
                        }),
                    ))
                    .into_any_element()
            } else {
                quiet_value(eff.display_label(), cx).into_any_element()
            };
            aztec_rows.push(row_sub(
                format!(
                    "{} ({})",
                    h.expected_amount_display,
                    h.revolut_revtag.as_deref().unwrap_or("Revolut")
                ),
                format!(
                    "{} · {} · rev {} · {} · {}",
                    h.zk_tls_scheme.display_label(),
                    pick(staged, "Preview Staged", eff.display_label()),
                    h.revision,
                    proof_note,
                    h.aztec_recipient_short.as_deref().unwrap_or("no recipient")
                ),
                actions,
                cx,
            ));
            if let Some(qr_matrix) = cached_aztec_qr
                && !eff.is_terminal()
                && let Some(qr_url) = valid_qr_url
            {
                let copy_url = qr_url.clone();
                aztec_rows.push(
                    h_flex()
                        .px_3()
                        .py_2()
                        .gap_3()
                        .items_center()
                        .flex_wrap()
                        .child(render_qr_matrix_card(
                            format!("aztec-qr-canvas-{}", h.session_id),
                            Some(qr_matrix),
                            156.0,
                            cx,
                        ))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(160.))
                                .gap_1p5()
                                .child(section_heading_xs("aztec-zktls Mobile Handoff QR"))
                                .child(quiet_value(middle_truncate(&qr_url, 56), cx))
                                .child(act_btn(
                                    format!("aztec-copy-qr-{}", h.session_id),
                                    "Copy Handoff Link",
                                    Btn::Ghost,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_url.clone(),
                                        ));
                                        this.status_notice =
                                            Some("Copied aztec-zktls handoff link.".into());
                                        cx.notify();
                                    }),
                                )),
                        )
                        .into_any_element(),
                );
            }
        }

        col()
            .id("regents-phone-companion-card")
            .child(section_sub(
                "Phone Companion (cloak-handoff) & aztec-zktls Revolut Queue",
                format!(
                    "Bonjour {CLOAK_HANDOFF_BONJOUR_SERVICE} (port {CLOAK_HANDOFF_DEFAULT_PORT}) · iOS (29229ad8) & Android (75f398ec)."
                ),
                cx,
            ))
            .when(caps.os != "macos", |el| {
                el.child(banner(
                    NoticeTone::Neutral,
                    "Aztec Revolut zkTLS handoffs are preview-only on Windows/Linux until the runtime pack ships",
                    format!(
                        "Running on {}/{}. Phone Companion LAN/Tailscale pairing, Guardian Vault, and Mesh peers work cross-platform.",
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
            cx.listener(|this, _, window, cx| {
                this.close_agents_modal(window, cx);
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
                    choice_btn(
                        format!("siwa-select-{}", a.agent_id),
                        if a.paired {
                            format!("{} · Paired", a.name)
                        } else {
                            a.name.clone()
                        },
                        self.selected_siwa_id.as_deref() == Some(a.agent_id.as_str()),
                        cx.listener(move |this, _, _, cx| {
                            this.selected_siwa_id = Some(aid.clone());
                            cx.notify();
                        }),
                    )
                }))
                .into_any_element()
        })
        .when_some(selected, |el, agent| {
            el.child(
                muted_card_box("siwa-selected-agent-panel", cx)
                    .p_2p5()
                    .gap_1()
                    .child(section_heading_xs(format!(
                        "{} · {} · {}",
                        agent.name,
                        agent.status,
                        pick(agent.paired, "Pairing recorded", "On this device")
                    )))
                    .child(quiet_value(
                        format!(
                            "{} · {}",
                            middle_truncate(&agent.address, 18),
                            agent.active_grants_summary
                        ),
                        cx,
                    )),
            )
        })
        .child(input_bar(
            "siwa-agent-name-input",
            self.siwa_name_input.as_ref(),
            btn(
                "siwa-create-agent-btn",
                "Create Local Agent",
                Btn::Ghost,
                sess.locked,
                cx.listener(|this, _, window, cx| this.create_local_siwa_agent(window, cx)),
            ),
        ))
        .child(input_bar(
            "siwa-pair-code-input",
            self.siwa_code_input.as_ref(),
            btn(
                "siwa-pair-agent-btn",
                "Pair Agent",
                Btn::Primary,
                !online || sess.locked || !has_code || selected.is_none(),
                cx.listener(|this, _, window, cx| this.pair_selected_siwa_agent(window, cx)),
            ),
        ))
        .child(btn_pair(
            act_btn(
                "agents-open-incognito",
                "Open Cloak Incognito",
                Btn::Ghost,
                cx.listener(|this, _, window, cx| {
                    this.close_agents_modal(window, cx);
                    this.open_sphere(CloakSphere::Apps, window, cx);
                }),
            ),
            act_btn(
                "agents-open-settings",
                "Global Connection Settings",
                Btn::Ghost,
                cx.listener(|this, _, window, cx| {
                    this.close_agents_modal(window, cx);
                    this.open_sphere(CloakSphere::Settings, window, cx);
                }),
            ),
        ))
    }
}
