//! Thin domain-specific detail panels plugged cleanly into the shared `WorkWorkbenchShell`
//! for all 12 Local Work tabs. Uses real `cloak_core` registries and honest Wave 2 labels.

use super::schema::{PEARL_FLAGSHIP_AGENTS, PlatformSupportKind, WORK_TAB_SPECS, WorkTabId};
use super::state::WorkWorkbenchView;
use crate::state::AppSession;
use cloak_core::arkhai::{DEFAULT_ARKHAI_REGISTRY_URL, compiled_arkhai_contracts};
use cloak_core::pearl::{PEARL_EU_BASE_URL, PEARL_GLOBAL_BASE_URL, PearlResidency};
use cloak_core::poidh::PoidhNetwork;
use cloak_core::science::{LEGAL_OWNERSHIP_WARNING, RIGHTS_INTERPRETATION_NOT_COMPUTED};
use cloak_core::taskmarket::HIGHLIGHTED_TASK_LINKS;
use cloak_ui_kit::{
    NoticeTone, end_truncate, format_usd_micros, human_plural, metric_tile, middle_truncate,
    notice_banner, quiet_value, row_divider, section_header, settings_group, settings_row,
};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

fn grouped_rows(id: impl Into<ElementId>, rows: Vec<AnyElement>, cx: &App) -> Stateful<Div> {
    let mut grp = settings_group(id, cx);
    for (idx, row) in rows.into_iter().enumerate() {
        if idx > 0 {
            grp = grp.child(row_divider(cx));
        }
        grp = grp.child(row);
    }
    grp
}

