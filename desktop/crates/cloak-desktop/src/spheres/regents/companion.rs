//! Regents Account (OAuth PKCE + Techtree deliveries), Regents Agents (SIWA) modal,
//! and Phone Companion (cloak-handoff + aztec-zktls Revolut handoff queue).

use super::schema::{
    AztecZkTlsStatus, CLOAK_HANDOFF_BONJOUR_SERVICE, CLOAK_HANDOFF_CAPABILITIES,
    CLOAK_HANDOFF_DEFAULT_PORT, PkceDeviceLinkState, regents_online_allowed,
};
use super::state::RegentsWorkbenchView;
use crate::state::{AppSession, CloakSphere};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{
    Btn, NoticeTone, act_btn, action_row, adaptive_row, btn, choice_btn, col, end_truncate,
    grouped_rows, human_plural, kv_sub, middle_truncate, modal_frame, notice_banner, pick,
    quiet_value, row_wrap, section_header,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, input::Input, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl RegentsWorkbenchView {
    pub(crate) fn render_regents_account_card(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let allowed = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        let acct_row = match &self.account_state {
            PkceDeviceLinkState::Disconnected => action_row(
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
            ),
            PkceDeviceLinkState::Pending {
                code_challenge_s256,
                poll_interval_secs,
                ..
            } => action_row(
                "PKCE S256 Challenge Prepared",
                format!(
                    "S256 {} · Poll {}s",
                    middle_truncate(code_challenge_s256, 24),
                    poll_interval_secs
                ),
                ("regents-cancel-pkce", "Cancel", Btn::Ghost, false),
                cx.listener(|this, _, _, cx| this.cancel_pkce_device_link(cx)),
                cx,
            ),
        };
        let mut order_rows = vec![kv_sub(
            "Techtree Skill & Environment Uplift Orders",
            "Base x402 and Tempo MPP verified .tar.gz deliverables with SHA-256 checks.",
            human_plural(self.techtree_orders.len(), "order", "orders"),
            cx,
        )];
        for order in &self.techtree_orders {
            let oid = order.id.clone();
            let sub = match (&order.verified_saved_path, &order.package_sha256) {
                (Some(path), Some(sha)) => format!(
                    "{} · {} · Verified {}… -> {}",
                    order.payment_rail,
                    order.verdict,
                    &sha[..10.min(sha.len())],
                    middle_truncate(path, 34)
                ),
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
            order_rows.push(
                adaptive_row(order.title.clone(), Some(sub.into()), right, cx).into_any_element(),
            );
        }
        col()
            .id("regents-account-card")
            .child(section_header(
                "Regents Account & Techtree Deliveries",
                Some(
                    concat!(
                        "OAuth PKCE device link across web and Regents Mobile. ",
                        "Local AI, Library, Anonymous Cloud, and local wallets need no account."
                    )
                    .into(),
                ),
                cx,
            ))
            .when(!allowed, |el| {
                el.child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Regents Account network sync paused by global privacy mode",
                    Some(
                        concat!(
                            "Switch global Settings to Cloud allowed (with Offline Session off) ",
                            "to link an account or download Techtree packages."
                        )
                        .into(),
                    ),
                    cx,
                ))
            })
            .child(grouped_rows("regents-acct-group", [acct_row], cx))
            .child(grouped_rows("regents-techtree-orders", order_rows, cx))
    }

    pub(crate) fn render_phone_companion_card(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let caps = self.service.platform_capabilities();
        let online = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        let aztec_summary = self.aztec_companion_summary(sess);
        let now_unix = chrono::Utc::now().timestamp();
        let can_aztec_net = !sess.locked
            && !sess.offline_session_enforced
            && sess.security_profile != SecurityProfile::LocalOnly
            && sess.tor_available;

        let mut comp_rows: Vec<AnyElement> = vec![action_row(
            self.companion_paired_device
                .clone()
                .unwrap_or_else(|| "No phone paired yet".into()),
            format!(
                "LAN {} · Failover {} · Capabilities: {}",
                self.companion_lan_origin,
                self.companion_tailscale_origin.as_deref().unwrap_or("none"),
                end_truncate(CLOAK_HANDOFF_CAPABILITIES, 52)
            ),
            (
                "phone-create-qr",
                "Prepare 5m QR",
                Btn::Ghost,
                !online || sess.locked,
            ),
            cx.listener(|this, _, _, cx| {
                this.companion_invite_url = Some(format!(
                    "cloak-handoff://pair?origin={}&caps=aztec-zktls&ttl=300",
                    this.companion_lan_origin
                ));
                this.status_notice = Some("Prepared Phone Companion pairing QR.".into());
                cx.notify();
            }),
            cx,
        )];
        if let Some(url) = self.companion_invite_url.clone() {
            comp_rows.push(action_row(
                "Pairing QR",
                middle_truncate(&url, 56),
                ("phone-clear-qr", "Clear", Btn::Ghost, false),
                cx.listener(|this, _, _, cx| {
                    this.companion_invite_url = None;
                    cx.notify();
                }),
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
                h_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .when_some(self.guardian_pass_input.as_ref(), |el, inp| {
                        el.child(Input::new(inp).id("guardian-pass-input").flex_1())
                    })
                    .child(btn(
                        "guardian-stage-confirm",
                        "Validate Passphrase",
                        Btn::Primary,
                        sess.locked,
                        cx.listener(|this, _, window, cx| {
                            this.stage_guardian_vault_backup(window, cx)
                        }),
                    ))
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

        let mut aztec_rows: Vec<AnyElement> = vec![
            adaptive_row(
                format!(
                    "aztec-zktls Revolut Handoff Queue ({}{})",
                    aztec_summary.network,
                    pick(aztec_summary.is_preview_network, " · Preview", "")
                ),
                Some(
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
                    )
                    .into(),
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
            )
            .into_any_element(),
        ];

        for h in &self.aztec_handoffs {
            let eff = h.effective_status(now_unix);
            let (sid, sid_proof, sid_dec) = (
                h.session_id.clone(),
                h.session_id.clone(),
                h.session_id.clone(),
            );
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
            aztec_rows.push(
                adaptive_row(
                    format!(
                        "{} ({})",
                        h.expected_amount_display,
                        h.revolut_revtag.as_deref().unwrap_or("Revolut")
                    ),
                    Some(
                        format!(
                            "{} · {} · rev {} · {} · {}",
                            h.zk_tls_scheme.display_label(),
                            pick(staged, "Preview Staged", eff.display_label()),
                            h.revision,
                            proof_note,
                            h.aztec_recipient_short.as_deref().unwrap_or("no recipient")
                        )
                        .into(),
                    ),
                    actions,
                    cx,
                )
                .into_any_element(),
            );
        }

        col()
            .id("regents-phone-companion-card")
            .child(section_header(
                "Phone Companion (cloak-handoff) & aztec-zktls Revolut Queue",
                Some(
                    format!(
                        "Bonjour {CLOAK_HANDOFF_BONJOUR_SERVICE} (port {CLOAK_HANDOFF_DEFAULT_PORT}) · iOS (29229ad8) & Android (75f398ec)."
                    )
                    .into(),
                ),
                cx,
            ))
            .when(caps.os != "macos", |el| {
                el.child(notice_banner(
                    NoticeTone::Neutral,
                    "Aztec Revolut zkTLS handoffs are preview-only on Windows/Linux until the runtime pack ships",
                    Some(
                        format!(
                            "Running on {}/{}. Phone Companion LAN/Tailscale pairing, Guardian Vault, and Mesh peers work cross-platform.",
                            caps.os, caps.arch
                        )
                        .into(),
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
                v_flex()
                    .w_full()
                    .p_2p5()
                    .gap_1()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(div().text_xs().font_semibold().child(format!(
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
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .when_some(self.siwa_name_input.as_ref(), |el, inp| {
                    el.child(Input::new(inp).id("siwa-agent-name-input").flex_1())
                })
                .child(btn(
                    "siwa-create-agent-btn",
                    "Create Local Agent",
                    Btn::Ghost,
                    sess.locked,
                    cx.listener(|this, _, window, cx| this.create_local_siwa_agent(window, cx)),
                )),
        )
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .when_some(self.siwa_code_input.as_ref(), |el, inp| {
                    el.child(Input::new(inp).id("siwa-pair-code-input").flex_1())
                })
                .child(btn(
                    "siwa-pair-agent-btn",
                    "Pair Agent",
                    Btn::Primary,
                    !online || sess.locked || !has_code || selected.is_none(),
                    cx.listener(|this, _, window, cx| this.pair_selected_siwa_agent(window, cx)),
                )),
        )
        .child(
            row_wrap()
                .w_full()
                .gap_2()
                .child(act_btn(
                    "agents-open-incognito",
                    "Open Cloak Incognito",
                    Btn::Ghost,
                    cx.listener(|this, _, window, cx| {
                        this.close_agents_modal(window, cx);
                        this.open_sphere(CloakSphere::Apps, window, cx);
                    }),
                ))
                .child(act_btn(
                    "agents-open-settings",
                    "Global Connection Settings",
                    Btn::Ghost,
                    cx.listener(|this, _, window, cx| {
                        this.close_agents_modal(window, cx);
                        this.open_sphere(CloakSphere::Settings, window, cx);
                    }),
                )),
        )
    }
}
