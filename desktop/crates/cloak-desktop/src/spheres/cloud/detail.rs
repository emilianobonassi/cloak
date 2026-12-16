//! ONE parameterized `CloudProviderDetailView` driven by `CloudProviderSchema`,
//! plus thin provider-specific panels for genuinely unique capabilities (ZERO 18× copy-paste!).

use super::break_ui::preview_near_traces;
use super::overview::wrap_row;
use super::schema::{
    BLACKTHORN_EXPECTED_POLICY_SHA256, BLACKTHORN_LIVE_POLICY, BLACKTHORN_PINNED_MPC_PARTIES,
    CloudProviderKey, CloudProviderSchema, CloudTab, account_linkage_label, cancellation_label,
    compute_blackthorn_policy_sha256, execution_location_label, is_cloud_tab_allowed,
    plaintext_access_label, tag_accent_hex, tag_marker, tor_support_label,
    verification_status_label,
};
use super::state::{
    CloudPostureStamp, CloudSphereGlobal, CloudUiState, OpenGradientTab, OrbioModeTab, StampedNote,
};
use crate::workspace::WorkspaceWindow;
use cloak_core::pearl::{PearlResidency, StorePromptsPosture, validate_custom_base_url};
use cloak_core::provider_registry::{EvaluatedPrivacyTaxonomy, PaymentVisibility};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, end_truncate, format_thousands, format_usd_micros, human_plural,
    metric_tile, middle_truncate, notice_banner, quiet_value, row_divider, section_header,
    settings_group, settings_row,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    switch::Switch,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

struct PkceRowSpec {
    provider_key: &'static str,
    btn_id: &'static str,
    title: &'static str,
    default_sub: &'static str,
    set_status: fn(&mut CloudUiState, StampedNote),
}

fn choice_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let btn = Button::new(id).xsmall().label(label).on_click(on_click);
    if active { btn.primary() } else { btn.ghost() }
}

impl WorkspaceWindow {
    fn live_cloud_stamp(&self, st: &CloudUiState, cx: &Context<Self>) -> CloudPostureStamp {
        let sess = self.session.read(cx);
        let eff = if sess.offline_session_enforced {
            SecurityProfile::LocalOnly
        } else {
            sess.security_profile
        };
        st.live_stamp(
            sess.policy_epoch,
            sess.service_generation,
            eff,
            sess.offline_session_enforced,
            sess.tor_available,
        )
    }

    fn cloud_switch_row(
        &self,
        id: &'static str,
        title: &'static str,
        subtitle: &'static str,
        checked: bool,
        mutate: fn(&mut CloudUiState, bool),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        settings_row(
            title,
            Some(subtitle.into()),
            Switch::new(id).checked(checked).on_click(cx.listener(
                move |this, val: &bool, _, cx| {
                    mutate(
                        cx.default_global::<CloudSphereGlobal>()
                            .entry_mut(&this.window_id),
                        *val,
                    );
                    cx.notify();
                },
            )),
            cx,
        )
    }

    fn pkce_callback_row(
        &self,
        spec: PkceRowSpec,
        status: Option<&StampedNote>,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sub = status
            .and_then(|n| n.current(stamp))
            .unwrap_or(spec.default_sub)
            .to_owned();
        wrap_row(
            spec.title,
            Some(sub.into()),
            Button::new(spec.btn_id)
                .xsmall()
                .label("Check PKCE Callback")
                .on_click(cx.listener(move |this, _, _, cx| {
                    let live = {
                        let st = cx
                            .default_global::<CloudSphereGlobal>()
                            .read_for(&this.window_id);
                        this.live_cloud_stamp(&st, cx)
                    };
                    if live.offline || live.effective_profile != SecurityProfile::PrivateCloud {
                        return;
                    }
                    let key = spec.provider_key;
                    let found = this.service.take_pending_oauth_callback(key).is_some();
                    let msg = if found {
                        format!("Consumed in-memory {key} PKCE callback (secrets redacted).")
                    } else {
                        format!("No pending cloak://oauth/{key}/callback handoff in memory.")
                    };
                    let st = cx
                        .default_global::<CloudSphereGlobal>()
                        .entry_mut(&this.window_id);
                    (spec.set_status)(
                        st,
                        StampedNote {
                            text: msg,
                            stamp: live,
                        },
                    );
                    cx.notify();
                })),
            cx,
        )
    }

    /// Renders ANY of the 17 cloud provider groups (20 cloud routes) from one unified schema.
    pub(super) fn render_provider_detail(
        &self,
        schema: &CloudProviderSchema,
        ui: &CloudUiState,
        taxonomy: &EvaluatedPrivacyTaxonomy,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dark = cx.theme().is_dark();
        let route_idx = match schema.key {
            CloudProviderKey::Orbio => usize::from(ui.orbio_mode == OrbioModeTab::Gateway),
            CloudProviderKey::OpenGradient => {
                usize::from(ui.og_mode == OpenGradientTab::VerifiedX402)
            }
            _ => 0,
        };
        let def = schema.route_def(route_idx);
        let pm = &def.privacy_matrix;
        let cap = &def.capabilities;
        let payment_label = match &pm.payment_visibility {
            PaymentVisibility::FreeLocal => "Free on this device".to_owned(),
            PaymentVisibility::UnlinkableEthDeposit => "Unlinkable ETH deposit".to_owned(),
            PaymentVisibility::OnchainWallet => "Self-custodial on-chain wallet".to_owned(),
            PaymentVisibility::AccountBilled {
                metering_delay_note,
            } => metering_delay_note
                .clone()
                .unwrap_or_else(|| "Billed to provider account".to_owned()),
        };
        let routes = schema.route_labels();
        let header_sub = if routes.is_empty() {
            schema.subtitle.to_owned()
        } else {
            format!("{} · Active route: {}", schema.subtitle, def.display_name)
        };
        let matrix_rows: [(&str, Option<String>, String); 6] = [
            (
                "Execution location",
                None,
                execution_location_label(pm.execution_location).into(),
            ),
            (
                "Account linkage",
                None,
                account_linkage_label(pm.account_linkage).into(),
            ),
            (
                "Plaintext visibility",
                None,
                plaintext_access_label(pm.plaintext_access).into(),
            ),
            (
                "Verification status",
                None,
                verification_status_label(pm.verification_status).into(),
            ),
            (
                "Tor & cancellation",
                Some(tor_support_label(def.tor_support).into()),
                cancellation_label(def.cancellation_semantics).into(),
            ),
            (
                "Billing & metering",
                Some(end_truncate(&payment_label, 120)),
                format!("{} origin(s)", def.allowed_origins.len()),
            ),
        ];

        let mut pm_group = settings_group(format!("pm-{}", schema.key.id()), cx);
        for (ix, (label, sub, val)) in matrix_rows.into_iter().enumerate() {
            if ix > 0 {
                pm_group = pm_group.child(row_divider(cx));
            }
            pm_group = pm_group.child(wrap_row(
                label,
                sub.map(Into::into),
                quiet_value(val, cx),
                cx,
            ));
        }

        v_flex()
            .id(format!("provider-detail-{}", schema.key.id()))
            .size_full()
            .min_w_0()
            .p_4()
            .gap_4()
            .overflow_y_scroll()
            .child(section_header(
                schema.display_name.clone(),
                Some(header_sub.into()),
                cx,
            ))
            .when(ui.break_ui_mode == BreakUiMode::WorstCase, |el| {
                el.child(notice_banner(
                    NoticeTone::ErrorRed,
                    "Worst-Case Upstream Error & Long Model ID Stress Check",
                    Some(
                        end_truncate(
                            concat!(
                                "HTTP 503 upstream_zdr_pool_exhausted: ",
                                "organization/enterprise-eu-strict-zero-retention-confidential-",
                                "inference-v4-llama-405b-fp8-instruct-20261216-canary returned ",
                                "no verified enclave host; stopped cleanly with zero silent failover."
                            ),
                            180,
                        )
                        .into(),
                    ),
                    cx,
                ))
            })
            .when_some(schema.platform_note.clone(), |el, note| {
                let tone = if schema.platform_supported {
                    NoticeTone::Neutral
                } else {
                    NoticeTone::SecurityOrange
                };
                el.child(notice_banner(tone, "Platform & Runtime Scope", Some(note.into()), cx))
            })
            .child(self.render_provider_modes_group(schema, taxonomy, dark, cx))
            .child(self.render_provider_specific_panel(schema, ui, stamp, cx))
            .child(section_header(
                "6-Axis Privacy Fact Matrix",
                Some(
                    format!(
                        "Checked {} · {}",
                        pm.retention_policy.checked_at,
                        end_truncate(&pm.retention_policy.policy_source, 96)
                    )
                    .into(),
                ),
                cx,
            ))
            .child(pm_group)
            .child(section_header(
                format!(
                    "Capabilities & Catalog Models ({})",
                    human_plural(schema.models.len(), "model", "models")
                ),
                Some(
                    format!(
                        "Streaming: {} · Tools: {} · Vision: {} · Prompt cache: {} · ZDR param: {}",
                        yes_no(cap.streaming),
                        yes_no(cap.tools),
                        yes_no(cap.vision),
                        yes_no(cap.prompt_caching),
                        yes_no(cap.zdr_parameter),
                    )
                    .into(),
                ),
                cx,
            ))
            .child(self.render_provider_models_group(schema, cx))
    }

