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
    NoticeTone, end_truncate, human_plural, middle_truncate, notice_banner, quiet_value,
    row_divider, section_header, settings_group, settings_row,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl RegentsWorkbenchView {
    pub(crate) fn render_regents_account_card(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let allowed = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        v_flex()
            .id("regents-account-card")
            .w_full()
            .min_w_0()
            .gap_2()
            .child(section_header(
                "Regents Account & Techtree Deliveries",
                Some(
                    "OAuth PKCE device link across web and Regents Mobile. \
                     Local AI, Library, Anonymous Cloud, and local wallets need no account."
                        .into(),
                ),
                cx,
            ))
            .when(!allowed, |el| {
                el.child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Regents Account network sync paused by global privacy mode",
                    Some(
                        "Switch global Settings to Cloud allowed (with Offline Session off) \
                         to link an account or download Techtree packages."
                            .into(),
                    ),
                    cx,
                ))
            })
            .child(match &self.account_state {
                PkceDeviceLinkState::Disconnected => {
                    settings_group("regents-acct-disconnected", cx)
                        .child(settings_row(
                            "Link Regents Account",
                            Some(
                                "Not connected · Single-use RFC 7636 PKCE S256 device code".into(),
                            ),
                            Button::new("regents-start-pkce")
                                .xsmall()
                                .primary()
                                .label("Prepare PKCE Link…")
                                .disabled(!allowed || sess.locked)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.start_pkce_device_link(cx);
                                })),
                            cx,
                        ))
                        .into_any_element()
                }
                PkceDeviceLinkState::Pending {
                    code_challenge_s256,
                    poll_interval_secs,
                    ..
                } => settings_group("regents-acct-pending", cx)
                    .child(settings_row(
                        "PKCE S256 Challenge Prepared",
                        Some(
                            format!(
                                "S256 {} · Poll {}s · Live device-link RPC wires in Wave 2",
                                middle_truncate(code_challenge_s256, 24),
                                poll_interval_secs
                            )
                            .into(),
                        ),
                        Button::new("regents-cancel-pkce")
                            .xsmall()
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cancel_pkce_device_link(cx);
                            })),
                        cx,
                    ))
                    .into_any_element(),
            })
            .child(self.render_techtree_orders_group(allowed && !sess.locked, cx))
    }

    fn render_techtree_orders_group(
        &self,
        can_download: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        settings_group("regents-techtree-orders", cx)
            .child(settings_row(
                "Techtree Skill & Environment Uplift Orders",
                Some(
                    "Base x402 and Tempo MPP verified .tar.gz deliverables with SHA-256 checks."
                        .into(),
                ),
                quiet_value(
                    human_plural(self.techtree_orders.len(), "order", "orders"),
                    cx,
                ),
                cx,
            ))
            .children(self.techtree_orders.iter().flat_map(|order| {
                let oid = order.id.clone();
                let subtitle = match (&order.verified_saved_path, &order.package_sha256) {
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
                    Button::new(format!("tt-download-{}", order.id))
                        .xsmall()
                        .primary()
                        .label("Verify Digest")
                        .disabled(!can_download)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.verify_and_download_techtree_order(&oid, cx);
                        }))
                        .into_any_element()
                } else {
                    quiet_value(order.verdict.clone(), cx).into_any_element()
                };
                [
                    row_divider(cx).into_any_element(),
                    settings_row(order.title.clone(), Some(subtitle.into()), right, cx)
                        .into_any_element(),
                ]
            }))
    }

    pub(crate) fn render_phone_companion_card(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let caps = self.service.platform_capabilities();
        let online = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        let aztec_summary = self.aztec_companion_summary(sess);
        let aztec_list = self.aztec_handoff_list_response(sess);
        let now_unix = chrono::Utc::now().timestamp();
        let can_aztec_net = !sess.locked
            && !sess.offline_session_enforced
            && sess.security_profile != SecurityProfile::LocalOnly
            && sess.tor_available;

        v_flex()
            .id("regents-phone-companion-card")
            .w_full()
            .min_w_0()
            .gap_2()
            .child(section_header(
                "Phone Companion (cloak-handoff) & aztec-zktls Revolut Queue",
                Some(
                    format!(
                        "Bonjour {CLOAK_HANDOFF_BONJOUR_SERVICE} (port \
                         {CLOAK_HANDOFF_DEFAULT_PORT}) · iOS (29229ad8) & Android (75f398ec)."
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
            .child(
                settings_group("phone-companion-status-group", cx)
                    .child(settings_row(
                        self.companion_paired_device
                            .clone()
                            .unwrap_or_else(|| "No phone paired yet".into()),
                        Some(
                            format!(
                                "LAN {} · Failover {} · Capabilities: {}",
                                self.companion_lan_origin,
                                self.companion_tailscale_origin.as_deref().unwrap_or("none"),
                                end_truncate(CLOAK_HANDOFF_CAPABILITIES, 52)
                            )
                            .into(),
                        ),
                        Button::new("phone-create-qr")
                            .xsmall()
                            .ghost()
                            .label("Prepare 5m QR")
                            .disabled(!online || sess.locked)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.companion_invite_url = Some(format!(
                                    "cloak-handoff://pair?origin={}&caps=aztec-zktls&ttl=300",
                                    this.companion_lan_origin
                                ));
                                this.status_notice = Some(
                                    "Prepared Phone Companion pairing QR preview (live cloak-handoff daemon wires in Wave 2)."
                                        .into(),
                                );
                                cx.notify();
                            })),
                        cx,
                    ))
                    .when_some(self.companion_invite_url.clone(), |grp, url| {
                        grp.child(row_divider(cx)).child(settings_row(
                            "Pairing QR Preview (Daemon Pending Wave 2)",
                            Some(middle_truncate(&url, 56).into()),
                            Button::new("phone-clear-qr")
                                .xsmall()
                                .ghost()
                                .label("Clear")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.companion_invite_url = None;
                                    cx.notify();
                                })),
                            cx,
                        ))
                    })
                    .child(row_divider(cx))
                    .child(settings_row(
                        "Guardian Vault Encrypted Backup",
                        Some(if self.guardian_vault_staged {
                            "Encrypted wallet backup staged for paired phone (plaintext keys stay local)."
                                .into()
                        } else {
                            "No encrypted backup staged yet (plaintext keys never leave desktop)."
                                .into()
                        }),
                        Button::new("phone-guardian-open")
                            .xsmall()
                            .ghost()
                            .label("Stage Backup…")
                            .disabled(sess.locked)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.guardian_modal_open = !this.guardian_modal_open;
                                if !this.guardian_modal_open
                                    && let Some(inp) = &this.guardian_pass_input
                                {
                                    inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                                }
                                cx.notify();
                            })),
                        cx,
                    ))
                    .when(self.guardian_modal_open, |grp| {
                        grp.child(row_divider(cx)).child(
                            h_flex()
                                .w_full()
                                .px_3()
                                .py_2()
                                .gap_2()
                                .items_center()
                                .when_some(self.guardian_pass_input.as_ref(), |el, inp| {
                                    el.child(Input::new(inp).id("guardian-pass-input").flex_1())
                                })
                                .child(
                                    Button::new("guardian-stage-confirm")
                                        .xsmall()
                                        .primary()
                                        .label("Validate Passphrase")
                                        .disabled(sess.locked)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.stage_guardian_vault_backup(window, cx);
                                        })),
                                ),
                        )
                    })
                    .child(row_divider(cx))
                    .child(settings_row(
                        "Cloak Mesh Peers (Pinned TLS SPKI + Ed25519)",
                        Some("Remote GPU hosts pinned via 64-hex SPKI SHA-256 and Ed25519 public key.".into()),
                        quiet_value(human_plural(self.mesh_peers.len(), "mesh peer", "mesh peers"), cx),
                        cx,
                    ))
                    .children(self.mesh_peers.iter().flat_map(|peer| {
                        let pid = peer.id.clone();
                        let state = if !online {
                            "Paused"
                        } else if peer.enabled {
                            "Preview Ready"
                        } else {
                            "Disabled"
                        };
                        let sub = format!(
                            "{} · spki:{}… · ed25519:{}… · {state}",
                            peer.base_url,
                            &peer.spki_sha256_pin[..12.min(peer.spki_sha256_pin.len())],
                            &peer.ed25519_pubkey_hex[..12.min(peer.ed25519_pubkey_hex.len())]
                        );
                        [
                            row_divider(cx).into_any_element(),
                            settings_row(
                                format!("{} ({})", peer.name, peer.id),
                                Some(sub.into()),
                                Button::new(format!("mesh-unpair-{}", peer.id))
                                    .xsmall()
                                    .ghost()
                                    .label("Remove")
                                    .disabled(sess.locked)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.unpair_mesh_peer(&pid, cx);
                                    })),
                                cx,
                            )
                            .into_any_element(),
                        ]
                    })),
            )
            .child(
                settings_group("aztec-zktls-queue-group", cx)
                    .child(settings_row(
                        format!(
                            "Live aztec-zktls Revolut Handoff Queue ({}{})",
                            aztec_list.network,
                            if aztec_list.is_preview_network {
                                " · Preview"
                            } else {
                                ""
                            }
                        ),
                        Some(
                            format!(
                                "Status: {} · Tor: {} · PXE ready: {} · Revolut rail: {} · {}",
                                aztec_summary.status,
                                aztec_list.tor_posture,
                                aztec_list.pxe_ready,
                                aztec_list.revolut_rail_enabled,
                                aztec_summary
                                    .shielded_balance_text
                                    .as_deref()
                                    .unwrap_or("Preview balance pending PXE sync")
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
                            .child(
                                Button::new("aztec-create-handoff")
                                    .xsmall()
                                    .ghost()
                                    .label("New Intent")
                                    .disabled(!can_aztec_net)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.create_aztec_zktls_handoff(cx);
                                    })),
                            ),
                        cx,
                    ))
                    .children(aztec_list.handoffs.iter().flat_map(|h| {
                        let eff = h.effective_status(now_unix);
                        let sid = h.session_id.clone();
                        let sid_proof = h.session_id.clone();
                        let sid_dec = h.session_id.clone();
                        let already_staged = self.staged_aztec_ids.contains(&h.session_id);
                        let can_stage_proof = eff == AztecZkTlsStatus::IntentReady
                            && !h.local_proof_verified
                            && can_aztec_net;
                        let can_approve = eff == AztecZkTlsStatus::AwaitingDesktopApproval
                            && h.local_proof_verified
                            && !already_staged
                            && can_aztec_net
                            && caps.os == "macos";
                        let proof_note = h
                            .proof_commitment
                            .as_deref()
                            .map(|p| format!("proof {}", middle_truncate(p, 18)))
                            .unwrap_or_else(|| "awaiting mobile zkTLS proof".into());
                        let sub = format!(
                            "{} · {} · rev {} · {} · {}",
                            h.zk_tls_scheme.display_label(),
                            if already_staged { "Preview Staged" } else { eff.display_label() },
                            h.revision,
                            proof_note,
                            h.aztec_recipient_short.as_deref().unwrap_or("no recipient")
                        );
                        let actions = if !eff.is_terminal() {
                            h_flex()
                                .gap_1()
                                .when(!h.local_proof_verified, |row| {
                                    row.child(
                                        Button::new(format!("aztec-proof-{}", h.session_id))
                                            .xsmall()
                                            .ghost()
                                            .label("Stage Proof")
                                            .disabled(!can_stage_proof)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.submit_aztec_zktls_proof(&sid_proof, cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new(format!("aztec-approve-{}", h.session_id))
                                        .xsmall()
                                        .primary()
                                        .label(if already_staged { "Staged" } else { "Stage Settlement" })
                                        .disabled(!can_approve)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.reconcile_aztec_handoff(&sid, true, cx);
                                        })),
                                )
                                .child(
                                    Button::new(format!("aztec-decline-{}", h.session_id))
                                        .xsmall()
                                        .ghost()
                                        .label("Decline")
                                        .disabled(sess.locked)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.reconcile_aztec_handoff(&sid_dec, false, cx);
                                        })),
                                )
                                .into_any_element()
                        } else {
                            quiet_value(eff.display_label(), cx).into_any_element()
                        };
                        [
                            row_divider(cx).into_any_element(),
                            settings_row(
                                format!(
                                    "{} ({})",
                                    h.expected_amount_display,
                                    h.revolut_revtag.as_deref().unwrap_or("Revolut")
                                ),
                                Some(sub.into()),
                                actions,
                                cx,
                            )
                            .into_any_element(),
                        ]
                    })),
            )
    }

    pub(crate) fn render_agents_modal(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let online = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        let has_pairing_code = self
            .siwa_code_input
            .as_ref()
            .is_some_and(|i| !i.read(cx).value().trim().is_empty());
        let selected = self
            .selected_siwa_id
            .as_deref()
            .and_then(|id| self.siwa_agents.iter().find(|a| a.agent_id == id));

        v_flex()
            .id("regents-agents-modal")
            .w_full()
            .min_w_0()
            .p_3()
            .gap_2p5()
            .rounded(px(10.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(rgb(NoticeTone::InfoBlue.border_hex(cx.theme().is_dark())))
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(div().text_sm().font_semibold().child("Regents Agents (SIWA)"))
                            .child(quiet_value(
                                "Create local identities offline or pair with your Regents account.",
                                cx,
                            )),
                    )
                    .child(
                        Button::new("agents-modal-done")
                            .xsmall()
                            .primary()
                            .label("Done")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_agents_modal(window, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex().w_full().gap_1p5().flex_wrap().children(
                    self.siwa_agents.iter().map(|a| {
                        let active = self.selected_siwa_id.as_deref() == Some(a.agent_id.as_str());
                        let aid = a.agent_id.clone();
                        let mut b = Button::new(format!("siwa-select-{}", a.agent_id))
                            .xsmall()
                            .label(if a.paired {
                                format!("{} · Paired", a.name)
                            } else {
                                a.name.clone()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_siwa_id = Some(aid.clone());
                                cx.notify();
                            }));
                        b = if active { b.primary() } else { b.ghost() };
                        b
                    }),
                ),
            )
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
                            if agent.paired { "Pairing recorded" } else { "On this device" }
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
                    .child(
                        Button::new("siwa-create-agent-btn")
                            .xsmall()
                            .ghost()
                            .label("Create Local Agent")
                            .disabled(sess.locked)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.create_local_siwa_agent(window, cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .when_some(self.siwa_code_input.as_ref(), |el, inp| {
                        el.child(Input::new(inp).id("siwa-pair-code-input").flex_1())
                    })
                    .child(
                        Button::new("siwa-pair-agent-btn")
                            .xsmall()
                            .primary()
                            .label("Pair Agent")
                            .disabled(!online || sess.locked || !has_pairing_code)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pair_selected_siwa_agent(window, cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("agents-open-incognito")
                            .xsmall()
                            .ghost()
                            .label("Open Cloak Incognito")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_agents_modal(window, cx);
                                this.open_sphere(CloakSphere::Apps, window, cx);
                            })),
                    )
                    .child(
                        Button::new("agents-open-settings")
                            .xsmall()
                            .ghost()
                            .label("Global Connection Settings")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_agents_modal(window, cx);
                                this.open_sphere(CloakSphere::Settings, window, cx);
                            })),
                    ),
            )
    }
}