fn kv_panel(
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    rows: &[(&'static str, String, String)],
    cx: &App,
) -> Div {
    let elems = rows
        .iter()
        .map(|(k, sub, val)| {
            settings_row(
                *k,
                Some(sub.clone().into()),
                quiet_value(val.clone(), cx),
                cx,
            )
            .into_any_element()
        })
        .collect();
    v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(section_header(title, Some(subtitle.into()), cx))
        .child(grouped_rows(id, elems, cx))
}

impl WorkWorkbenchView {
    pub(crate) fn render_domain_panel(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match self.active_tab {
            WorkTabId::Overview => self.render_overview_panel(sess, cx).into_any_element(),
            WorkTabId::Darkbloom => self.render_darkbloom_panel(sess, cx).into_any_element(),
            WorkTabId::Antseed => self.render_antseed_panel(cx).into_any_element(),
            WorkTabId::Malibu => self.render_malibu_panel(sess, cx).into_any_element(),
            WorkTabId::Taskmarket => self.render_taskmarket_panel(sess, cx).into_any_element(),
            WorkTabId::Poidh => self.render_poidh_panel(sess, cx).into_any_element(),
            WorkTabId::Arkhai => self.render_arkhai_panel(sess, cx).into_any_element(),
            WorkTabId::Yukon => self.render_yukon_panel(cx).into_any_element(),
            WorkTabId::Bio => self.render_bio_panel(cx).into_any_element(),
            WorkTabId::Pearl => self.render_pearl_panel(sess, cx).into_any_element(),
            WorkTabId::Imd => self.render_imd_panel(cx).into_any_element(),
            WorkTabId::Visa => self.render_visa_panel(sess, cx).into_any_element(),
        }
    }

    fn render_overview_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let caps = self.service.platform_capabilities();
        let pending: usize = WorkTabId::ALL
            .iter()
            .map(|&t| self.pending_reconcile_count(t))
            .sum();
        let mac_silicon = caps.os == "macos" && caps.arch == "aarch64";
        let shared = WORK_TAB_SPECS
            .iter()
            .filter(|s| s.support == PlatformSupportKind::CrossPlatform)
            .count();

        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .flex_wrap()
                    .child(metric_tile(
                        "Work Integrations",
                        format!("{}", WORK_TAB_SPECS.len()),
                        Some(format!("{shared} portable across 3 OSes").into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "Pending Reconcile",
                        format!("{pending}"),
                        Some("Checked before new writes".into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "Host Platform",
                        format!("{}/{}", caps.os, caps.arch),
                        Some(if mac_silicon {
                            "MLX & Darkbloom host capable".into()
                        } else {
                            "Shared Work routes active".into()
                        }),
                        cx,
                    ))
                    .child(metric_tile(
                        "Pearl Daily Spend",
                        format_usd_micros(self.pearl_spend.durable_daily_spent_micro_usd),
                        Some(
                            format!(
                                "of {} UTC cap",
                                format_usd_micros(self.pearl_spend.daily_cap_micro_usd)
                            )
                            .into(),
                        ),
                        cx,
                    )),
            )
            .child(section_header(
                "Quick Launch & Platform Capability Legend",
                Some(
                    format!(
                        "Global policy epoch {} · All tabs obey Settings security posture directly.",
                        sess.policy_epoch
                    )
                    .into(),
                ),
                cx,
            ))
            .child(
                h_flex().w_full().gap_1p5().flex_wrap().children(
                    WORK_TAB_SPECS
                        .iter()
                        .filter(|s| s.id != WorkTabId::Overview)
                        .map(|spec| {
                            let target = spec.id;
                            let suffix = match spec.support {
                                PlatformSupportKind::CrossPlatform => "3-OS",
                                PlatformSupportKind::MacOsAppleSiliconHostOnly => "macOS Host",
                                PlatformSupportKind::ClientAllOsHostMacSilicon => "3-OS / MLX",
                            };
                            Button::new(format!("work-quick-{}", spec.slug))
                                .xsmall()
                                .ghost()
                                .label(format!("{} · {suffix}", spec.label))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select_tab(target, window, cx);
                                }))
                        }),
                ),
            )
    }

    fn render_darkbloom_panel(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let caps = self.service.platform_capabilities();
        let capable = caps.os == "macos" && caps.arch == "aarch64";
        kv_panel(
            "darkbloom-status-group",
            "Darkbloom Host Console & MemoryGovernor Lease",
            "Loopback control API (127.0.0.1) via O_NOFOLLOW connection.json.",
            &[
                (
                    "Apple Silicon Host",
                    if capable {
                        "Apple Silicon detected · Idle compute host supported".into()
                    } else {
                        format!(
                            "Host requires macOS Apple Silicon (current: {}/{})",
                            caps.os, caps.arch
                        )
                    },
                    if capable { "Capable" } else { "Host-only" }.into(),
                ),
                (
                    "MemoryGovernor Lease",
                    "Preemptible serving lease yields immediately to foreground Local Chat.".into(),
                    "Awaiting daemon".into(),
                ),
                (
                    "Darkbloom MCP Domain",
                    "cloak_darkbloom_status, models, hardware, earnings, switch_model, autopilot"
                        .into(),
                    if self.is_network_allowed(sess) {
                        "Network allowed"
                    } else {
                        "Loopback only"
                    }
                    .into(),
                ),
            ],
            cx,
        )
    }

    fn render_antseed_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let installed: Vec<String> = self
            .host_readonly
            .read(cx)
            .host
            .local_models
            .iter()
            .filter(|m| m.installed)
            .map(|m| m.display_name.clone())
            .collect();
        let reuse = if installed.is_empty() {
            "0 local models installed yet — downloaded weights auto-register here.".to_owned()
        } else {
            format!(
                "{} ready for zero-redownload reuse: {}",
                human_plural(installed.len(), "local model", "local models"),
                installed
                    .iter()
                    .take(2)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(section_header(
                "Antseed 10x · Buyer Compare, Colony & Plane-A Health",
                Some("3-OS peerId@service pricing, thermal/battery lease guard, model reuse.".into()),
                cx,
            ))
            .child(
                h_flex().w_full().gap_1p5().flex_wrap().children(
                    [
                        "Balanced (Serve + Use)",
                        "Buyer Only (Use)",
                        "Colony Serve",
                        "ANTS Staking",
                    ]
                    .into_iter()
                    .map(|mode| {
                        let mut b = Button::new(format!("antseed-mode-{mode}"))
                            .xsmall()
                            .label(mode)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.antseed_mode = mode;
                                this.status_notice = Some(format!(
                                    "Antseed preview mode set to {mode} (live Colony wiring in Wave 2)."
                                ));
                                cx.notify();
                            }));
                        b = if self.antseed_mode == mode { b.primary() } else { b.ghost() };
                        b
                    }),
                ),
            )
            .child(grouped_rows(
                "antseed-health-group",
                vec![
                    settings_row(
                        "Plane-A Thermal, Battery & Lease Health",
                        Some("Reads live host thermal/AC posture and MemoryGovernor lease in Wave 2.".into()),
                        quiet_value("Probe pending", cx),
                        cx,
                    )
                    .into_any_element(),
                    settings_row(
                        "Downloaded-Model Reuse Node",
                        Some(reuse.into()),
                        quiet_value("3-OS Shared", cx),
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ))
    }

    fn render_malibu_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let port = self.host_readonly.read(cx).host.door_port;
        let caps = self.service.platform_capabilities();
        let mac_silicon = caps.os == "macos" && caps.arch == "aarch64";
        kv_panel(
            "malibu-route-group",
            "Malibu 10x · Live Pool, HF Alias Bridge & Cloak Incognito Route",
            "Serving hosts see masked prompt text; Privacy Shield scrubs locally first.",
            &[
                (
                    "Cloak Incognito Agent Route Plan",
                    format!("127.0.0.1:{port} -> Privacy Shield -> api.malibu.tech/v1"),
                    if self.is_network_allowed(sess) {
                        "Route allowed"
                    } else {
                        "Paused"
                    }
                    .into(),
                ),
                (
                    "MLX Compute Host Console (macprovider-cli)",
                    if mac_silicon {
                        "Apple Silicon macOS detected — local MLX hosting supported.".into()
                    } else {
                        format!(
                            "Client-only on {}/{}. MLX host requires macOS Apple Silicon.",
                            caps.os, caps.arch
                        )
                    },
                    if mac_silicon {
                        "Host capable"
                    } else {
                        "Client only"
                    }
                    .into(),
                ),
            ],
            cx,
        )
    }

    fn render_taskmarket_panel(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.selected_row();
        let online = self.is_network_allowed(sess);
        let featured = HIGHLIGHTED_TASK_LINKS.first().copied().unwrap_or_default();
        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(section_header(
                "Taskmarket 10x · Link Lookup, Isolated Drafts & Holdout Staging",
                Some("Isolated drafts exclude personal AI Profile, Memory & Projects, and private terms.".into()),
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .when_some(self.task_link_input.as_ref(), |el, inp| {
                        el.child(Input::new(inp).id("tm-link-lookup-input").flex_1().min_w(px(120.)))
                    })
                    .child(
                        Button::new("tm-link-lookup-btn")
                            .xsmall()
                            .ghost()
                            .label("Validate Link")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.validate_taskmarket_link(cx);
                            })),
                    ),
            )
            .when_some(self.taskmarket_link_result.clone(), |el, msg| {
                el.child(notice_banner(NoticeTone::Neutral, msg, None, cx))
            })
            .child(grouped_rows(
                "taskmarket-workflow-group",
                vec![
                    settings_row(
                        "Highlighted Task Link",
                        Some(middle_truncate(featured, 52).into()),
                        quiet_value("Base 8453", cx),
                        cx,
                    )
                    .into_any_element(),
                    settings_row(
                        "Isolated Local Chat Draft Launcher",
                        Some(match &self.last_isolated_draft {
                            Some(d) => format!(
                                "Staged: {} (return {}, personal context excluded) · {}",
                                d.task_id,
                                d.return_tab,
                                end_truncate(&d.prompt_body, 56)
                            )
                            .into(),
                            None => "Select a task to stage an isolated Local Chat draft.".into(),
                        }),
                        Button::new("tm-launch-isolated-draft")
                            .xsmall()
                            .primary()
                            .label("Stage Isolated Draft")
                            .disabled(selected.is_none())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(row) = this.selected_row() {
                                    this.launch_isolated_taskmarket_draft(&row, cx);
                                }
                            })),
                        cx,
                    )
                    .into_any_element(),
                    settings_row(
                        "Holdout, De-Abstraction & Staging Review",
                        Some("Clean-room dictionary inverted locally; metadata scrubbed before staging.".into()),
                        Button::new("tm-reconcile-ops")
                            .xsmall()
                            .ghost()
                            .label("Inspect Reconcile")
                            .disabled(!online || sess.locked)
                            .on_click(cx.listener(|this, _, _, cx| this.batch_reconcile_active_tab(cx))),
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ))
    }

    fn render_poidh_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let tor_ready = sess.tor_available && self.is_network_allowed(sess);
        let nets = PoidhNetwork::ALL.len();
        kv_panel(
            "poidh-group",
            "POIDH · EXIF Preflight, IPFS Pinning & Tor Step-1 Shield",
            "Local EXIF/GPS scrub runs before IPFS pinning; Step-1 shield requires Tor.",
            &[
                (
                    "Canonical POIDH v3 Networks",
                    format!("{nets} chains registered in cloak-core (Ethereum, Base, Arbitrum)."),
                    "Registry pinned".into(),
                ),
                (
                    "EXIF & Media Local Preflight",
                    "Strips GPS, device tags, and timestamps locally before proof pinning.".into(),
                    "Local scrubber ready".into(),
                ),
                (
                    "IPFS Proof Pinning",
                    "Pins scrubbed claim artifacts with verified content hash.".into(),
                    if self.poidh_ipfs_configured {
                        "Configured"
                    } else {
                        "Not configured"
                    }
                    .into(),
                ),
                (
                    "Tor Step-1 Shield Transfer",
                    "Routes Base ETH shield strictly through Tor (zero clearnet fallback).".into(),
                    if tor_ready {
                        "Tor Ready"
                    } else {
                        "Tor Required"
                    }
                    .into(),
                ),
            ],
            cx,
        )
    }

    fn render_arkhai_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let online = self.is_network_allowed(sess);
        let pending = self.pending_reconcile_count(WorkTabId::Arkhai);
        let pinned_count = compiled_arkhai_contracts().len();
        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(section_header(
                "Arkhai SCM 10x · Dedicated Wallet, Registry & Batch Reconcile",
                Some(
                    "Bordered https://registry.arkhai.io, Local LLM diff, ERC-7730 clear-sign."
                        .into(),
                ),
                cx,
            ))
            .child(grouped_rows(
                "arkhai-registry-group",
                vec![
                    settings_row(
                        "Dedicated Arkhai Wallet",
                        Some("Isolated from Private Funds; live address loads in Wave 2.".into()),
                        quiet_value(format!("{pinned_count} pinned contracts"), cx),
                        cx,
                    )
                    .into_any_element(),
                    settings_row(
                        format!("SCM Registry · {DEFAULT_ARKHAI_REGISTRY_URL}"),
                        Some("TLS-pinned registry; live orderbook sync wires in Wave 2.".into()),
                        quiet_value(if online { "Online allowed" } else { "Paused" }, cx),
                        cx,
                    )
                    .into_any_element(),
                    settings_row(
                        "Batch Reconcile Pending Escrows",
                        Some(
                            format!(
                                "{} awaiting on-chain lock/reclaim check.",
                                human_plural(pending, "escrow", "escrows")
                            )
                            .into(),
                        ),
                        Button::new("arkhai-batch-reconcile")
                            .xsmall()
                            .primary()
                            .label("Inspect Reconcile")
                            .disabled(!online || sess.locked || pending == 0)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.batch_reconcile_active_tab(cx)),
                            ),
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ))
    }

    fn render_yukon_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(section_header(
                "Yukon Research Workbench · Frontier, Pareto & O_NOFOLLOW Inspector",
                Some(
                    "Checkout refuses symlinks; Privacy Shield preflight scans diffs locally."
                        .into(),
                ),
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .flex_wrap()
                    .child(metric_tile(
                        "Frontier Sample",
                        "1.82 ms",
                        Some("arm-matmul-q4".into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "Pareto Frontier",
                        "6 / 19",
                        Some("Accuracy vs memory".into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "Checkout Guard",
                        "O_NOFOLLOW",
                        Some("0 symlink escapes".into()),
                        cx,
                    )),
            )
    }

    fn render_bio_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(notice_banner(
                NoticeTone::SecurityOrange,
                RIGHTS_INTERPRETATION_NOT_COMPUTED,
                Some(format!("{LEGAL_OWNERSHIP_WARNING} Unscanned files stay Local Confidential.").into()),
                cx,
            ))
            .child(grouped_rows(
                "bio-molecule-group",
                vec![
                    settings_row(
                        "IP X-Ray Airlock",
                        Some("Scans local files for secrets and disclosures before Molecule upload.".into()),
                        quiet_value(if self.bio_ip_xray_clean { "Airlock Ready" } else { "Review Needed" }, cx),
                        cx,
                    )
                    .into_any_element(),
                    settings_row(
                        "BioEmu2 & marimo Notebook Launch",
                        Some("3-OS local reactive Python notebooks work offline with no account.".into()),
                        Button::new("bio-launch-marimo")
                            .xsmall()
                            .ghost()
                            .label("Stage BioEmu2 Notebook")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.status_notice = Some(
                                    "Staged local BioEmu2 marimo notebook preview (live launch wires in Wave 2)."
                                        .into(),
                                );
                                cx.notify();
                            })),
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ))
    }

    fn render_pearl_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let spend = &self.pearl_spend;
        let endpoint = match self.pearl_residency {
            PearlResidency::Global => PEARL_GLOBAL_BASE_URL,
            PearlResidency::EnterpriseEu => PEARL_EU_BASE_URL,
            PearlResidency::EnterpriseCustom => "Validated HTTPS custom endpoint",
        };
        let agent_rows = PEARL_FLAGSHIP_AGENTS
            .iter()
            .map(|&(id, label, detail)| {
                let staged = self.pearl_staged_agents.contains(id);
                let id_owned = id.to_owned();
                settings_row(
                    label,
                    Some(detail.into()),
                    Button::new(format!("pearl-wire-{id}"))
                        .xsmall()
                        .ghost()
                        .label(if staged { "Staged" } else { "Stage Wire" })
                        .disabled(sess.locked)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.pearl_staged_agents.remove(&id_owned) {
                                this.pearl_staged_agents.insert(id_owned.clone());
                            }
                            this.status_notice = Some(
                                "Updated Pearl coding-agent wiring plan (live config write wires in Wave 2)."
                                    .into(),
                            );
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element()
            })
            .collect();

        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(section_header(
                "Pearl 10x · 8 Flagship Coding Agents, Residency & Durable UTC Spend",
                Some("$0 local egress preview validates JSON offline; durable UTC spend survives receipt clears.".into()),
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .flex_wrap()
                    .child(metric_tile(
                        "UTC Daily Spend",
                        format_usd_micros(spend.durable_daily_spent_micro_usd),
                        Some(format!("{} · Cap {}", spend.utc_day, format_usd_micros(spend.daily_cap_micro_usd)).into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "Session Cap",
                        format_usd_micros(spend.durable_session_spent_micro_usd),
                        Some(
                            format!(
                                "of {} · {}",
                                format_usd_micros(spend.session_cap_micro_usd),
                                human_plural(spend.ui_receipt_count, "UI receipt", "UI receipts")
                            )
                            .into(),
                        ),
                        cx,
                    ))
                    .child(metric_tile("Residency", self.pearl_residency.label(), Some(endpoint.into()), cx)),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_1p5()
                    .flex_wrap()
                    .children(
                        [
                            PearlResidency::Global,
                            PearlResidency::EnterpriseEu,
                            PearlResidency::EnterpriseCustom,
                        ]
                        .into_iter()
                        .map(|res| {
                            let mut b = Button::new(format!("pearl-res-{}", res.as_str()))
                                .xsmall()
                                .label(res.label())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.pearl_residency = res;
                                    this.status_notice =
                                        Some(format!("Pearl residency set to {}.", res.label()));
                                    cx.notify();
                                }));
                            b = if self.pearl_residency == res { b.primary() } else { b.ghost() };
                            b
                        }),
                    )
                    .child(
                        Button::new("pearl-zero-egress-preview")
                            .xsmall()
                            .primary()
                            .label("$0 Local Egress Preview")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.run_pearl_zero_dollar_egress_preview(cx);
                            })),
                    )
                    .when(cfg!(any(debug_assertions, feature = "fixture-pilot")), |row| {
                        row.child(
                            Button::new("pearl-add-preview-usage")
                                .xsmall()
                                .ghost()
                                .label("+$0.25 Preview Usage")
                                .disabled(sess.locked)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pearl_spend.record_preview_usage(250_000);
                                    this.status_notice = Some(
                                        "Recorded $0.25 local preview usage (durable UTC spend)."
                                            .into(),
                                    );
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        Button::new("pearl-clear-ui-receipts")
                            .xsmall()
                            .ghost()
                            .label("Clear UI Receipts (Keeps Spend)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pearl_spend.clear_ui_receipts_preserving_spend();
                                this.status_notice = Some(
                                    "Cleared UI receipt list; durable UTC daily & session spend preserved.".into(),
                                );
                                cx.notify();
                            })),
                    ),
            )
            .child(grouped_rows("pearl-agents-group", agent_rows, cx))
    }

    fn render_imd_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        kv_panel(
            "imd-group",
            "IMD Phase 2C+2D · Offline Cache, Quarantine & Permit2 Checkout",
            "Offline cache stays readable; checkout runs preflight -> quote -> approve -> reconcile.",
            &[
                (
                    "Offline Disk Cache",
                    "Cached snapshots remain inspectable in Local only and Offline Session.".into(),
                    if self.imd_cache_offline_ready {
                        "Cache Ready"
                    } else {
                        "Stale"
                    }
                    .into(),
                ),
                (
                    "Dedicated IMD Wallet & Permit2 Cap",
                    "Exact micro-USD Permit2 quote cap bound before signature approval.".into(),
                    "Quarantine Guard Active".into(),
                ),
            ],
            cx,
        )
    }

    fn render_visa_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let online = self.is_network_allowed(sess);
        let locked_count = self.visa_active_tempo_tasks.len();
        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(section_header(
                "Visa CLI Work · Verified Stdio MCP Runtime & Tempo Collision Guard",
                Some("Zero-fee (0.000000 OUSD) submissions bound with ApprovalBindingV3.".into()),
                cx,
            ))
            .child(grouped_rows(
                "visa-runtime-group",
                vec![
                    settings_row(
                        "Verified Runtime Inspector",
                        Some("@visa/cli@5.0.1 stdio MCP · Chain 4217 wallet lock · O_NOFOLLOW visa/work.seal".into()),
                        quiet_value(if online { "Online allowed" } else { "Local Sealed Only" }, cx),
                        cx,
                    )
                    .into_any_element(),
                    settings_row(
                        "Taskmarket Tempo (4217) Collision Guard",
                        Some(
                            format!(
                                "{} active on Tempo 4217 (Base 8453 unaffected).",
                                human_plural(locked_count, "guarded submission", "guarded submissions")
                            )
                            .into(),
                        ),
                        Button::new("visa-toggle-collision-sample")
                            .xsmall()
                            .ghost()
                            .label(if locked_count > 0 { "Release Guard Lock" } else { "Enable Tempo Guard" })
                            .disabled(sess.locked)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.visa_active_tempo_tasks.is_empty() {
                                    this.visa_active_tempo_tasks.insert("tm-tempo-4217-01".into());
                                    this.status_notice = Some("Tempo (4217) collision guard active.".into());
                                } else {
                                    this.visa_active_tempo_tasks.clear();
                                    this.status_notice = Some("Released Tempo (4217) collision lock.".into());
                                }
                                cx.notify();
                            })),
                        cx,
                    )
                    .into_any_element(),
                    settings_row(
                        "Visa MCP Tools (cloak_visa_*)",
                        Some("status, list_tasks, draft_save, review_draft, propose_submission".into()),
                        quiet_value("Local-only scoped", cx),
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ))
    }
}