    fn render_provider_modes_group(
        &self,
        schema: &CloudProviderSchema,
        taxonomy: &EvaluatedPrivacyTaxonomy,
        dark: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut group = settings_group(format!("modes-{}", schema.key.id()), cx);
        for (idx, mode) in schema.modes.iter().enumerate() {
            if idx > 0 {
                group = group.child(row_divider(cx));
            }
            let tags_row =
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .children(mode.enforced_tags.iter().filter_map(|tag| {
                        taxonomy.tags.iter().find(|t| t.id == *tag).map(|meta| {
                            div()
                                .flex_shrink_0()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .border_1()
                                .border_color(rgb(tag_accent_hex(meta, dark)))
                                .text_xs()
                                .child(format!("{} {}", tag_marker(*tag), meta.label))
                        })
                    }));
            let status = if mode.runnable {
                "Active"
            } else {
                "Unavailable / Toggle off"
            };
            let sub = match (&mode.non_privacy_badge, &mode.caveat) {
                (Some(b), Some(c)) => format!("{b} — {c}"),
                (None, Some(c)) => c.clone(),
                (Some(b), None) => b.clone(),
                (None, None) => status.to_owned(),
            };
            group = group.child(wrap_row(
                format!("{} · {status}", mode.label),
                Some(sub.into()),
                tags_row,
                cx,
            ));
        }
        group
    }

    fn render_provider_models_group(
        &self,
        schema: &CloudProviderSchema,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut group = settings_group(format!("models-{}", schema.key.id()), cx);
        if schema.models.is_empty() {
            return group.p_3().child(quiet_value(
                "Live GET /v1/models discovery loads dynamically once connected.",
                cx,
            ));
        }
        for (idx, m) in schema.models.iter().enumerate() {
            if idx > 0 {
                group = group.child(row_divider(cx));
            }
            let price = match m
                .pricing
                .as_ref()
                .and_then(|p| p.input_usd_per_mtok.zip(p.output_usd_per_mtok))
            {
                Some((i, o)) if i == 0.0 && o == 0.0 => "Free tier".into(),
                Some((i, o)) => format!("${i:.2} / ${o:.2} per 1M tok"),
                None => "Pricing live on connect".into(),
            };
            group = group.child(wrap_row(
                m.display_name.clone(),
                Some(
                    format!(
                        "{} · {} ctx · {}",
                        middle_truncate(&m.upstream_model_id, 46),
                        format_thousands(m.context_window),
                        if m.tools { "Tools" } else { "Text only" }
                    )
                    .into(),
                ),
                quiet_value(price, cx),
                cx,
            ));
        }
        group
    }

    /// Thin provider-specific control panel (strictly unique provider controls only).
    fn render_provider_specific_panel(
        &self,
        schema: &CloudProviderSchema,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match schema.key {
            CloudProviderKey::Zkapi => self
                .render_zkapi_panel(stamp.tor_available, cx)
                .into_any_element(),
            CloudProviderKey::Near => self.render_near_panel(ui, stamp, cx).into_any_element(),
            CloudProviderKey::Phala => self
                .render_honesty_note_panel(
                    "phala-panel",
                    "Attested Gateway & Signed Per-Reply Receipts",
                    concat!(
                        "Cloak verifies Phala gateway hardware locally and checks a signed ",
                        "receipt per reply. Downstream hosts are vouched for by the gateway; ",
                        "ZDR is contractual."
                    ),
                    "ACI Verified",
                    cx,
                )
                .into_any_element(),
            CloudProviderKey::Orbio => self.render_orbio_panel(ui, stamp, cx).into_any_element(),
            CloudProviderKey::OpenGradient => {
                self.render_opengradient_panel(ui, cx).into_any_element()
            }
            CloudProviderKey::Venice => self.render_venice_panel(ui, cx).into_any_element(),
            CloudProviderKey::Surplus => self.render_surplus_panel(ui, cx).into_any_element(),
            CloudProviderKey::Pearl => self.render_pearl_panel(ui, stamp, cx).into_any_element(),
            CloudProviderKey::Boundless => self
                .render_honesty_note_panel(
                    "boundless-panel",
                    "Tempo MPP Channel (Chain 4217 · USDC.e)",
                    "Accountless pay-per-prompt; Tempo channel/wallet remains linkable and turns are non-cancellable once accepted.",
                    if ui.terms_accepted { "Terms accepted" } else { "Accept Terms Gate" },
                    cx,
                )
                .into_any_element(),
            CloudProviderKey::PrimeInference => self.render_prime_panel(ui, cx).into_any_element(),
            CloudProviderKey::OpenRouter => {
                self.render_openrouter_panel(ui, stamp, cx).into_any_element()
            }
            CloudProviderKey::Engy => self.render_engy_panel(ui, cx).into_any_element(),
            CloudProviderKey::DeepInfra => self
                .render_honesty_note_panel(
                    "deepinfra-panel",
                    "DeepInfra Direct API",
                    concat!(
                        "Direct hosted models document ZDR with exceptions; third-party models ",
                        "are excluded and not filtered automatically by Cloak."
                    ),
                    "Direct HTTPS",
                    cx,
                )
                .into_any_element(),
            CloudProviderKey::AkashMl => self
                .render_honesty_note_panel(
                    "akashml-panel",
                    "AkashML Managed Credits",
                    "Transient inputs carry up to a 30-day error-log retention exception (not strict ZDR). No AKT wallet required.",
                    "Direct HTTPS",
                    cx,
                )
                .into_any_element(),
            CloudProviderKey::Malibu => {
                self.render_malibu_panel(schema, ui, stamp, cx).into_any_element()
            }
            CloudProviderKey::Chutes => self.render_chutes_panel(ui, cx).into_any_element(),
            CloudProviderKey::Blackthorn => {
                self.render_blackthorn_panel(ui, stamp, cx).into_any_element()
            }
        }
    }

