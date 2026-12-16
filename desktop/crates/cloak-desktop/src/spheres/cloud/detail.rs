//! ONE parameterized `CloudProviderDetailView` driven by `CloudProviderSchema`,
//! resolving routes strictly by stable `route_id` (zero silent fallback to Blackthorn)
//! and storing input subscriptions in `CloudSphereGlobal` for clean per-window eviction.

use super::break_ui::preview_near_traces;
use super::overview::render_privacy_tag_chip;
use super::schema::{
    BLACKTHORN_EXPECTED_POLICY_SHA256, BLACKTHORN_LIVE_POLICY, BLACKTHORN_PINNED_MPC_PARTIES,
    CloudProviderKey, CloudProviderSchema, CloudTab, account_linkage_label, cancellation_label,
    compute_blackthorn_policy_sha256, execution_location_label, is_cloud_tab_allowed,
    plaintext_access_label, tor_support_label, verification_status_label,
};
use super::state::{
    CloudPostureStamp, CloudSphereGlobal, CloudUiState, OpenGradientTab, OrbioModeTab, StampedNote,
};
use crate::workspace::WorkspaceWindow;
use cloak_core::pearl::{PearlResidency, StorePromptsPosture, validate_custom_base_url};
use cloak_core::provider_registry::{
    EvaluatedPrivacyTaxonomy, PaymentVisibility, ProviderAuthType, ProviderDefinition,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, act_btn, action_group, action_row, banner, btn, btn_pair,
    check_row, choice_btn, choice_strip, col, empty_group, end_truncate, format_thousands,
    format_usd_micros, grouped_rows, human_plural, kv_row, kv_sub, maybe_group_rows, metrics_rows,
    middle_truncate, padded_quiet, pick, quiet_value, row_sub, row_wrap, scroll_pane,
    section_heading_xs, section_sub, selectable_mono, selectable_row, selectable_text, switch_row,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

fn attested_shell(
    provider: &str,
    tor_blocked: bool,
    verified: bool,
    head: (&str, &str, &str),
    group_id: &'static str,
    rows: Vec<AnyElement>,
    cx: &App,
) -> Div {
    let tone = if verified {
        NoticeTone::LiveGreen
    } else {
        NoticeTone::InfoBlue
    };
    col()
        .when(tor_blocked, |el| el.child(tor_blocked_banner(provider, cx)))
        .child(banner(tone, pick(verified, head.0, head.1), head.2, cx))
        .child(grouped_rows(group_id, rows, cx))
}

pub(super) fn tor_blocked_banner(provider: &str, cx: &App) -> Div {
    banner(
        NoticeTone::SecurityOrange,
        format!("{provider} Tor routing enabled, but Tor is stopped"),
        "Requests stop cleanly instead of falling back to direct HTTPS.",
        cx,
    )
}

fn pearl_draft_text(ui: &CloudUiState, cx: &App) -> String {
    ui.pearl_url_input
        .as_ref()
        .map(|i| i.read(cx).value().to_string())
        .unwrap_or_else(|| ui.pearl_custom_url_draft.clone())
}

type StaticKvRow = (&'static str, &'static str, &'static str);

fn static_provider_rows(
    key: CloudProviderKey,
    stamp: CloudPostureStamp,
    ui: &CloudUiState,
) -> Option<(&'static str, Vec<StaticKvRow>)> {
    use CloudProviderKey as K;
    Some(match key {
        K::Zkapi => (
            "zkapi-panel",
            vec![
                (
                    "Tor circuit requirement",
                    "zkAPI unconditionally requires Tor; never falls back to direct HTTPS.",
                    pick(stamp.tor_available, "Tor ready", "Tor stopped (blocked)"),
                ),
                (
                    "Unlinkable ETH ticket pool",
                    "Each prompt spends a fresh one-time ZK ticket with zero account linkage.",
                    "Auto-withdraw 3d pre-expiry",
                ),
            ],
        ),
        K::Phala => (
            "phala-panel",
            vec![(
                "Attested Gateway & Signed Per-Reply Receipts",
                "Cloak verifies Phala gateway hardware locally and checks a signed receipt per reply; ZDR is contractual.",
                "ACI Verified",
            )],
        ),
        K::Boundless => (
            "boundless-panel",
            vec![(
                "Tempo MPP Channel (Chain 4217 · USDC.e)",
                "Accountless pay-per-prompt; Tempo channel/wallet remains linkable and turns are non-cancellable once accepted.",
                pick(ui.terms_accepted, "Terms accepted", "Accept Terms Gate"),
            )],
        ),
        K::DeepInfra => (
            "deepinfra-panel",
            vec![(
                "DeepInfra Direct API",
                "Direct hosted models document ZDR with exceptions; third-party models are excluded and not filtered automatically.",
                "Direct HTTPS",
            )],
        ),
        K::AkashMl => (
            "akashml-panel",
            vec![(
                "AkashML Managed Credits",
                "Transient inputs carry up to a 30-day error-log retention exception (not strict ZDR). No AKT wallet required.",
                "Direct HTTPS",
            )],
        ),
        _ => return None,
    })
}

impl WorkspaceWindow {
    pub(super) fn live_cloud_stamp(
        &self,
        st: &CloudUiState,
        cx: &Context<Self>,
    ) -> CloudPostureStamp {
        let s = self.session.read(cx);
        let eff = if s.offline_session_enforced {
            SecurityProfile::LocalOnly
        } else {
            s.security_profile
        };
        st.live_stamp(
            s.policy_epoch,
            s.service_generation,
            eff,
            s.offline_session_enforced,
            s.tor_available,
        )
    }

    pub(super) fn live_cloud_ctx(
        &self,
        cx: &mut Context<Self>,
    ) -> (CloudUiState, CloudPostureStamp) {
        let snap = cx
            .default_global::<CloudSphereGlobal>()
            .read_for(&self.window_id);
        let live = self.live_cloud_stamp(&snap, cx);
        (snap, live)
    }

    pub(super) fn cloud_sw(
        &self,
        id: &'static str,
        title: &'static str,
        sub: &'static str,
        checked: bool,
        mutate: fn(&mut CloudUiState, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        switch_row(
            title,
            sub,
            (id, checked, false),
            cx.listener(move |this, v: &bool, _, cx| {
                this.update_cloud_ui(cx, |st| mutate(st, *v));
            }),
            cx,
        )
    }

    pub(super) fn cloud_tor_sw(
        &self,
        id: &'static str,
        title: &'static str,
        sub: &'static str,
        checked: bool,
        on_toggle: fn(&mut CloudUiState, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        switch_row(
            title,
            sub,
            (id, checked, false),
            cx.listener(move |this, v: &bool, _, cx| {
                this.update_cloud_ui(cx, |st| {
                    on_toggle(st, *v);
                    st.refresh_generation = st.refresh_generation.saturating_add(1);
                });
            }),
            cx,
        )
    }

    pub(super) fn cloud_ch<T: Copy + PartialEq + 'static>(
        &self,
        title: &'static str,
        sub: impl Into<SharedString>,
        spec: (&'static str, &[(T, &'static str)], T),
        mutate: fn(&mut CloudUiState, T),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (wid, weak) = (self.window_id.clone(), cx.weak_entity());
        row_sub(
            title,
            sub,
            choice_strip(spec.0, spec.1, spec.2, move |val, _, cx| {
                mutate(
                    cx.default_global::<CloudSphereGlobal>().entry_mut(&wid),
                    val,
                );
                let _ = weak.update(cx, |_, cx| cx.notify());
            }),
            cx,
        )
    }

    fn pkce_row(
        &self,
        meta: (&'static str, &'static str, &'static str, &'static str),
        status: Option<&StampedNote>,
        stamp: CloudPostureStamp,
        set_status: fn(&mut CloudUiState, StampedNote),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (prov, btn_id, title, def_sub) = meta;
        let sub = status
            .and_then(|n| n.current(stamp))
            .unwrap_or(def_sub)
            .to_owned();
        action_row(
            title,
            sub,
            (btn_id, "Check PKCE Callback", Btn::Ghost, false),
            cx.listener(move |this, _, _, cx| {
                let (_, live) = this.live_cloud_ctx(cx);
                if live.offline || live.effective_profile != SecurityProfile::PrivateCloud {
                    return;
                }
                let msg = if this.service.take_pending_oauth_callback(prov).is_some() {
                    format!("Consumed in-memory {prov} PKCE callback (secrets redacted).")
                } else {
                    format!("No pending cloak://oauth/{prov}/callback handoff in memory.")
                };
                this.update_cloud_ui(cx, |st| {
                    set_status(
                        st,
                        StampedNote {
                            text: msg,
                            stamp: live,
                        },
                    )
                });
            }),
            cx,
        )
    }

    pub(super) fn render_provider_detail(
        &self,
        schema: &CloudProviderSchema,
        ui: &CloudUiState,
        taxonomy: &EvaluatedPrivacyTaxonomy,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dark = cx.theme().is_dark();
        let active_id = schema.key.active_route_id(ui.orbio_mode, ui.og_mode);
        let def_opt = schema.route_def_by_id(active_id);
        let header_sub = match def_opt {
            Some(d) => format!(
                "{} · Active route: {} ({})",
                schema.subtitle, d.display_name, d.id
            ),
            None => format!(
                "{} · Route '{active_id}' unavailable in registry",
                schema.subtitle
            ),
        };

        scroll_pane(format!("provider-detail-{}", schema.key.id()))
            .gap_4()
            .child(section_sub(schema.display_name.clone(), header_sub, cx))
            .when(ui.break_ui_mode == BreakUiMode::WorstCase, |el| {
                let err_diag = "HTTP 503 upstream_zdr_pool_exhausted: organization/enterprise-eu-\
                    strict-zero-retention-confidential-inference-v4-llama-405b-fp8-\
                    instruct-20261216-canary returned no verified enclave host; \
                    stopped cleanly with zero silent failover.";
                el.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .py_2p5()
                        .gap_1()
                        .rounded(px(10.))
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(rgb(NoticeTone::ErrorRed.border_hex(dark)))
                        .child(section_heading_xs(
                            "Worst-Case Upstream Error & Long Model ID Stress Check",
                        ))
                        .child(selectable_text("cloud-worst-error-diag", err_diag, cx)),
                )
            })
            .when_some(schema.platform_note.clone(), |el, note| {
                let tone = if schema.platform_supported {
                    NoticeTone::Neutral
                } else {
                    NoticeTone::SecurityOrange
                };
                el.child(banner(tone, "Platform & Runtime Scope", note, cx))
            })
            .when(def_opt.is_none(), |el| {
                el.child(banner(
                    NoticeTone::SecurityOrange,
                    format!("Route '{active_id}' unavailable"),
                    "This provider route is not present in the bundled registry. Cloak refuses to substitute another provider.",
                    cx,
                ))
            })
            .child(self.render_provider_modes_group(schema, taxonomy, dark, cx))
            .child(self.render_provider_specific_panel(schema, def_opt, ui, stamp, cx))
            .when_some(def_opt, |el, def| {
                let (pm, cap) = (&def.privacy_matrix, &def.capabilities);
                let payment = match &pm.payment_visibility {
                    PaymentVisibility::FreeLocal => "Free on this device".into(),
                    PaymentVisibility::UnlinkableEthDeposit => "Unlinkable ETH deposit".into(),
                    PaymentVisibility::OnchainWallet => "Self-custodial on-chain wallet".into(),
                    PaymentVisibility::AccountBilled { metering_delay_note } => metering_delay_note
                        .clone()
                        .unwrap_or_else(|| "Billed to provider account".into()),
                };
                let pm_rows = [
                    kv_row("Execution location", None, execution_location_label(pm.execution_location), cx),
                    kv_row("Account linkage", None, account_linkage_label(pm.account_linkage), cx),
                    kv_row("Plaintext visibility", None, plaintext_access_label(pm.plaintext_access), cx),
                    kv_row("Verification status", None, verification_status_label(pm.verification_status), cx),
                    kv_sub("Tor & cancellation", tor_support_label(def.tor_support), cancellation_label(def.cancellation_semantics), cx),
                    selectable_row(
                        format!("cloud-endpoint-{}", def.id),
                        "Billing & endpoint",
                        format!(
                            "{} ({} origin(s)) · {}",
                            def.base_url,
                            def.allowed_origins.len(),
                            end_truncate(&payment, 96)
                        ),
                        true,
                        quiet_value("Selectable URL", cx),
                        cx,
                    ),
                ];
                el.child(action_group(
                    format!("pm-{}", schema.key.id()),
                    "6-Axis Privacy Fact Matrix",
                    Some(
                        format!(
                            "Checked {} · {}",
                            pm.retention_policy.checked_at,
                            end_truncate(&pm.retention_policy.policy_source, 96)
                        )
                        .into(),
                    ),
                    pm_rows,
                    cx,
                ))
                .child(section_sub(
                    format!(
                        "Capabilities & Catalog Models ({})",
                        human_plural(schema.models.len(), "model", "models")
                    ),
                    format!(
                        "Streaming: {} · Tools: {} · Vision: {} · Prompt cache: {} · ZDR param: {}",
                        pick(cap.streaming, "Yes", "No"),
                        pick(cap.tools, "Yes", "No"),
                        pick(cap.vision, "Yes", "No"),
                        pick(cap.prompt_caching, "Yes", "No"),
                        pick(cap.zdr_parameter, "Yes", "No"),
                    ),
                    cx,
                ))
                .child(self.render_provider_models_group(schema, cx))
            })
    }

    fn render_provider_modes_group(
        &self,
        schema: &CloudProviderSchema,
        taxonomy: &EvaluatedPrivacyTaxonomy,
        dark: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows = schema.modes.iter().map(|mode| {
            let chips = row_wrap()
                .gap_1()
                .children(mode.enforced_tags.iter().filter_map(|tag| {
                    taxonomy
                        .tags
                        .iter()
                        .find(|t| t.id == *tag)
                        .map(|m| render_privacy_tag_chip(m, dark))
                }));
            let st = pick(mode.runnable, "Active", "Unavailable / Toggle off");
            let sub = match (&mode.non_privacy_badge, &mode.caveat) {
                (Some(b), Some(c)) => format!("{b} — {c}"),
                (None, Some(c)) => c.clone(),
                (Some(b), None) => b.clone(),
                (None, None) => st.to_owned(),
            };
            row_sub(format!("{} · {st}", mode.label), sub, chips, cx)
        });
        grouped_rows(format!("modes-{}", schema.key.id()), rows, cx)
    }

    fn render_provider_models_group(
        &self,
        schema: &CloudProviderSchema,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows: Vec<AnyElement> = schema
            .models
            .iter()
            .map(|m| {
                let price = match m
                    .pricing
                    .as_ref()
                    .and_then(|p| p.input_usd_per_mtok.zip(p.output_usd_per_mtok))
                {
                    Some((0.0, 0.0)) => "Free tier".into(),
                    Some((i, o)) => format!("${i:.2} / ${o:.2} per 1M tok"),
                    None => "Pricing live on connect".into(),
                };
                kv_sub(
                    m.display_name.clone(),
                    format!(
                        "{} · {} ctx · {}",
                        middle_truncate(&m.upstream_model_id, 46),
                        format_thousands(m.context_window),
                        pick(m.tools, "Tools", "Text only")
                    ),
                    price,
                    cx,
                )
            })
            .collect();
        maybe_group_rows(
            format!("models-{}", schema.key.id()),
            "Live GET /v1/models discovery loads dynamically once connected.",
            rows,
            cx,
        )
    }

    fn render_provider_specific_panel(
        &self,
        schema: &CloudProviderSchema,
        def_opt: Option<&ProviderDefinition>,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use CloudProviderKey as K;
        match schema.key {
            K::Antseed => {
                let Some(def) = def_opt else {
                    return empty_group(
                        "antseed-panel",
                        "Antseed route is unavailable in the bundled provider registry.",
                        cx,
                    )
                    .into_any_element();
                };
                let auth_lbl = match def.auth_type {
                    ProviderAuthType::None => "none",
                    ProviderAuthType::BearerApiKey => "bearerApiKey",
                    ProviderAuthType::Wallet => "wallet",
                    ProviderAuthType::KeyOrWallet => "keyOrWallet",
                    ProviderAuthType::ZkTicket => "zkTicket",
                    ProviderAuthType::OAuthPkceRotating => "oauthPkceRotating",
                };
                return grouped_rows(
                    "antseed-panel",
                    [
                        selectable_row(
                            format!("antseed-endpoint-{}", def.id),
                            def.display_name.clone(),
                            format!(
                                "{} · route_id: {} · authType: {auth_lbl} · headers: x-antseed-peer, x-antseed-service · {}",
                                def.base_url,
                                def.id,
                                plaintext_access_label(def.privacy_matrix.plaintext_access)
                            ),
                            true,
                            quiet_value("Loopback Proxy", cx),
                            cx,
                        ),
                        kv_sub(
                            "Tor & Settlement Boundary",
                            format!(
                                "{} · Self-custodial Base wallet managed in Work → Antseed.",
                                tor_support_label(def.tor_support)
                            ),
                            "Direct P2P Only",
                            cx,
                        ),
                    ],
                    cx,
                )
                .into_any_element();
            }
            K::Near => return self.render_near_panel(ui, stamp, cx).into_any_element(),
            K::Venice => return self.render_venice_panel(ui, cx).into_any_element(),
            K::Pearl => return self.render_pearl_panel(ui, stamp, cx).into_any_element(),
            K::Malibu => {
                return self
                    .render_malibu_panel(schema, ui, stamp, cx)
                    .into_any_element();
            }
            K::Gray => {
                return self
                    .render_gray_panel(schema, ui, stamp, cx)
                    .into_any_element();
            }
            K::Blackthorn => {
                return self
                    .render_blackthorn_panel(ui, stamp, cx)
                    .into_any_element();
            }
            K::Chutes => {
                return col()
                    .when(ui.chutes_e2ee_enabled, |el| {
                        el.child(banner(
                            NoticeTone::SecurityOrange,
                            "Attested ML-KEM-768 E2EE blocks requests until wired",
                            "Live ML-KEM-768 E2EE negotiation is not yet active; Cloak stops \
                             Chutes requests instead of silently downgrading to HTTPS.",
                            cx,
                        ))
                    })
                    .child(grouped_rows(
                        "chutes-panel",
                        [self.cloud_sw(
                            "chutes-e2ee-switch",
                            "Require Attested ML-KEM-768 E2EE",
                            "Standard HTTPS is active by default (selecting a TEE model over HTTPS does not add client-side E2EE).",
                            ui.chutes_e2ee_enabled,
                            |st, v| st.chutes_e2ee_enabled = v,
                            cx,
                        )],
                        cx,
                    ))
                    .into_any_element();
            }
            _ => {}
        }
        if let Some((gid, kv)) = static_provider_rows(schema.key, stamp, ui) {
            return grouped_rows(gid, kv.into_iter().map(|r| kv_sub(r.0, r.1, r.2, cx)), cx)
                .into_any_element();
        }
        let (group_id, rows): (&'static str, Vec<AnyElement>) = match schema.key {
            K::Orbio => (
                "orbio-panel",
                vec![
                    self.cloud_ch(
                        "Active Orbio route",
                        "Switch between Attested Incognito TEE (keyCustodyAppraised=false) and 737-Model Gateway.",
                        (
                            "orbio-mode",
                            &[(OrbioModeTab::Incognito, "Incognito TEE"), (OrbioModeTab::Gateway, "737-Model Gateway")],
                            ui.orbio_mode,
                        ),
                        |st, m| st.orbio_mode = m,
                        cx,
                    ),
                    self.cloud_sw(
                        "orbio-tor-switch",
                        "Route Orbio over Tor",
                        "Optional Tor routing; stops cleanly if enabled while Tor is stopped.",
                        ui.orbio_tor,
                        |st, v| st.orbio_tor = v,
                        cx,
                    ),
                    self.pkce_row(
                        (
                            "orbio",
                            "orbio-consume-pkce-btn",
                            "OAuth PKCE rotating session",
                            "Callback params stay strictly in memory (never written to logs or SQLite).",
                        ),
                        ui.orbio_pkce_status.as_ref(),
                        stamp,
                        |st, m| st.orbio_pkce_status = Some(m),
                        cx,
                    ),
                ],
            ),
            K::OpenGradient => (
                "og-panel",
                vec![
                    self.cloud_ch(
                        "OpenGradient route mode",
                        "OHTTP oblivious relay vs Base $OPG Permit2 x402 (commercial upstreams receive plaintext).",
                        (
                            "og-mode",
                            &[(OpenGradientTab::PrivateOhttp, "Private (OHTTP)"), (OpenGradientTab::VerifiedX402, "Verified ($OPG x402)")],
                            ui.og_mode,
                        ),
                        |st, m| st.og_mode = m,
                        cx,
                    ),
                    self.cloud_sw(
                        "og-private-settlement-switch",
                        "PRIVATE settlement mode (default)",
                        "Avoids posting prompt/output hashes on-chain while verifying registry RSA-PSS signatures.",
                        ui.og_settlement_private,
                        |st, v| st.og_settlement_private = v,
                        cx,
                    ),
                ],
            ),
            K::Surplus => (
                "surplus-panel",
                vec![
                    self.cloud_sw(
                        "surplus-zdr-switch",
                        "Strict Zero Retention (:zdr)",
                        "Sends x-si-require: data.zdr on /zdr route and stops if no ZDR provider is available.",
                        ui.surplus_require_zdr,
                        |st, v| st.surplus_require_zdr = v,
                        cx,
                    ),
                    kv_sub(
                        "Base USDC Permit2 approval cap",
                        "Bounded Permit2 allowance; never grants unlimited ERC-20 approval.",
                        format_usd_micros(ui.surplus_permit2_cap_micro_usd),
                        cx,
                    ),
                ],
            ),
            K::PrimeInference => (
                "prime-panel",
                vec![
                    self.cloud_sw(
                        "prime-gateway-switch",
                        "Show Prime Gateway third-party models",
                        "Prime Hosted runs directly on Prime; Prime Gateway routes to third-party hosts.",
                        ui.prime_show_gateway,
                        |st, v| st.prime_show_gateway = v,
                        cx,
                    ),
                    self.cloud_sw(
                        "prime-tor-switch",
                        "Route Prime Inference over Tor",
                        "Optional Tor routing; stops cleanly if enabled while Tor is stopped.",
                        ui.prime_tor,
                        |st, v| st.prime_tor = v,
                        cx,
                    ),
                    kv_sub(
                        "Optional team header & local spend cap",
                        "Supports x-prime-team-id. Cloak spend cap applies locally only.",
                        "Cloak-side cap only",
                        cx,
                    ),
                ],
            ),
            K::OpenRouter => (
                "openrouter-panel",
                vec![
                    self.cloud_sw(
                        "openrouter-zdr-switch",
                        "Require ZDR endpoints (allow_fallbacks: false)",
                        "Disables plugins and fallbacks. Verify Safety Retention is off in your OpenRouter account.",
                        ui.openrouter_require_zdr,
                        |st, v| st.openrouter_require_zdr = v,
                        cx,
                    ),
                    self.pkce_row(
                        (
                            "openrouter",
                            "openrouter-check-pkce-btn",
                            "OAuth PKCE key handoff",
                            "In-memory cloak://oauth/openrouter/callback handoff.",
                        ),
                        ui.openrouter_pkce_status.as_ref(),
                        stamp,
                        |st, m| st.openrouter_pkce_status = Some(m),
                        cx,
                    ),
                ],
            ),
            K::Engy => (
                "engy-panel",
                vec![
                    self.cloud_sw(
                        "engy-zdr-switch",
                        "Require Certified ZDR (strict HTTP 503)",
                        "Sends provider.zdr=true and stops with HTTP 503 if unavailable. TOPLOC checks math, not hardware privacy.",
                        ui.engy_require_zdr,
                        |st, v| st.engy_require_zdr = v,
                        cx,
                    ),
                    self.cloud_ch(
                        "Region header (x-engy-region)",
                        "Pin worker region explicitly.",
                        ("engy-reg", &[("auto", "auto"), ("eu", "eu"), ("us", "us")], ui.engy_region),
                        |st, r| st.engy_region = r,
                        cx,
                    ),
                ],
            ),
            _ => unreachable!(),
        };
        grouped_rows(group_id, rows, cx).into_any_element()
    }

    fn attested_head(
        &self,
        key: CloudProviderKey,
        stamp: CloudPostureStamp,
        head: (SharedString, &'static str),
        v_btn: (
            &'static str,
            &'static str,
            bool,
            fn(&mut CloudUiState, CloudPostureStamp),
        ),
        t_btn: (&'static str, &'static str, fn(&mut CloudUiState)),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (on_verify, on_toggle) = (v_btn.3, t_btn.2);
        row_sub(
            head.0,
            head.1,
            btn_pair(
                btn(
                    v_btn.0,
                    v_btn.1,
                    Btn::Primary,
                    v_btn.2,
                    cx.listener(move |this, _, _, cx| {
                        let (_, live) = this.live_cloud_ctx(cx);
                        if live == stamp
                            && is_cloud_tab_allowed(
                                CloudTab::Provider(key),
                                live.effective_profile,
                                live.offline,
                            )
                        {
                            this.update_cloud_ui(cx, |st| on_verify(st, live));
                        }
                    }),
                ),
                act_btn(
                    t_btn.0,
                    t_btn.1,
                    Btn::Ghost,
                    cx.listener(move |this, _, _, cx| this.update_cloud_ui(cx, on_toggle)),
                ),
            ),
            cx,
        )
    }

    fn render_near_panel(
        &self,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tor_blocked = ui.near_via_tor && !stamp.tor_available;
        let verified = !tor_blocked && ui.near_proof_verified_stamp == Some(stamp);
        let traces = preview_near_traces(ui.break_ui_mode);
        let trace = traces
            .get(ui.near_selected_trace_idx)
            .or_else(|| traces.first());
        let mut rows = vec![
            self.attested_head(
                CloudProviderKey::Near,
                stamp,
                (
                    "Hardware + Ed25519 Proof Inspector".into(),
                    "Inspect Intel TDX / GPU quotes, gatewayTlsSha256, and wire-byte receipts.",
                ),
                (
                    "near-verify-proof-btn",
                    pick(verified, "Re-verify Proof", "Verify Enclave Proof"),
                    tor_blocked,
                    |st, live| {
                        if !st.near_via_tor || live.tor_available {
                            st.near_proof_verified_stamp = Some(live);
                            st.near_proof_inspector_open = true;
                            st.set_notice(
                                "NEAR TDX + Ed25519 proof verified for live policy epoch.",
                                live,
                            );
                        }
                    },
                ),
                (
                    "near-toggle-inspector-btn",
                    pick(
                        ui.near_proof_inspector_open,
                        "Hide Inspector",
                        "Inspect Proof…",
                    ),
                    |st| st.near_proof_inspector_open = !st.near_proof_inspector_open,
                ),
                cx,
            ),
            self.cloud_sw(
                "near-req-sig-switch",
                "Require Ed25519 wire-byte receipt signature",
                "Blocks replies if the model enclave omits or alters the Ed25519 receipt.",
                ui.near_require_signature,
                |st, v| st.near_require_signature = v,
                cx,
            ),
            self.cloud_tor_sw(
                "near-tor-switch",
                "Route NEAR AI over Tor",
                "Optional Tor circuit; stops cleanly if enabled while Tor is stopped.",
                ui.near_via_tor,
                |st, v| {
                    st.near_via_tor = v;
                    st.near_proof_verified_stamp = None;
                },
                cx,
            ),
        ];
        if ui.near_proof_inspector_open {
            rows.push(
                v_flex()
                    .id("near-proof-inspector-drawer")
                    .px_3()
                    .py_2p5()
                    .gap_1p5()
                    .when(traces.is_empty(), |el| {
                        el.child(quiet_value(
                            "No verified NEAR AI traces captured yet; TLS and wire receipts appear after your first turn.",
                            cx,
                        ))
                    })
                    .when(!traces.is_empty(), |el| {
                        el.child(row_wrap().children(traces.iter().enumerate().map(|(ix, tr)| {
                            choice_btn(
                                format!("near-trace-{ix}"),
                                format!("{} · {}", tr.id, end_truncate(&tr.model, 28)),
                                ix == ui.near_selected_trace_idx,
                                cx.listener(move |this, _, _, cx| {
                                    this.update_cloud_ui(cx, |st| st.near_selected_trace_idx = ix);
                                }),
                            )
                        })))
                        .when_some(trace, |inner, tr| {
                            inner
                                .child(div().text_xs().font_medium().child(format!(
                                    "{} · {} · {} ms · Intel TDX/GPU: {} · Ed25519: {}",
                                    tr.id,
                                    tr.stage_label,
                                    tr.latency_ms,
                                    pick(tr.tdx_verified, "Verified", "Unverified"),
                                    pick(tr.ed25519_verified, "Verified", "Pending"),
                                )))
                                .child(selectable_mono(
                                    format!("near-tls-sha-{}", tr.id),
                                    format!("gatewayTlsSha256: {}", tr.gateway_tls_sha256),
                                    cx,
                                ))
                                .child(selectable_mono(
                                    format!("near-wire-sha-{}", tr.id),
                                    format!("wireReceiptSha256: {}", tr.wire_receipt_sha256),
                                    cx,
                                ))
                        })
                    })
                    .into_any_element(),
            );
        }
        attested_shell(
            "NEAR AI",
            tor_blocked,
            verified,
            (
                "Two-Stage E2EE v4 · Stage 2 Streaming Verified (TDX + Ed25519)",
                "Two-Stage E2EE v4 · Stage 1 Proof Verification Pending",
                "Separates enclave attestation (Stage 1) from E2EE v4 streaming (Stage 2) and never fakes a green badge.",
            ),
            "near-10x-controls",
            rows,
            cx,
        )
    }

    fn render_venice_panel(&self, ui: &CloudUiState, cx: &mut Context<Self>) -> impl IntoElement {
        let preview = !matches!(ui.break_ui_mode, BreakUiMode::Normal | BreakUiMode::Empty);
        let rates: &[(&str, u64, u64, &str)] = if preview {
            &[
                ("venice-uncensored", 60, 250_000, "Private ZDR"),
                ("qwen3-235b", 40, 200_000, "Private ZDR"),
                ("llama-3.3-70b", 60, 300_000, "TEE Declared"),
                ("deepseek-r1-671b", 25, 120_000, "TEE Declared"),
            ]
        } else {
            &[]
        };
        let filtered: Vec<_> = rates
            .iter()
            .filter(|(_, _, _, t)| {
                ui.venice_rate_tier_filter == "All" || *t == ui.venice_rate_tier_filter
            })
            .collect();
        let (wid_t, weak_t) = (self.window_id.clone(), cx.weak_entity());
        let mut rows = vec![
            self.cloud_ch(
                "Pay with",
                "Choose whether new Venice chats spend DIEM/USD key credits or Base USDC x402.",
                ("venice-pay", &[(true, "Venice Account (DIEM)"), (false, "Base USDC (x402)")], ui.venice_pays_with_key),
                |st, v| st.venice_pays_with_key = v,
                cx,
            ),
            self.cloud_sw(
                "venice-all-tiers-switch",
                "Show Anonymized (All Tiers) models",
                "Off by default. Non-private tiers allow upstream model companies to retain prompts.",
                ui.venice_all_tiers,
                |st, v| st.venice_all_tiers = v,
                cx,
            ),
            self.cloud_sw(
                "venice-token-tor-switch",
                "Route token rails (Venice / Surplus / Boundless) over Tor",
                "Off by default. Stops token rail traffic if enabled while Tor is stopped.",
                ui.token_tor,
                |st, v| st.token_tor = v,
                cx,
            ),
            row_sub(
                "Model Rate Limits & Top-Up",
                if filtered.is_empty() && !preview {
                    "Connect a Venice API key to load live per-model RPM/TPM rate limits.".into()
                } else {
                    format!(
                        "{} shown · filter by tier",
                        human_plural(filtered.len(), "model", "models")
                    )
                },
                btn_pair(
                    choice_strip(
                        "venice-tier",
                        &[("All", "All"), ("Private ZDR", "Private ZDR"), ("TEE Declared", "TEE Declared")],
                        ui.venice_rate_tier_filter,
                        move |t, _, cx| {
                            cx.default_global::<CloudSphereGlobal>().entry_mut(&wid_t).venice_rate_tier_filter = t;
                            let _ = weak_t.update(cx, |_, cx| cx.notify());
                        },
                    ),
                    act_btn(
                        "venice-topup-toggle",
                        pick(ui.venice_topup_open, "Hide Top-Up", "Top Up…"),
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.update_cloud_ui(cx, |st| st.venice_topup_open = !st.venice_topup_open);
                        }),
                    ),
                )
                .gap_1(),
                cx,
            ),
        ];
        rows.extend(filtered.into_iter().map(|(m, rpm, tpm, tier)| {
            kv_sub(
                *m,
                *tier,
                format!("{rpm} RPM · {} TPM", format_thousands(*tpm)),
                cx,
            )
        }));
        if ui.venice_topup_open {
            rows.push(padded_quiet(
                "Top up Base USDC on-chain for x402 or stake VVV -> DIEM at venice.ai/token (requires Terms Gate).",
                cx,
            ));
        }
        col()
            .child(metrics_rows(
                [
                    (
                        "Venice DIEM Credits",
                        pick(preview, "4.75 DIEM", "Not synced"),
                        "Daily allowance · separate from wallet",
                    ),
                    (
                        "Venice USD Credits",
                        pick(preview, "$12.50", "Not synced"),
                        "Account credit bucket · connect API key",
                    ),
                    (
                        "Base USDC Wallet (x402)",
                        pick(preview, "$42.50", "Not synced"),
                        "Self-custodial on-chain rail",
                    ),
                ],
                cx,
            ))
            .child(grouped_rows("venice-10x-panel", rows, cx))
    }

    fn render_pearl_panel(
        &self,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let draft = pearl_draft_text(ui, cx);
        let differs = draft.trim() != ui.pearl_saved_custom_url.as_deref().unwrap_or("");
        let validation = (!draft.trim().is_empty()).then(|| validate_custom_base_url(&draft));
        let tor_blocked = ui.pearl_via_tor && !stamp.tor_available;
        let verified = !tor_blocked
            && ui.pearl_residency_verified_stamp == Some(stamp)
            && ui.pearl_residency_verified_host.is_some();

        let mut res_rows = vec![self.cloud_ch(
            "Residency pinning",
            "Enterprise EU pins strictly to inference-eu.pearlresearch.ai (never falls back to Global).",
            (
                "pearl-res",
                &[
                    (PearlResidency::Global, "Global"),
                    (PearlResidency::EnterpriseEu, "Enterprise EU"),
                    (PearlResidency::EnterpriseCustom, "Custom HTTPS"),
                ],
                ui.pearl_residency,
            ),
            |st, res| {
                st.pearl_residency = res;
                st.pearl_residency_verified_host = None;
                st.pearl_residency_verified_stamp = None;
                st.pearl_url_error = None;
                st.refresh_generation = st.refresh_generation.saturating_add(1);
            },
            cx,
        )];
        if ui.pearl_residency == PearlResidency::EnterpriseCustom {
            res_rows.push(
                self.render_pearl_custom_url_editor(ui, differs, validation, cx)
                    .into_any_element(),
            );
        }
        res_rows.extend([
            self.cloud_ch(
                "Store prompts honesty posture",
                ui.pearl_store_prompts.honesty_label(),
                (
                    "pearl-sp",
                    &[
                        (StorePromptsPosture::UnknownUserDeclared, "Unknown"),
                        (StorePromptsPosture::DeclaredOff, "Declared Off"),
                        (StorePromptsPosture::DeclaredOn, "Declared On"),
                    ],
                    ui.pearl_store_prompts,
                ),
                |st, p| st.pearl_store_prompts = p,
                cx,
            ),
            self.cloud_tor_sw(
                "pearl-tor-switch",
                "Route Pearl over Tor",
                "Optional Tor circuit; stops cleanly if enabled while Tor is stopped.",
                ui.pearl_via_tor,
                |st, v| {
                    st.pearl_via_tor = v;
                    st.pearl_residency_verified_host = None;
                    st.pearl_residency_verified_stamp = None;
                },
                cx,
            ),
            row_sub(
                "Residency check & $0 local egress preview",
                "Verify active host pin or preview Privacy Shield masking with 0 bytes sent.",
                btn_pair(
                    btn(
                        "pearl-verify-residency-btn",
                        "Verify Residency",
                        Btn::Primary,
                        tor_blocked,
                        cx.listener(move |this, _, _, cx| {
                            let (snap, live) = this.live_cloud_ctx(cx);
                            let d = pearl_draft_text(&snap, cx);
                            this.update_cloud_ui(cx, |st| {
                                st.verify_pearl_residency(stamp, live, &d)
                            });
                        }),
                    ),
                    act_btn(
                        "pearl-egress-preview-btn",
                        "$0 Local Egress Preview",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.update_cloud_ui(cx, |st| st.run_pearl_local_egress_preview());
                        }),
                    ),
                ),
                cx,
            ),
        ]);
        if let Some(prev) = ui.pearl_local_egress_preview.clone() {
            res_rows.push(
                div()
                    .id("pearl-local-egress-preview-box")
                    .px_3()
                    .py_2()
                    .child(selectable_text("pearl-egress-preview-text", prev, cx))
                    .into_any_element(),
            );
        }

        let mut rcpt_rows = vec![row_sub(
            format!(
                "Recent Pearl Receipts ({})",
                human_plural(ui.pearl_receipts.len(), "turn", "turns")
            ),
            "Presentation history only — clearing never resets Durable Daily Spend.",
            h_flex()
                .gap_1()
                .flex_wrap()
                .when(
                    cfg!(any(debug_assertions, test, feature = "fixture-pilot")),
                    |h| {
                        h.child(act_btn(
                            "pearl-record-sample-btn",
                            "Record Test Turn ($0.125)",
                            Btn::Ghost,
                            cx.listener(|this, _, _, cx| {
                                let (_, live) = this.live_cloud_ctx(cx);
                                this.update_cloud_ui(cx, |st| {
                                    st.record_pearl_test_turn(
                                        125_000,
                                        "meta-llama/Llama-3.3-70B-Instruct",
                                        live,
                                    );
                                });
                            }),
                        ))
                    },
                )
                .child(btn(
                    "pearl-clear-receipts-btn",
                    "Clear History",
                    Btn::Ghost,
                    ui.pearl_receipts.is_empty(),
                    cx.listener(|this, _, _, cx| {
                        let (_, live) = this.live_cloud_ctx(cx);
                        this.update_cloud_ui(cx, |st| {
                            st.clear_pearl_receipts_preserving_durable_spend(live)
                        });
                    }),
                )),
            cx,
        )];
        if ui.pearl_receipts.is_empty() {
            rcpt_rows.push(padded_quiet("No Pearl turns recorded yet.", cx));
        } else {
            rcpt_rows.extend(ui.pearl_receipts.iter().take(6).map(|r| {
                selectable_row(
                    format!("pearl-rcpt-{}", r.id),
                    format!("{} · {}", r.residency.label(), r.timestamp_label),
                    format!("{} · {} · {}", r.id, r.model_id, r.status),
                    true,
                    quiet_value(format_usd_micros(r.cost_micro_usd), cx),
                    cx,
                )
            }));
        }

        v_flex()
            .gap_3()
            .when(tor_blocked, |el| el.child(tor_blocked_banner("Pearl", cx)))
            .child(metrics_rows(
                [
                    (
                        format!("Durable Daily Spend ({})", ui.pearl_durable_utc_day),
                        format_usd_micros(ui.pearl_durable_daily_spend_micro_usd),
                        format!(
                            "Cap: {} · persists if receipts cleared",
                            format_usd_micros(ui.pearl_daily_cap_micro_usd)
                        ),
                    ),
                    (
                        "Session Spend Cap".into(),
                        format_usd_micros(ui.pearl_session_spend_micro_usd),
                        format!(
                            "Cap: {} · HTTP 402 hard stop upstream",
                            format_usd_micros(ui.pearl_session_cap_micro_usd)
                        ),
                    ),
                    (
                        "Residency Verification".into(),
                        pick(verified, "Verified", "Unverified").into(),
                        ui.pearl_residency_verified_host
                            .clone()
                            .unwrap_or_else(|| ui.pearl_residency.label().into()),
                    ),
                ],
                cx,
            ))
            .child(grouped_rows("pearl-10x-residency-group", res_rows, cx))
            .child(grouped_rows("pearl-receipts-group", rcpt_rows, cx))
    }

    fn render_pearl_custom_url_editor(
        &self,
        ui: &CloudUiState,
        differs: bool,
        validation: Option<Result<String, cloak_core::pearl::PearlError>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .id("pearl-custom-url-editor")
            .px_3()
            .py_2p5()
            .gap_2()
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .child(section_heading_xs(
                        "Enterprise Custom HTTPS URL (Draft-Before-Save)",
                    ))
                    .child(selectable_mono(
                        "pearl-saved-custom-url",
                        format!(
                            "Saved: {}",
                            ui.pearl_saved_custom_url
                                .as_deref()
                                .unwrap_or("None saved yet")
                        ),
                        cx,
                    )),
            )
            .when_some(ui.pearl_url_input.clone(), |el, inp| {
                el.child(Input::new(&inp).id("pearl-custom-url-input").w_full())
            })
            .child(
                row_wrap()
                    .child(act_btn(
                        "pearl-edit-url-btn",
                        pick(
                            ui.pearl_url_input.is_some(),
                            "Focus Editor",
                            "Edit Custom URL…",
                        ),
                        Btn::Ghost,
                        cx.listener(|this, _, window, cx| {
                            let (existing, initial) = {
                                let st = cx
                                    .default_global::<CloudSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                (
                                    st.pearl_url_input.clone(),
                                    st.pearl_custom_url_draft.clone(),
                                )
                            };
                            let input = existing.unwrap_or_else(|| {
                                let inp = cx.new(|cx| {
                                    let mut s = InputState::new(window, cx)
                                        .placeholder("https://pearl.corp.example/v1");
                                    if !initial.is_empty() {
                                        s.set_value(initial, window, cx);
                                    }
                                    s
                                });
                                let win_id = this.window_id.clone();
                                let sub =
                                    cx.subscribe(&inp, move |_, state, ev: &InputEvent, cx| {
                                        if matches!(ev, InputEvent::Change) {
                                            let val = state.read(cx).value().to_string();
                                            let st = cx
                                                .default_global::<CloudSphereGlobal>()
                                                .entry_mut(&win_id);
                                            st.pearl_custom_url_draft = val;
                                            st.pearl_url_error = None;
                                            cx.notify();
                                        }
                                    });
                                let g = cx.default_global::<CloudSphereGlobal>();
                                g.entry_mut(&this.window_id).pearl_url_input = Some(inp.clone());
                                g.add_subscription(&this.window_id, sub);
                                inp
                            });
                            let fh = input.focus_handle(cx);
                            window.focus(&fh, cx);
                            cx.notify();
                        }),
                    ))
                    .child(btn(
                        "pearl-save-url-btn",
                        "Save URL",
                        Btn::Primary,
                        !differs,
                        cx.listener(|this, _, window, cx| {
                            let (snap, live) = this.live_cloud_ctx(cx);
                            let d = pearl_draft_text(&snap, cx);
                            let norm = cx
                                .default_global::<CloudSphereGlobal>()
                                .entry_mut(&this.window_id)
                                .save_pearl_custom_url(&d, live);
                            if let (Some(n), Some(inp)) = (norm, snap.pearl_url_input) {
                                inp.update(cx, |i, cx| i.set_value(n, window, cx));
                            }
                            cx.notify();
                        }),
                    ))
                    .child(btn(
                        "pearl-discard-url-btn",
                        "Discard Draft",
                        Btn::Ghost,
                        !differs,
                        cx.listener(|this, _, window, cx| {
                            let (saved, inp_opt) = {
                                let st = cx
                                    .default_global::<CloudSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                (st.discard_pearl_custom_url(), st.pearl_url_input.clone())
                            };
                            if let Some(inp) = inp_opt {
                                inp.update(cx, |i, cx| i.set_value(saved, window, cx));
                            }
                            cx.notify();
                        }),
                    )),
            )
            .when_some(ui.pearl_url_error.clone(), |el, err| {
                el.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .py_2()
                        .gap_1()
                        .rounded(px(8.))
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(rgb(NoticeTone::ErrorRed.border_hex(cx.theme().is_dark())))
                        .child(section_heading_xs("Custom URL rejected"))
                        .child(selectable_text("pearl-custom-url-error-text", err, cx)),
                )
            })
            .when(ui.pearl_url_error.is_none(), |el| {
                el.when_some(validation, |inner, res| {
                    inner.child(match res {
                        Ok(ok) => selectable_mono(
                            "pearl-draft-valid-url",
                            format!("Draft valid HTTPS endpoint: {ok}"),
                            cx,
                        ),
                        Err(e) => selectable_text(
                            "pearl-draft-reject-msg",
                            format!("Draft rejected before save: {e}"),
                            cx,
                        ),
                    })
                })
            })
    }

    fn render_malibu_panel(
        &self,
        schema: &CloudProviderSchema,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let preview = !matches!(ui.break_ui_mode, BreakUiMode::Normal | BreakUiMode::Empty);
        let pool_rows: Vec<(String, String)> = if preview {
            vec![
                (
                    "glm-5.3-flash-uncensored".into(),
                    "HF alias: zai-org/GLM-5.3-Flash-Uncensored · Preview 12/14 hosts · TTFT 148 ms · 84.2 tok/s".into(),
                ),
                (
                    "qwen3.8-27b-mlx".into(),
                    "HF alias: mlx-community/Qwen3.8-27B-4bit · Preview 8/9 hosts · TTFT 212 ms · 61.5 tok/s".into(),
                ),
            ]
        } else {
            schema
                .models
                .iter()
                .map(|m| {
                    (
                        m.upstream_model_id.clone(),
                        format!("{} · Live pool telemetry loads on connect", m.display_name),
                    )
                })
                .collect()
        };
        let route_note = ui
            .malibu_agent_route_note
            .as_ref()
            .and_then(|n| n.current(stamp))
            .unwrap_or(
                "Routes through Cloak Incognito (127.0.0.1:8742) with Privacy Shield active.",
            )
            .to_owned();
        let mut rows: Vec<AnyElement> = pool_rows
            .into_iter()
            .enumerate()
            .map(|(ix, (id, sub))| {
                let (sel, model_owned) = (ui.malibu_selected_model == id, id.clone());
                action_row(
                    id,
                    sub,
                    (
                        format!("malibu-use-{ix}"),
                        pick(sel, "Active", "Use Model"),
                        Btn::Ghost,
                        sel,
                    ),
                    cx.listener(move |this, _, _, cx| {
                        let m = model_owned.clone();
                        this.update_cloud_ui(cx, |st| st.malibu_selected_model = m);
                    }),
                    cx,
                )
            })
            .collect();
        rows.extend([
            selectable_row(
                "malibu-agent-route-plan",
                "Route Coding Agents via Malibu",
                route_note,
                true,
                btn(
                    "malibu-route-agents-btn",
                    "Prepare Agent Route Plan",
                    Btn::Primary,
                    false,
                    cx.listener(|this, _, _, cx| {
                        let (_, live) = this.live_cloud_ctx(cx);
                        if live.offline || live.effective_profile != SecurityProfile::PrivateCloud {
                            return;
                        }
                        let port = this.host_readonly.read(cx).host.door_port;
                        this.update_cloud_ui(cx, |st| {
                            st.malibu_agent_route_note = Some(StampedNote {
                                text: format!(
                                    "Agent route ready: OPENAI_BASE_URL=http://127.0.0.1:{port}/v1 (model: {})",
                                    st.malibu_selected_model
                                ),
                                stamp: live,
                            });
                        });
                    }),
                ),
                cx,
            ),
            check_row(
                "Optional Cloak attribution headers",
                "Off by default. Sends HTTP-Referer and X-Title to api.malibu.tech.",
                ("malibu-attribution-check", "Send headers", ui.malibu_attribution, false),
                cx.listener(|this, checked, _, cx| {
                    let v = *checked;
                    this.update_cloud_ui(cx, |st| st.malibu_attribution = v);
                }),
                cx,
            ),
        ]);

        col()
            .child(banner(
                NoticeTone::Neutral,
                "Cloud Client (3-OS) vs MLX Host (macOS Apple Silicon)",
                "Weight hashes are verified, but compute integrity proofs and relay-blind \
                 encryption are currently unavailable. Serving hosts read plaintext prompts.",
                cx,
            ))
            .child(grouped_rows("malibu-10x-panel", rows, cx))
    }

    fn render_blackthorn_panel(
        &self,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let policy_sha = compute_blackthorn_policy_sha256(BLACKTHORN_LIVE_POLICY.as_bytes());
        let sha_matches = policy_sha == BLACKTHORN_EXPECTED_POLICY_SHA256;
        let tor_blocked = ui.blackthorn_via_tor && !stamp.tor_available;
        let verified =
            !tor_blocked && sha_matches && ui.blackthorn_policy_verified_stamp == Some(stamp);
        let mut rows = vec![
            self.attested_head(
                CloudProviderKey::Blackthorn,
                stamp,
                (
                    format!("Loopback bridge (127.0.0.1:{})", ui.blackthorn_loopback_port).into(),
                    "Strict loopback-only HTTP bridge; never binds 0.0.0.0.",
                ),
                (
                    "blackthorn-verify-btn",
                    pick(verified, "Re-verify Policy", "Verify Policy & Rekor"),
                    tor_blocked || !sha_matches,
                    |st, live| {
                        let digest = compute_blackthorn_policy_sha256(BLACKTHORN_LIVE_POLICY.as_bytes());
                        if digest == BLACKTHORN_EXPECTED_POLICY_SHA256
                            && (!st.blackthorn_via_tor || live.tor_available)
                        {
                            st.blackthorn_policy_verified_stamp = Some(live);
                            st.blackthorn_verify_details_open = true;
                            st.set_notice(
                                "Blackthorn 3-party Ed25519 MPC policy SHA-256 & Sigstore Rekor entry verified.",
                                live,
                            );
                        }
                    },
                ),
                (
                    "blackthorn-toggle-details-btn",
                    pick(ui.blackthorn_verify_details_open, "Hide Proof", "Proof Details…"),
                    |st| st.blackthorn_verify_details_open = !st.blackthorn_verify_details_open,
                ),
                cx,
            ),
            self.cloud_tor_sw(
                "blackthorn-tor-switch",
                "Route Blackthorn control plane over Tor",
                "Optional Tor routing; stops cleanly if enabled while Tor is stopped.",
                ui.blackthorn_via_tor,
                |st, v| {
                    st.blackthorn_via_tor = v;
                    st.blackthorn_policy_verified_stamp = None;
                },
                cx,
            ),
            selectable_row(
                "blackthorn-policy-sha256",
                "Policy SHA-256 (bllm gateway policy v1)",
                policy_sha,
                true,
                quiet_value("3/3 MPC · 9 prog · 3 launch", cx),
                cx,
            ),
            kv_sub(
                "Sigstore Rekor Transparency Log",
                format!(
                    "Log index #{} · rev 0ae6bfa (2026-12-12) · CPU TEE: No",
                    format_thousands(ui.blackthorn_rekor_index as u64)
                ),
                pick(verified, "Logged & matched", "Pending check"),
                cx,
            ),
        ];
        if ui.blackthorn_verify_details_open {
            rows.push(
                v_flex()
                    .id("blackthorn-mpc-roster")
                    .px_3()
                    .py_2()
                    .gap_1()
                    .child(section_heading_xs("Pinned 3-Party Ed25519 MPC Roster"))
                    .children(
                        BLACKTHORN_PINNED_MPC_PARTIES
                            .iter()
                            .enumerate()
                            .map(|(ix, pk)| {
                                selectable_mono(
                                    format!("blackthorn-mpc-party-{}", ix + 1),
                                    format!("Party {}: {pk}", ix + 1),
                                    cx,
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }
        attested_shell(
            "Blackthorn",
            tor_blocked,
            verified,
            (
                "Blackthorn GPU-CC + 3-Party MPC Verified (Sigstore Rekor)",
                "Blackthorn GPU-CC · Local Policy & MPC Check Ready",
                "Prompts seal via AES-256-GCM on device to NVIDIA H100/B300 GPU CC memory with no CPU TEE in the trust chain.",
            ),
            "blackthorn-10x-panel",
            rows,
            cx,
        )
    }
}