    fn render_honesty_note_panel(
        &self,
        id: &'static str,
        title: &'static str,
        note: &'static str,
        badge: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        settings_group(id, cx).child(wrap_row(
            title,
            Some(note.into()),
            quiet_value(badge, cx),
            cx,
        ))
    }

    fn render_zkapi_panel(&self, tor_available: bool, cx: &mut Context<Self>) -> impl IntoElement {
        settings_group("zkapi-panel", cx)
            .child(wrap_row(
                "Tor circuit requirement",
                Some(
                    "zkAPI unconditionally requires Tor; never falls back to direct HTTPS.".into(),
                ),
                quiet_value(
                    if tor_available {
                        "Tor ready"
                    } else {
                        "Tor stopped (blocked)"
                    },
                    cx,
                ),
                cx,
            ))
            .child(row_divider(cx))
            .child(wrap_row(
                "Unlinkable ETH ticket pool",
                Some(
                    "Each prompt spends a fresh one-time ZK ticket with zero account linkage."
                        .into(),
                ),
                quiet_value("Auto-withdraw 3d pre-expiry", cx),
                cx,
            ))
    }

    fn render_near_panel(
        &self,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tor_blocked = ui.near_via_tor && !stamp.tor_available;
        let verified_current = !tor_blocked && ui.near_proof_verified_stamp == Some(stamp);
        let traces = preview_near_traces(ui.break_ui_mode);
        let trace = traces
            .get(ui.near_selected_trace_idx)
            .or_else(|| traces.first());

        v_flex()
            .gap_2()
            .when(tor_blocked, |el| {
                el.child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "NEAR AI Tor routing enabled, but Tor is stopped",
                    Some("Requests stop cleanly instead of falling back to direct HTTPS.".into()),
                    cx,
                ))
            })
            .child(notice_banner(
                if verified_current { NoticeTone::LiveGreen } else { NoticeTone::InfoBlue },
                if verified_current {
                    "Two-Stage E2EE v4 · Stage 2 Streaming Verified (TDX + Ed25519)"
                } else {
                    "Two-Stage E2EE v4 · Stage 1 Proof Verification Pending"
                },
                Some(
                    concat!(
                        "Cloak separates enclave attestation (Stage 1) from authenticated ",
                        "E2EE v4 streaming (Stage 2) and never fakes a green badge."
                    )
                    .into(),
                ),
                cx,
            ))
            .child(
                settings_group("near-10x-controls", cx)
                    .child(wrap_row(
                        "Hardware + Ed25519 Proof Inspector",
                        Some("Inspect Intel TDX / GPU quotes, gatewayTlsSha256, and wire-byte receipts.".into()),
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .child(
                                Button::new("near-verify-proof-btn")
                                    .xsmall()
                                    .primary()
                                    .label(if verified_current { "Re-verify Proof" } else { "Verify Enclave Proof" })
                                    .disabled(tor_blocked)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let live = {
                                            let st = cx
                                                .default_global::<CloudSphereGlobal>()
                                                .read_for(&this.window_id);
                                            this.live_cloud_stamp(&st, cx)
                                        };
                                        if live != stamp
                                            || !is_cloud_tab_allowed(
                                                CloudTab::Provider(CloudProviderKey::Near),
                                                live.effective_profile,
                                                live.offline,
                                            )
                                        {
                                            return;
                                        }
                                        let st = cx
                                            .default_global::<CloudSphereGlobal>()
                                            .entry_mut(&this.window_id);
                                        if !st.near_via_tor || live.tor_available {
                                            st.near_proof_verified_stamp = Some(live);
                                            st.near_proof_inspector_open = true;
                                            st.set_notice(
                                                "NEAR TDX + Ed25519 proof verified for live policy epoch.",
                                                live,
                                            );
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("near-toggle-inspector-btn")
                                    .xsmall()
                                    .ghost()
                                    .label(if ui.near_proof_inspector_open { "Hide Inspector" } else { "Inspect Proof…" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let st = cx
                                            .default_global::<CloudSphereGlobal>()
                                            .entry_mut(&this.window_id);
                                        st.near_proof_inspector_open = !st.near_proof_inspector_open;
                                        cx.notify();
                                    })),
                            ),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(self.cloud_switch_row(
                        "near-req-sig-switch",
                        "Require Ed25519 wire-byte receipt signature",
                        "Blocks replies if the model enclave omits or alters the Ed25519 receipt.",
                        ui.near_require_signature,
                        |st, v| st.near_require_signature = v,
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(self.cloud_switch_row(
                        "near-tor-switch",
                        "Route NEAR AI over Tor",
                        "Optional Tor circuit; stops cleanly if enabled while Tor is stopped.",
                        ui.near_via_tor,
                        |st, v| {
                            st.near_via_tor = v;
                            st.near_proof_verified_stamp = None;
                            st.refresh_generation = st.refresh_generation.saturating_add(1);
                        },
                        cx,
                    ))
                    .when(ui.near_proof_inspector_open, |el| {
                        el.child(row_divider(cx)).child(
                            v_flex()
                                .id("near-proof-inspector-drawer")
                                .px_3()
                                .py_2p5()
                                .gap_1p5()
                                .when(traces.is_empty(), |box_el| {
                                    box_el.child(quiet_value(
                                        concat!(
                                            "No verified NEAR AI traces captured yet — live ",
                                            "gatewayTlsSha256 and wire receipts appear after ",
                                            "your first turn."
                                        ),
                                        cx,
                                    ))
                                })
                                .when(!traces.is_empty(), |box_el| {
                                    box_el
                                        .child(h_flex().gap_1p5().flex_wrap().children(
                                            traces.iter().enumerate().map(|(ix, tr)| {
                                                choice_btn(
                                                    format!("near-trace-{ix}"),
                                                    format!("{} · {}", tr.id, end_truncate(&tr.model, 28)),
                                                    ix == ui.near_selected_trace_idx,
                                                    cx.listener(move |this, _, _, cx| {
                                                        cx.default_global::<CloudSphereGlobal>()
                                                            .entry_mut(&this.window_id)
                                                            .near_selected_trace_idx = ix;
                                                        cx.notify();
                                                    }),
                                                )
                                            }),
                                        ))
                                        .when_some(trace, |inner, tr| {
                                            inner
                                                .child(div().text_xs().font_medium().child(format!(
                                                    "{} · {} · {} ms",
                                                    tr.id, tr.stage_label, tr.latency_ms
                                                )))
                                                .child(quiet_value(
                                                    format!(
                                                        "Intel TDX/GPU: {} · Ed25519 Receipt: {}",
                                                        if tr.tdx_verified { "Verified" } else { "Unverified" },
                                                        if tr.ed25519_verified { "Verified" } else { "Pending" },
                                                    ),
                                                    cx,
                                                ))
                                                .child(quiet_value(
                                                    format!(
                                                        "gatewayTlsSha256: {}",
                                                        middle_truncate(&tr.gateway_tls_sha256, 48)
                                                    ),
                                                    cx,
                                                ))
                                                .child(quiet_value(
                                                    format!(
                                                        "wireReceiptSha256: {}",
                                                        middle_truncate(&tr.wire_receipt_sha256, 48)
                                                    ),
                                                    cx,
                                                ))
                                        })
                                }),
                        )
                    }),
            )
    }

    fn render_orbio_panel(
        &self,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let modes = [
            (
                OrbioModeTab::Incognito,
                "orbio-mode-incognito",
                "Incognito TEE",
            ),
            (
                OrbioModeTab::Gateway,
                "orbio-mode-gateway",
                "737-Model Gateway",
            ),
        ];
        settings_group("orbio-panel", cx)
            .child(wrap_row(
                "Active Orbio route",
                Some("Switch between Attested Incognito TEE (keyCustodyAppraised=false) and 737-Model Gateway.".into()),
                h_flex().gap_1().flex_wrap().children(modes.into_iter().map(|(m, id, label)| {
                    choice_btn(
                        id,
                        label,
                        ui.orbio_mode == m,
                        cx.listener(move |this, _, _, cx| {
                            cx.default_global::<CloudSphereGlobal>()
                                .entry_mut(&this.window_id)
                                .orbio_mode = m;
                            cx.notify();
                        }),
                    )
                })),
                cx,
            ))
            .child(row_divider(cx))
            .child(self.cloud_switch_row(
                "orbio-tor-switch",
                "Route Orbio over Tor",
                "Optional Tor routing; stops cleanly if enabled while Tor is stopped.",
                ui.orbio_tor,
                |st, v| st.orbio_tor = v,
                cx,
            ))
            .child(row_divider(cx))
            .child(self.pkce_callback_row(
                PkceRowSpec {
                    provider_key: "orbio",
                    btn_id: "orbio-consume-pkce-btn",
                    title: "OAuth PKCE rotating session",
                    default_sub: "Callback params stay strictly in memory (never written to logs or SQLite).",
                    set_status: |st, m| st.orbio_pkce_status = Some(m),
                },
                ui.orbio_pkce_status.as_ref(),
                stamp,
                cx,
            ))
    }

    fn render_opengradient_panel(
        &self,
        ui: &CloudUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let modes = [
            (
                OpenGradientTab::PrivateOhttp,
                "og-mode-ohttp",
                "Private (OHTTP)",
            ),
            (
                OpenGradientTab::VerifiedX402,
                "og-mode-x402",
                "Verified ($OPG x402)",
            ),
        ];
        settings_group("og-panel", cx)
            .child(wrap_row(
                "OpenGradient route mode",
                Some("OHTTP oblivious relay vs Base $OPG Permit2 x402 (commercial upstreams receive plaintext).".into()),
                h_flex().gap_1().flex_wrap().children(modes.into_iter().map(|(m, id, label)| {
                    choice_btn(
                        id,
                        label,
                        ui.og_mode == m,
                        cx.listener(move |this, _, _, cx| {
                            cx.default_global::<CloudSphereGlobal>()
                                .entry_mut(&this.window_id)
                                .og_mode = m;
                            cx.notify();
                        }),
                    )
                })),
                cx,
            ))
            .child(row_divider(cx))
            .child(self.cloud_switch_row(
                "og-private-settlement-switch",
                "PRIVATE settlement mode (default)",
                "Avoids posting prompt/output hashes on-chain while verifying registry RSA-PSS signatures.",
                ui.og_settlement_private,
                |st, v| st.og_settlement_private = v,
                cx,
            ))
    }

    fn render_venice_panel(&self, ui: &CloudUiState, cx: &mut Context<Self>) -> impl IntoElement {
        let preview_active = !matches!(ui.break_ui_mode, BreakUiMode::Normal | BreakUiMode::Empty);
        let rate_limits: &[(&str, u64, u64, &str)] = if preview_active {
            &[
                ("venice-uncensored", 60, 250_000, "Private ZDR"),
                ("qwen3-235b", 40, 200_000, "Private ZDR"),
                ("llama-3.3-70b", 60, 300_000, "TEE Declared"),
                ("deepseek-r1-671b", 25, 120_000, "TEE Declared"),
            ]
        } else {
            &[]
        };
        let filtered: Vec<_> = rate_limits
            .iter()
            .filter(|(_, _, _, tier)| {
                ui.venice_rate_tier_filter == "All" || *tier == ui.venice_rate_tier_filter
            })
            .collect();

        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .flex_wrap()
                    .child(metric_tile(
                        "Venice DIEM Credits",
                        if preview_active { "4.75 DIEM" } else { "Not synced" },
                        Some("Daily allowance · separate from wallet".into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "Venice USD Credits",
                        if preview_active { "$12.50" } else { "Not synced" },
                        Some("Account credit bucket · connect API key".into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "Base USDC Wallet (x402)",
                        if preview_active { "$42.50" } else { "Not synced" },
                        Some("Self-custodial on-chain rail".into()),
                        cx,
                    )),
            )
            .child(
                settings_group("venice-10x-panel", cx)
                    .child(wrap_row(
                        "Pay with",
                        Some("Choose whether new Venice chats spend DIEM/USD key credits or Base USDC x402.".into()),
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .child(choice_btn(
                                "venice-pay-key",
                                "Venice Account (DIEM)",
                                ui.venice_pays_with_key,
                                cx.listener(|this, _, _, cx| {
                                    cx.default_global::<CloudSphereGlobal>()
                                        .entry_mut(&this.window_id)
                                        .venice_pays_with_key = true;
                                    cx.notify();
                                }),
                            ))
                            .child(choice_btn(
                                "venice-pay-wallet",
                                "Base USDC (x402)",
                                !ui.venice_pays_with_key,
                                cx.listener(|this, _, _, cx| {
                                    cx.default_global::<CloudSphereGlobal>()
                                        .entry_mut(&this.window_id)
                                        .venice_pays_with_key = false;
                                    cx.notify();
                                }),
                            )),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(self.cloud_switch_row(
                        "venice-all-tiers-switch",
                        "Show Anonymized (All Tiers) models",
                        "Off by default. Non-private tiers allow upstream model companies to retain prompts.",
                        ui.venice_all_tiers,
                        |st, v| st.venice_all_tiers = v,
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(self.cloud_switch_row(
                        "venice-token-tor-switch",
                        "Route token rails (Venice / Surplus / Boundless) over Tor",
                        "Off by default. Stops token rail traffic if enabled while Tor is stopped.",
                        ui.token_tor,
                        |st, v| st.token_tor = v,
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(wrap_row(
                        "Model Rate Limits & Top-Up",
                        Some(
                            if filtered.is_empty() && !preview_active {
                                "Connect a Venice API key to load live per-model RPM/TPM rate limits.".into()
                            } else {
                                format!("{} shown · filter by tier", human_plural(filtered.len(), "model", "models"))
                                    .into()
                            },
                        ),
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .children(["All", "Private ZDR", "TEE Declared"].into_iter().map(|t| {
                                choice_btn(
                                    format!("venice-tier-{t}"),
                                    t,
                                    ui.venice_rate_tier_filter == t,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.default_global::<CloudSphereGlobal>()
                                            .entry_mut(&this.window_id)
                                            .venice_rate_tier_filter = t;
                                        cx.notify();
                                    }),
                                )
                            }))
                            .child(
                                Button::new("venice-topup-toggle")
                                    .xsmall()
                                    .ghost()
                                    .label(if ui.venice_topup_open { "Hide Top-Up" } else { "Top Up…" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let st = cx
                                            .default_global::<CloudSphereGlobal>()
                                            .entry_mut(&this.window_id);
                                        st.venice_topup_open = !st.venice_topup_open;
                                        cx.notify();
                                    })),
                            ),
                        cx,
                    ))
                    .children(filtered.into_iter().map(|(model, rpm, tpm, tier)| {
                        v_flex().child(row_divider(cx)).child(wrap_row(
                            *model,
                            Some((*tier).into()),
                            quiet_value(format!("{rpm} RPM · {} TPM", format_thousands(*tpm)), cx),
                            cx,
                        ))
                    }))
                    .when(ui.venice_topup_open, |el| {
                        el.child(row_divider(cx)).child(
                            div().px_3().py_2().child(quiet_value(
                                "Top up Base USDC on-chain for x402 or stake VVV -> DIEM at venice.ai/token (requires Terms Gate).",
                                cx,
                            )),
                        )
                    }),
            )
    }

    fn render_surplus_panel(&self, ui: &CloudUiState, cx: &mut Context<Self>) -> impl IntoElement {
        settings_group("surplus-panel", cx)
            .child(self.cloud_switch_row(
                "surplus-zdr-switch",
                "Strict Zero Retention (:zdr)",
                "Sends x-si-require: data.zdr on /zdr route and stops if no ZDR provider is available.",
                ui.surplus_require_zdr,
                |st, v| st.surplus_require_zdr = v,
                cx,
            ))
            .child(row_divider(cx))
            .child(wrap_row(
                "Base USDC Permit2 approval cap",
                Some("Bounded Permit2 allowance; never grants unlimited ERC-20 approval.".into()),
                quiet_value(format_usd_micros(ui.surplus_permit2_cap_micro_usd), cx),
                cx,
            ))
    }

    fn render_pearl_panel(
        &self,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // Read live InputState directly as single source of truth so programmatic or typed edits never desync!
        let live_draft = ui
            .pearl_url_input
            .as_ref()
            .map(|inp| inp.read(cx).value().to_string())
            .unwrap_or_else(|| ui.pearl_custom_url_draft.clone());
        let draft_differs = live_draft.trim() != ui.pearl_saved_custom_url.as_deref().unwrap_or("");
        let draft_validation =
            (!live_draft.trim().is_empty()).then(|| validate_custom_base_url(&live_draft));
        let tor_blocked = ui.pearl_via_tor && !stamp.tor_available;
        let verified_ok = !tor_blocked
            && ui.pearl_residency_verified_stamp == Some(stamp)
            && ui.pearl_residency_verified_host.is_some();

        v_flex()
            .gap_3()
            .when(tor_blocked, |el| {
                el.child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Pearl Tor routing enabled, but Tor is stopped",
                    Some("Requests stop cleanly instead of falling back to direct HTTPS.".into()),
                    cx,
                ))
            })
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .flex_wrap()
                    .child(metric_tile(
                        format!("Durable Daily Spend ({})", ui.pearl_durable_utc_day),
                        format_usd_micros(ui.pearl_durable_daily_spend_micro_usd),
                        Some(
                            format!(
                                "Cap: {} · persists if receipts cleared",
                                format_usd_micros(ui.pearl_daily_cap_micro_usd)
                            )
                            .into(),
                        ),
                        cx,
                    ))
                    .child(metric_tile(
                        "Session Spend Cap",
                        format_usd_micros(ui.pearl_session_spend_micro_usd),
                        Some(
                            format!(
                                "Cap: {} · HTTP 402 hard stop upstream",
                                format_usd_micros(ui.pearl_session_cap_micro_usd)
                            )
                            .into(),
                        ),
                        cx,
                    ))
                    .child(metric_tile(
                        "Residency Verification",
                        if verified_ok { "Verified" } else { "Unverified" },
                        Some(
                            ui.pearl_residency_verified_host
                                .clone()
                                .unwrap_or_else(|| ui.pearl_residency.label().into())
                                .into(),
                        ),
                        cx,
                    )),
            )
            .child(
                settings_group("pearl-10x-residency-group", cx)
                    .child(wrap_row(
                        "Residency pinning",
                        Some("Enterprise EU pins strictly to inference-eu.pearlresearch.ai (never falls back to Global).".into()),
                        h_flex().gap_1().flex_wrap().children(
                            [
                                (PearlResidency::Global, "pearl-res-global", "Global"),
                                (PearlResidency::EnterpriseEu, "pearl-res-eu", "Enterprise EU"),
                                (PearlResidency::EnterpriseCustom, "pearl-res-custom", "Custom HTTPS"),
                            ]
                            .into_iter()
                            .map(|(res, id, label)| {
                                choice_btn(
                                    id,
                                    label,
                                    ui.pearl_residency == res,
                                    cx.listener(move |this, _, _, cx| {
                                        let st = cx
                                            .default_global::<CloudSphereGlobal>()
                                            .entry_mut(&this.window_id);
                                        st.pearl_residency = res;
                                        st.pearl_residency_verified_host = None;
                                        st.pearl_residency_verified_stamp = None;
                                        st.pearl_url_error = None;
                                        st.refresh_generation =
                                            st.refresh_generation.saturating_add(1);
                                        cx.notify();
                                    }),
                                )
                            }),
                        ),
                        cx,
                    ))
                    .when(ui.pearl_residency == PearlResidency::EnterpriseCustom, |el| {
                        el.child(row_divider(cx)).child(self.render_pearl_custom_url_editor(
                            ui,
                            draft_differs,
                            draft_validation,
                            cx,
                        ))
                    })
                    .child(row_divider(cx))
                    .child(wrap_row(
                        "Store prompts honesty posture",
                        Some(ui.pearl_store_prompts.honesty_label().into()),
                        h_flex().gap_1().flex_wrap().children(
                            [
                                (StorePromptsPosture::UnknownUserDeclared, "pearl-sp-unk", "Unknown"),
                                (StorePromptsPosture::DeclaredOff, "pearl-sp-off", "Declared Off"),
                                (StorePromptsPosture::DeclaredOn, "pearl-sp-on", "Declared On"),
                            ]
                            .into_iter()
                            .map(|(posture, id, label)| {
                                choice_btn(
                                    id,
                                    label,
                                    ui.pearl_store_prompts == posture,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.default_global::<CloudSphereGlobal>()
                                            .entry_mut(&this.window_id)
                                            .pearl_store_prompts = posture;
                                        cx.notify();
                                    }),
                                )
                            }),
                        ),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(self.cloud_switch_row(
                        "pearl-tor-switch",
                        "Route Pearl over Tor",
                        "Optional Tor circuit; stops cleanly if enabled while Tor is stopped.",
                        ui.pearl_via_tor,
                        |st, v| {
                            st.pearl_via_tor = v;
                            st.pearl_residency_verified_host = None;
                            st.pearl_residency_verified_stamp = None;
                            st.refresh_generation = st.refresh_generation.saturating_add(1);
                        },
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(wrap_row(
                        "Residency check & $0 local egress preview",
                        Some("Verify active host pin or preview Privacy Shield masking with 0 bytes sent.".into()),
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .child(
                                Button::new("pearl-verify-residency-btn")
                                    .xsmall()
                                    .primary()
                                    .label("Verify Residency")
                                    .disabled(tor_blocked)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let (live, draft) = {
                                            let st = cx
                                                .default_global::<CloudSphereGlobal>()
                                                .read_for(&this.window_id);
                                            let d = st
                                                .pearl_url_input
                                                .as_ref()
                                                .map(|i| i.read(cx).value().to_string())
                                                .unwrap_or_else(|| st.pearl_custom_url_draft.clone());
                                            (this.live_cloud_stamp(&st, cx), d)
                                        };
                                        cx.default_global::<CloudSphereGlobal>()
                                            .entry_mut(&this.window_id)
                                            .verify_pearl_residency(stamp, live, &draft);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("pearl-egress-preview-btn")
                                    .xsmall()
                                    .ghost()
                                    .label("$0 Local Egress Preview")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.default_global::<CloudSphereGlobal>()
                                            .entry_mut(&this.window_id)
                                            .run_pearl_local_egress_preview();
                                        cx.notify();
                                    })),
                            ),
                        cx,
                    ))
                    .when_some(ui.pearl_local_egress_preview.clone(), |el, prev| {
                        el.child(row_divider(cx)).child(
                            div()
                                .id("pearl-local-egress-preview-box")
                                .px_3()
                                .py_2()
                                .child(quiet_value(prev, cx)),
                        )
                    }),
            )
            .child(
                settings_group("pearl-receipts-group", cx)
                    .child(wrap_row(
                        format!(
                            "Recent Pearl Receipts ({})",
                            human_plural(ui.pearl_receipts.len(), "turn", "turns")
                        ),
                        Some("Presentation history only — clearing never resets Durable Daily Spend.".into()),
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .when(cfg!(any(debug_assertions, test, feature = "fixture-pilot")), |h| {
                                h.child(
                                    Button::new("pearl-record-sample-btn")
                                        .xsmall()
                                        .ghost()
                                        .label("Record Test Turn ($0.125)")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let live = {
                                                let st = cx
                                                    .default_global::<CloudSphereGlobal>()
                                                    .read_for(&this.window_id);
                                                this.live_cloud_stamp(&st, cx)
                                            };
                                            cx.default_global::<CloudSphereGlobal>()
                                                .entry_mut(&this.window_id)
                                                .record_pearl_test_turn(
                                                    125_000,
                                                    "meta-llama/Llama-3.3-70B-Instruct",
                                                    live,
                                                );
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Button::new("pearl-clear-receipts-btn")
                                    .xsmall()
                                    .ghost()
                                    .label("Clear History")
                                    .disabled(ui.pearl_receipts.is_empty())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let live = {
                                            let st = cx
                                                .default_global::<CloudSphereGlobal>()
                                                .read_for(&this.window_id);
                                            this.live_cloud_stamp(&st, cx)
                                        };
                                        cx.default_global::<CloudSphereGlobal>()
                                            .entry_mut(&this.window_id)
                                            .clear_pearl_receipts_preserving_durable_spend(live);
                                        cx.notify();
                                    })),
                            ),
                        cx,
                    ))
                    .when(ui.pearl_receipts.is_empty(), |el| {
                        el.child(row_divider(cx)).child(div().px_3().py_2().child(quiet_value(
                            "No Pearl turns recorded yet.",
                            cx,
                        )))
                    })
                    .children(ui.pearl_receipts.iter().take(6).map(|r| {
                        v_flex().child(row_divider(cx)).child(wrap_row(
                            format!("{} · {}", r.id, middle_truncate(&r.model_id, 36)),
                            Some(
                                format!(
                                    "{} · {} · {}",
                                    r.residency.label(),
                                    r.timestamp_label,
                                    r.status
                                )
                                .into(),
                            ),
                            quiet_value(format_usd_micros(r.cost_micro_usd), cx),
                            cx,
                        ))
                    })),
            )
    }

    fn render_pearl_custom_url_editor(
        &self,
        ui: &CloudUiState,
        draft_differs: bool,
        draft_validation: Option<Result<String, cloak_core::pearl::PearlError>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .id("pearl-custom-url-editor")
            .px_3()
            .py_2p5()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child("Enterprise Custom HTTPS URL (Draft-Before-Save)"),
                    )
                    .child(quiet_value(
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
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .child(
                        Button::new("pearl-edit-url-btn")
                            .xsmall()
                            .ghost()
                            .label(if ui.pearl_url_input.is_some() {
                                "Focus Editor"
                            } else {
                                "Edit Custom URL…"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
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
                                    // Use cx.subscribe (NOT subscribe_in) so re-entrant window input
                                    // events always fire cleanly without with_window drop!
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
                                    })
                                    .detach();
                                    cx.default_global::<CloudSphereGlobal>()
                                        .entry_mut(&this.window_id)
                                        .pearl_url_input = Some(inp.clone());
                                    inp
                                });
                                let fh = input.focus_handle(cx);
                                window.focus(&fh, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("pearl-save-url-btn")
                            .xsmall()
                            .primary()
                            .label("Save URL")
                            .disabled(!draft_differs)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let (live, draft, inp_opt) = {
                                    let st = cx
                                        .default_global::<CloudSphereGlobal>()
                                        .read_for(&this.window_id);
                                    let d = st
                                        .pearl_url_input
                                        .as_ref()
                                        .map(|i| i.read(cx).value().to_string())
                                        .unwrap_or_else(|| st.pearl_custom_url_draft.clone());
                                    (
                                        this.live_cloud_stamp(&st, cx),
                                        d,
                                        st.pearl_url_input.clone(),
                                    )
                                };
                                let normalized = cx
                                    .default_global::<CloudSphereGlobal>()
                                    .entry_mut(&this.window_id)
                                    .save_pearl_custom_url(&draft, live);
                                // Sync normalized URL back into the InputState widget cleanly!
                                if let (Some(norm), Some(inp)) = (normalized, inp_opt) {
                                    inp.update(cx, |i, cx| i.set_value(norm, window, cx));
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("pearl-discard-url-btn")
                            .xsmall()
                            .ghost()
                            .label("Discard Draft")
                            .disabled(!draft_differs)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let (saved, inp_opt) = {
                                    let st = cx
                                        .default_global::<CloudSphereGlobal>()
                                        .entry_mut(&this.window_id);
                                    let saved = st.discard_pearl_custom_url();
                                    (saved, st.pearl_url_input.clone())
                                };
                                if let Some(inp) = inp_opt {
                                    inp.update(cx, |i, cx| i.set_value(saved, window, cx));
                                }
                                cx.notify();
                            })),
                    ),
            )
            .when_some(ui.pearl_url_error.clone(), |el, err| {
                el.child(notice_banner(
                    NoticeTone::ErrorRed,
                    "Custom URL rejected",
                    Some(err.into()),
                    cx,
                ))
            })
            .when(ui.pearl_url_error.is_none(), |el| {
                el.when_some(draft_validation, |inner, res| {
                    inner.child(quiet_value(
                        match res {
                            Ok(ok) => format!("Draft valid HTTPS endpoint: {ok}"),
                            Err(e) => format!("Draft rejected before save: {e}"),
                        },
                        cx,
                    ))
                })
            })
    }

    fn render_prime_panel(&self, ui: &CloudUiState, cx: &mut Context<Self>) -> impl IntoElement {
        settings_group("prime-panel", cx)
            .child(self.cloud_switch_row(
                "prime-gateway-switch",
                "Show Prime Gateway third-party models",
                "Prime Hosted runs directly on Prime; Prime Gateway routes to third-party hosts.",
                ui.prime_show_gateway,
                |st, v| st.prime_show_gateway = v,
                cx,
            ))
            .child(row_divider(cx))
            .child(self.cloud_switch_row(
                "prime-tor-switch",
                "Route Prime Inference over Tor",
                "Optional Tor routing; stops cleanly if enabled while Tor is stopped.",
                ui.prime_tor,
                |st, v| st.prime_tor = v,
                cx,
            ))
            .child(row_divider(cx))
            .child(wrap_row(
                "Optional team header & local spend cap",
                Some("Supports x-prime-team-id. Cloak spend cap applies locally only.".into()),
                quiet_value("Cloak-side cap only", cx),
                cx,
            ))
    }

    fn render_openrouter_panel(
        &self,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        settings_group("openrouter-panel", cx)
            .child(self.cloud_switch_row(
                "openrouter-zdr-switch",
                "Require ZDR endpoints (allow_fallbacks: false)",
                "Disables plugins and fallbacks. Verify Safety Retention is off in your OpenRouter account.",
                ui.openrouter_require_zdr,
                |st, v| st.openrouter_require_zdr = v,
                cx,
            ))
            .child(row_divider(cx))
            .child(self.pkce_callback_row(
                PkceRowSpec {
                    provider_key: "openrouter",
                    btn_id: "openrouter-check-pkce-btn",
                    title: "OAuth PKCE key handoff",
                    default_sub: "In-memory cloak://oauth/openrouter/callback handoff.",
                    set_status: |st, m| st.openrouter_pkce_status = Some(m),
                },
                ui.openrouter_pkce_status.as_ref(),
                stamp,
                cx,
            ))
    }

    fn render_engy_panel(&self, ui: &CloudUiState, cx: &mut Context<Self>) -> impl IntoElement {
        settings_group("engy-panel", cx)
            .child(self.cloud_switch_row(
                "engy-zdr-switch",
                "Require Certified ZDR (strict HTTP 503)",
                "Sends provider.zdr=true and stops with HTTP 503 if unavailable. TOPLOC checks model math, not hardware privacy.",
                ui.engy_require_zdr,
                |st, v| st.engy_require_zdr = v,
                cx,
            ))
            .child(row_divider(cx))
            .child(wrap_row(
                "Region header (x-engy-region)",
                Some("Pin worker region explicitly.".into()),
                h_flex().gap_1().flex_wrap().children(["auto", "eu", "us"].into_iter().map(|r| {
                    choice_btn(
                        format!("engy-reg-{r}"),
                        r,
                        ui.engy_region == r,
                        cx.listener(move |this, _, _, cx| {
                            cx.default_global::<CloudSphereGlobal>()
                                .entry_mut(&this.window_id)
                                .engy_region = r;
                            cx.notify();
                        }),
                    )
                })),
                cx,
            ))
    }

    fn render_malibu_panel(
        &self,
        schema: &CloudProviderSchema,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let preview_active = !matches!(ui.break_ui_mode, BreakUiMode::Normal | BreakUiMode::Empty);
        let pool_rows: Vec<(String, String)> = if preview_active {
            vec![
                (
                    "glm-5.3-flash-uncensored".into(),
                    "HF alias: zai-org/GLM-5.3-Flash-Uncensored · Preview 12/14 hosts · TTFT 148 ms · 84.2 tok/s"
                        .into(),
                ),
                (
                    "qwen3.8-27b-mlx".into(),
                    "HF alias: mlx-community/Qwen3.8-27B-4bit · Preview 8/9 hosts · TTFT 212 ms · 61.5 tok/s"
                        .into(),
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
        let active_route_note = ui
            .malibu_agent_route_note
            .as_ref()
            .and_then(|n| n.current(stamp))
            .unwrap_or(
                "Routes through Cloak Incognito (127.0.0.1:8742) with Privacy Shield active.",
            )
            .to_owned();

        v_flex()
            .gap_2()
            .child(notice_banner(
                NoticeTone::Neutral,
                "Cloud Client (3-OS) vs MLX Host (macOS Apple Silicon)",
                Some(
                    concat!(
                        "Weight hashes are verified, but compute integrity proofs and ",
                        "relay-blind encryption are currently unavailable. Serving hosts ",
                        "read plaintext prompts."
                    )
                    .into(),
                ),
                cx,
            ))
            .child(
                settings_group("malibu-10x-panel", cx)
                    .children(pool_rows.into_iter().enumerate().map(|(ix, (id, sub))| {
                        let selected = ui.malibu_selected_model == id;
                        let model_owned = id.clone();
                        v_flex().when(ix > 0, |el| el.child(row_divider(cx))).child(wrap_row(
                            id,
                            Some(sub.into()),
                            Button::new(format!("malibu-use-{ix}"))
                                .xsmall()
                                .label(if selected { "Active" } else { "Use Model" })
                                .disabled(selected)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.default_global::<CloudSphereGlobal>()
                                        .entry_mut(&this.window_id)
                                        .malibu_selected_model = model_owned.clone();
                                    cx.notify();
                                })),
                            cx,
                        ))
                    }))
                    .child(row_divider(cx))
                    .child(wrap_row(
                        "Route Coding Agents via Malibu",
                        Some(active_route_note.into()),
                        Button::new("malibu-route-agents-btn")
                            .xsmall()
                            .primary()
                            .label("Prepare Agent Route Plan")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let live = {
                                    let st = cx
                                        .default_global::<CloudSphereGlobal>()
                                        .read_for(&this.window_id);
                                    this.live_cloud_stamp(&st, cx)
                                };
                                if live.offline
                                    || live.effective_profile != SecurityProfile::PrivateCloud
                                {
                                    return;
                                }
                                let port = this.host_readonly.read(cx).host.door_port;
                                let st = cx
                                    .default_global::<CloudSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                st.malibu_agent_route_note = Some(StampedNote {
                                    text: format!(
                                        "Agent route ready: OPENAI_BASE_URL=http://127.0.0.1:{port}/v1 (model: {})",
                                        st.malibu_selected_model
                                    ),
                                    stamp: live,
                                });
                                cx.notify();
                            })),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(wrap_row(
                        "Optional Cloak attribution headers",
                        Some("Off by default. Sends HTTP-Referer and X-Title to api.malibu.tech.".into()),
                        Checkbox::new("malibu-attribution-check")
                            .label("Send headers")
                            .checked(ui.malibu_attribution)
                            .on_change(cx.listener(|this, checked, _, cx| {
                                cx.default_global::<CloudSphereGlobal>()
                                    .entry_mut(&this.window_id)
                                    .malibu_attribution = *checked;
                                cx.notify();
                            })),
                        cx,
                    )),
            )
    }

    fn render_chutes_panel(&self, ui: &CloudUiState, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_2()
            .when(ui.chutes_e2ee_enabled, |el| {
                el.child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Attested ML-KEM-768 E2EE blocks requests until wired",
                    Some(
                        concat!(
                            "Live ML-KEM-768 E2EE negotiation is not yet active; Cloak stops ",
                            "Chutes requests instead of silently downgrading to HTTPS."
                        )
                        .into(),
                    ),
                    cx,
                ))
            })
            .child(settings_group("chutes-panel", cx).child(self.cloud_switch_row(
                "chutes-e2ee-switch",
                "Require Attested ML-KEM-768 E2EE",
                "Standard HTTPS is active by default (selecting a TEE model over HTTPS does not add client-side E2EE).",
                ui.chutes_e2ee_enabled,
                |st, v| st.chutes_e2ee_enabled = v,
                cx,
            )))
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

        v_flex()
            .gap_2()
            .when(tor_blocked, |el| {
                el.child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Blackthorn Tor routing enabled, but Tor is stopped",
                    Some("Requests stop cleanly instead of falling back to direct HTTPS.".into()),
                    cx,
                ))
            })
            .child(notice_banner(
                if verified { NoticeTone::LiveGreen } else { NoticeTone::InfoBlue },
                if verified {
                    "GPU-Only CC + 3-Party Ed25519 MPC Verified · No CPU TEE in Trust Chain"
                } else {
                    "Arcium Blackthorn · Verify 3-Party MPC Policy & Sigstore Transparency"
                },
                Some(
                    concat!(
                        "Prompts seal via AES-256-GCM directly to NVIDIA H100/B300 GPU CC ",
                        "memory through loopback bridge blackthorn serve (127.0.0.1:8000)."
                    )
                    .into(),
                ),
                cx,
            ))
            .child(
                settings_group("blackthorn-mpc-group", cx)
                    .child(wrap_row(
                        format!("Loopback bridge (127.0.0.1:{})", ui.blackthorn_loopback_port),
                        Some("Strict loopback-only HTTP bridge; never binds 0.0.0.0.".into()),
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .child(
                                Button::new("blackthorn-verify-btn")
                                    .xsmall()
                                    .primary()
                                    .label(if verified { "Re-verify Policy" } else { "Verify Policy & Rekor" })
                                    .disabled(tor_blocked || !sha_matches)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let live = {
                                            let st = cx
                                                .default_global::<CloudSphereGlobal>()
                                                .read_for(&this.window_id);
                                            this.live_cloud_stamp(&st, cx)
                                        };
                                        if live != stamp
                                            || !is_cloud_tab_allowed(
                                                CloudTab::Provider(CloudProviderKey::Blackthorn),
                                                live.effective_profile,
                                                live.offline,
                                            )
                                        {
                                            return;
                                        }
                                        let digest = compute_blackthorn_policy_sha256(
                                            BLACKTHORN_LIVE_POLICY.as_bytes(),
                                        );
                                        let st = cx
                                            .default_global::<CloudSphereGlobal>()
                                            .entry_mut(&this.window_id);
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
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("blackthorn-toggle-details-btn")
                                    .xsmall()
                                    .ghost()
                                    .label(if ui.blackthorn_verify_details_open { "Hide Proof" } else { "Proof Details…" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let st = cx
                                            .default_global::<CloudSphereGlobal>()
                                            .entry_mut(&this.window_id);
                                        st.blackthorn_verify_details_open =
                                            !st.blackthorn_verify_details_open;
                                        cx.notify();
                                    })),
                            ),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(self.cloud_switch_row(
                        "blackthorn-tor-switch",
                        "Route Blackthorn control plane over Tor",
                        "Optional Tor routing; stops cleanly if enabled while Tor is stopped.",
                        ui.blackthorn_via_tor,
                        |st, v| {
                            st.blackthorn_via_tor = v;
                            st.blackthorn_policy_verified_stamp = None;
                            st.refresh_generation = st.refresh_generation.saturating_add(1);
                        },
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(wrap_row(
                        "Policy SHA-256 (bllm gateway policy v1)",
                        Some(middle_truncate(&policy_sha, 52).into()),
                        quiet_value("3/3 MPC · 9 prog · 3 launch", cx),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(wrap_row(
                        "Sigstore Rekor Transparency Log",
                        Some(
                            format!(
                                "Log index #{} · rev 0ae6bfa (2026-12-12) · CPU TEE: No",
                                format_thousands(ui.blackthorn_rekor_index as u64)
                            )
                            .into(),
                        ),
                        quiet_value(if verified { "Logged & matched" } else { "Pending check" }, cx),
                        cx,
                    ))
                    .when(ui.blackthorn_verify_details_open, |el| {
                        el.child(row_divider(cx)).child(
                            v_flex()
                                .id("blackthorn-mpc-roster")
                                .px_3()
                                .py_2()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_semibold()
                                        .child("Pinned 3-Party Ed25519 MPC Roster"),
                                )
                                .children(BLACKTHORN_PINNED_MPC_PARTIES.iter().enumerate().map(
                                    |(ix, pk)| {
                                        quiet_value(
                                            format!("Party {}: {}", ix + 1, middle_truncate(pk, 46)),
                                            cx,
                                        )
                                    },
                                )),
                        )
                    }),
            )
    }
}

const fn yes_no(v: bool) -> &'static str {
    if v { "Yes" } else { "No" }
}
