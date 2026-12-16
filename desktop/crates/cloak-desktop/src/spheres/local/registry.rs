//! Declarative 7-Pillar / 17-Page Local Workspace registry and shared `cloak-ui-kit` primitives.
//!
//! Single source of truth for Local pillars, pages, deep-link aliases, OS notes, online egress
//! gating (`Local only` / `Offline Session`), inline mode-switch helper, wrapped clickable URLs,
//! and virtualized list rendering (zero pagination footers).

use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::LifecycleEvent;
use cloak_ui_kit::{
    AgentDetailsSpec, ElementTier, NoticeTone, PrivacyBadgeTone, notice_banner, privacy_pill,
    quiet_value,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, VirtualListScrollHandle,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex, v_virtual_list,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::ops::Range;
use std::rc::Rc;

/// The 7 top-level operational pillars of `CloakSphere::Local`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum LocalPillar {
    Models,
    Swarm,
    Files,
    VoiceMedia,
    InboxProfile,
    SecretsBroker,
    OfflinePacks,
}

/// All 17 3-OS pages hosted inside `CloakSphere::Local`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum LocalPage {
    Models,
    Benchmarks,
    Swarm,
    Library,
    Websites,
    Notebooks,
    Recipes,
    Voice,
    Media,
    Inbox,
    #[default]
    AiProfile,
    MemoryProjects,
    SecretsBroker,
    Datasets,
    Archive,
    LocalAccess,
    Overview,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PillarSpec {
    pub id: LocalPillar,
    pub element_id: &'static str,
    pub label: &'static str,
    pub default_page: LocalPage,
    pub pages: &'static [LocalPage],
}

#[derive(Debug, Clone)]
pub(crate) struct PageSpec {
    pub id: LocalPage,
    pub element_id: &'static str,
    pub pillar: LocalPillar,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub deep_link_aliases: &'static [&'static str],
    pub agent_details: AgentDetailsSpec,
}

pub(crate) const LOCAL_PILLARS: &[PillarSpec] = &[
    PillarSpec {
        id: LocalPillar::Models,
        element_id: "local-pillar-models",
        label: "Models",
        default_page: LocalPage::Models,
        pages: &[LocalPage::Models, LocalPage::Benchmarks],
    },
    PillarSpec {
        id: LocalPillar::Swarm,
        element_id: "local-pillar-swarm",
        label: "Swarm",
        default_page: LocalPage::Swarm,
        pages: &[LocalPage::Swarm],
    },
    PillarSpec {
        id: LocalPillar::Files,
        element_id: "local-pillar-files",
        label: "Files",
        default_page: LocalPage::Library,
        pages: &[
            LocalPage::Library,
            LocalPage::Websites,
            LocalPage::Notebooks,
            LocalPage::Recipes,
        ],
    },
    PillarSpec {
        id: LocalPillar::VoiceMedia,
        element_id: "local-pillar-voice-media",
        label: "Voice & Media",
        default_page: LocalPage::Voice,
        pages: &[LocalPage::Voice, LocalPage::Media],
    },
    PillarSpec {
        id: LocalPillar::InboxProfile,
        element_id: "local-pillar-inbox-profile",
        label: "Inbox & Profile",
        default_page: LocalPage::AiProfile,
        pages: &[
            LocalPage::Inbox,
            LocalPage::AiProfile,
            LocalPage::MemoryProjects,
        ],
    },
    PillarSpec {
        id: LocalPillar::SecretsBroker,
        element_id: "local-pillar-secrets",
        label: "Secrets & SSH",
        default_page: LocalPage::SecretsBroker,
        pages: &[LocalPage::SecretsBroker],
    },
    PillarSpec {
        id: LocalPillar::OfflinePacks,
        element_id: "local-pillar-offline-packs",
        label: "Offline Packs",
        default_page: LocalPage::Datasets,
        pages: &[
            LocalPage::Datasets,
            LocalPage::Archive,
            LocalPage::LocalAccess,
            LocalPage::Overview,
        ],
    },
];

pub(crate) const LOCAL_PAGES: &[PageSpec] = &[
    PageSpec {
        id: LocalPage::Models,
        element_id: "local-page-models",
        pillar: LocalPillar::Models,
        title: "Models",
        subtitle: "Verified on-device weights, hardware recommendations, Model Studio, KV cache, and local servers.",
        deep_link_aliases: &["models", "local-models"],
        agent_details: AgentDetailsSpec {
            element_id: "local.models",
            tier: ElementTier::Surface,
            boundary: "Local weights; online downloads blocked in Local only",
            mcp_tools: &["cloak_local_models_status", "cloak_local_servers_scan"],
        },
    },
    PageSpec {
        id: LocalPage::Benchmarks,
        element_id: "local-page-benchmarks",
        pillar: LocalPillar::Models,
        title: "Benchmarks",
        subtitle: "Offline loopback speed and tool-calling suites with signed Ed25519 JCS receipts.",
        deep_link_aliases: &["benchmarks", "bench"],
        agent_details: AgentDetailsSpec {
            element_id: "local.benchmarks",
            tier: ElementTier::Surface,
            boundary: "Strict loopback execution (0 bytes out); opt-in submit",
            mcp_tools: &["cloak_bench_list_receipts"],
        },
    },
    PageSpec {
        id: LocalPage::Swarm,
        element_id: "local-page-swarm",
        pillar: LocalPillar::Swarm,
        title: "Swarm · OpenFace 10x Hub",
        subtitle: "Offline Ed25519 witnessed catalog search, 8x HTTPS vs confined P2P, CoW cross-seeding, and cache export.",
        deep_link_aliases: &["swarm", "openface", "pirateface"],
        agent_details: AgentDetailsSpec {
            element_id: "local.swarm",
            tier: ElementTier::Surface,
            boundary: "Offline witness snapshot; P2P requires explicit IP disclosure",
            mcp_tools: &["cloak_swarm_status", "cloak_swarm_search"],
        },
    },
    PageSpec {
        id: LocalPage::Library,
        element_id: "local-page-library",
        pillar: LocalPillar::Files,
        title: "Files & Search",
        subtitle: "Approved local RAG folders, exact citations, renewal checks, and encrypted .cloaklibrary backups.",
        deep_link_aliases: &["library", "files", "rag"],
        agent_details: AgentDetailsSpec {
            element_id: "local.files.library",
            tier: ElementTier::Surface,
            boundary: "Approved local folders only; secret files automatically excluded",
            mcp_tools: &["cloak_rag_search", "cloak_rag_list_folders"],
        },
    },
    PageSpec {
        id: LocalPage::Websites,
        element_id: "local-page-websites",
        pillar: LocalPillar::Files,
        title: "Websites",
        subtitle: "Save clean offline Markdown snapshots of documentation sites into your local Library.",
        deep_link_aliases: &["websites", "web"],
        agent_details: AgentDetailsSpec {
            element_id: "local.files.websites",
            tier: ElementTier::Surface,
            boundary: "Captures blocked in Local only; saved sites remain readable offline",
            mcp_tools: &[],
        },
    },
    PageSpec {
        id: LocalPage::Notebooks,
        element_id: "local-page-notebooks",
        pillar: LocalPillar::Files,
        title: "Notebooks (marimo)",
        subtitle: "Reactive Python marimo notebooks with inline diff gutter and external browser launch (never inline webview).",
        deep_link_aliases: &["notebooks", "marimo"],
        agent_details: AgentDetailsSpec {
            element_id: "local.files.notebooks",
            tier: ElementTier::Surface,
            boundary: "Source review in GPUI; live server launches in external window",
            mcp_tools: &["cloak_notebook_list", "cloak_notebook_propose_edit"],
        },
    },
    PageSpec {
        id: LocalPage::Recipes,
        element_id: "local-page-recipes",
        pillar: LocalPillar::Files,
        title: "Recipes",
        subtitle: "Privacy-scrubbed local datasets (ChatML, ShareGPT, DPO, GRPO) and repeatable folder workflows.",
        deep_link_aliases: &["recipes"],
        agent_details: AgentDetailsSpec {
            element_id: "local.files.recipes",
            tier: ElementTier::Surface,
            boundary: "On-device secret & PII scrubbing before JSONL export",
            mcp_tools: &[],
        },
    },
    PageSpec {
        id: LocalPage::Voice,
        element_id: "local-page-voice",
        pillar: LocalPillar::VoiceMedia,
        title: "Voice & Translate",
        subtitle: "Supertonic offline text-to-speech, Voice Notes inbox, and Offline Translate with honest OS engine status.",
        deep_link_aliases: &["voice", "translate"],
        agent_details: AgentDetailsSpec {
            element_id: "local.voice",
            tier: ElementTier::Surface,
            boundary: "100% on-device speech and translation when engine pack is present",
            mcp_tools: &[],
        },
    },
    PageSpec {
        id: LocalPage::Media,
        element_id: "local-page-media",
        pillar: LocalPillar::VoiceMedia,
        title: "Media",
        subtitle: "Local image, OCR, and transcript search powered by on-device vision models and OS indexers.",
        deep_link_aliases: &["media", "photos"],
        agent_details: AgentDetailsSpec {
            element_id: "local.media",
            tier: ElementTier::Surface,
            boundary: "Local media folders only; zero cloud image uploads",
            mcp_tools: &[],
        },
    },
    PageSpec {
        id: LocalPage::Inbox,
        element_id: "local-page-inbox",
        pillar: LocalPillar::InboxProfile,
        title: "Private Inbox",
        subtitle: "Capture local notes and transcripts with automatic .env and key-file refusal, then promote to Library.",
        deep_link_aliases: &["inbox", "private-inbox"],
        agent_details: AgentDetailsSpec {
            element_id: "local.inbox",
            tier: ElementTier::Surface,
            boundary: "Refuses .env, .pem, .key, .p12, .kdbx, and .cloakvault files",
            mcp_tools: &[],
        },
    },
    PageSpec {
        id: LocalPage::AiProfile,
        element_id: "local-page-ai-profile",
        pillar: LocalPillar::InboxProfile,
        title: "AI Profile",
        subtitle: "How I work, Onefold v0.2.3 read-only import, lossless 500/1,200-char storage, and immediate revocation.",
        deep_link_aliases: &["profile", "ai-profile", "aiprofile", "default"],
        agent_details: AgentDetailsSpec {
            element_id: "local.ai_profile",
            tier: ElementTier::Surface,
            boundary: "Host-owned preferences; never auto-writes external coding apps",
            mcp_tools: &[],
        },
    },
    PageSpec {
        id: LocalPage::MemoryProjects,
        element_id: "local-page-memory-projects",
        pillar: LocalPillar::InboxProfile,
        title: "Memory & Projects",
        subtitle: "Granted project folders, saved project profiles, and versioned Knowledge Snapshots with rollback.",
        deep_link_aliases: &["projects", "memory", "memory-projects"],
        agent_details: AgentDetailsSpec {
            element_id: "local.memory_projects",
            tier: ElementTier::Surface,
            boundary: "Scoped folder grants and owner-only 0600 snapshot rollback",
            mcp_tools: &[],
        },
    },
    PageSpec {
        id: LocalPage::SecretsBroker,
        element_id: "local-page-secrets-broker",
        pillar: LocalPillar::SecretsBroker,
        title: "Secrets & SSH",
        subtitle: "Per-request 1Password and hostbound SSH signing broker with nested offline-first Local PQC Audit.",
        deep_link_aliases: &["secrets-broker", "secrets", "ssh", "pqc"],
        agent_details: AgentDetailsSpec {
            element_id: "local.secrets_broker",
            tier: ElementTier::Surface,
            boundary: "Owner-only local sockets; zero plaintext credentials on agents",
            mcp_tools: &[],
        },
    },
    PageSpec {
        id: LocalPage::Datasets,
        element_id: "local-page-datasets",
        pillar: LocalPillar::OfflinePacks,
        title: "Offline Packs",
        subtitle: "Categorized optional packs: Local AI, Private Cloud & Sealed Sandbox, and Private Money (Opt-in over Tor).",
        deep_link_aliases: &["datasets", "offline", "packs"],
        agent_details: AgentDetailsSpec {
            element_id: "local.offline_packs",
            tier: ElementTier::Surface,
            boundary: "Private Money packs strictly require Tor; clearnet blocked in Local only",
            mcp_tools: &[],
        },
    },
    PageSpec {
        id: LocalPage::Archive,
        element_id: "local-page-archive",
        pillar: LocalPillar::OfflinePacks,
        title: "Backup & Restore",
        subtitle: "Portable encrypted .cloaklibrary v2 archives covering Library files, AI Profile, Projects, Recipes, and Inbox.",
        deep_link_aliases: &["archive", "backup"],
        agent_details: AgentDetailsSpec {
            element_id: "local.archive",
            tier: ElementTier::Surface,
            boundary: "AES-256-GCM + PBKDF2-HMAC-SHA256 cross-OS archive format",
            mcp_tools: &[],
        },
    },
    PageSpec {
        id: LocalPage::LocalAccess,
        element_id: "local-page-local-access",
        pillar: LocalPillar::OfflinePacks,
        title: "Local Access",
        subtitle: "Loopback API binding, approved folder permissions, and Strict Offline Session status.",
        deep_link_aliases: &["local-access", "access"],
        agent_details: AgentDetailsSpec {
            element_id: "local.local_access",
            tier: ElementTier::Surface,
            boundary: "127.0.0.1 loopback-only listener; owner-only authorization",
            mcp_tools: &[],
        },
    },
    PageSpec {
        id: LocalPage::Overview,
        element_id: "local-page-overview",
        pillar: LocalPillar::OfflinePacks,
        title: "Summary",
        subtitle: "Unified readiness snapshot across local models, packs, personal profile, inbox, and PQC posture.",
        deep_link_aliases: &["overview", "summary"],
        agent_details: AgentDetailsSpec {
            element_id: "local.overview",
            tier: ElementTier::Surface,
            boundary: "Read-only aggregated local status",
            mcp_tools: &[],
        },
    },
];

pub(crate) fn pillar_spec(pillar: LocalPillar) -> &'static PillarSpec {
    LOCAL_PILLARS
        .iter()
        .find(|p| p.id == pillar)
        .unwrap_or(&LOCAL_PILLARS[0])
}

pub(crate) fn page_spec(page: LocalPage) -> &'static PageSpec {
    LOCAL_PAGES
        .iter()
        .find(|p| p.id == page)
        .unwrap_or(&LOCAL_PAGES[10])
}

pub(crate) fn resolve_page_from_route_alias(alias: &str) -> Option<LocalPage> {
    let needle = alias.trim().to_ascii_lowercase();
    LOCAL_PAGES
        .iter()
        .find(|spec| spec.deep_link_aliases.iter().any(|a| *a == needle))
        .map(|spec| spec.id)
}

/// Returns `true` only when direct clearnet downloads (Hugging Face, OpenFace HTTPS, DevDocs)
/// are permitted by the live SecurityProfile AND Strict Offline Session is off.
pub(crate) fn direct_downloads_allowed(profile: SecurityProfile, offline_enforced: bool) -> bool {
    !offline_enforced && profile == SecurityProfile::PrivateCloud
}

/// Plain-English explanation whenever an online download or remote lookup is blocked.
pub(crate) fn blocked_download_reason(profile: SecurityProfile, offline_enforced: bool) -> String {
    if offline_enforced {
        "Offline Session is turned on. All external downloads and remote lookups are blocked."
            .into()
    } else {
        match profile {
            SecurityProfile::LocalOnly => concat!(
                "Local only blocks all external network connections. ",
                "Switch to Private cloud to download verified files, or import from disk."
            )
            .into(),
            SecurityProfile::AnonCloud => concat!(
                "Anonymous cloud pauses direct HTTPS downloads so your IP is not exposed. ",
                "Switch to Private cloud for direct model downloads, or import from disk."
            )
            .into(),
            SecurityProfile::PrivateCloud => String::new(),
        }
    }
}

/// Shared inline mode-switch helper rendered right near top Download actions when external
/// egress is blocked by `Local only`, `Anonymous cloud`, or `Offline Session`.
pub(crate) fn render_inline_mode_switch_bar(
    id: impl Into<ElementId>,
    action_label: &str,
    profile: SecurityProfile,
    offline_enforced: bool,
    cx: &mut Context<WorkspaceWindow>,
) -> Stateful<Div> {
    let elem_id: ElementId = id.into();
    let btn_id = format!("{elem_id}-switch-btn");
    let reason = blocked_download_reason(profile, offline_enforced);
    let switch_label = match (offline_enforced, profile != SecurityProfile::PrivateCloud) {
        (true, true) => "Turn off Offline & Switch to Private cloud",
        (true, false) => "Turn off Offline Session",
        (false, _) => "Switch to Private cloud",
    };
    let title = format!("Blocked by privacy mode · {action_label}");
    v_flex()
        .id(elem_id)
        .w_full()
        .min_w_0()
        .gap_2()
        .child(notice_banner(
            NoticeTone::SecurityOrange,
            title,
            Some(reason.into()),
            cx,
        ))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .flex_wrap()
                .items_center()
                .child(
                    Button::new(btn_id)
                        .xsmall()
                        .primary()
                        .label(switch_label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if offline_enforced {
                                let _ = this
                                    .service
                                    .handle_lifecycle_event(LifecycleEvent::OfflineEnforced(false));
                            }
                            if profile != SecurityProfile::PrivateCloud {
                                let _ = this.service.handle_lifecycle_event(
                                    LifecycleEvent::SecurityProfileChanged(
                                        SecurityProfile::PrivateCloud,
                                    ),
                                );
                            }
                            let ent =
                                crate::spheres::local::state::local_ui_entity(&this.window_id, cx);
                            ent.update(cx, |s, cx| {
                                s.blocked_download_label = None;
                                cx.notify();
                            });
                            this.refresh_all_stores(cx);
                            cx.notify();
                        })),
                )
                .child(quiet_value(
                    "Nothing downloads until you click Download again.",
                    cx,
                )),
        )
}

/// Inserts zero-width soft line-break hints after `/` and `-` so long unbreakable URLs wrap
/// cleanly at 320px without ever truncating a single visible character.
fn wrappable_display_url(url: &str) -> String {
    let mut out = String::with_capacity(url.len() + 32);
    for ch in url.chars() {
        out.push(ch);
        if matches!(ch, '/' | '-' | '?' | '&') {
            out.push('\u{200B}');
        }
    }
    out
}

/// Renders a full clickable wrapped download URL with zero silent truncation.
/// Both the URL text itself and the Copy button copy the exact raw URL to clipboard.
pub(crate) fn render_wrapped_url_row(
    id: impl Into<ElementId>,
    label: &str,
    url: &str,
    cx: &mut Context<WorkspaceWindow>,
) -> Div {
    let elem_key = format!("{}", id.into());
    let url_display = wrappable_display_url(url);
    let url_for_link = url.to_owned();
    let url_for_btn = url.to_owned();
    let link_id = format!("open-url-{elem_key}");
    let btn_id = format!("copy-url-{elem_key}");
    h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .flex_wrap()
        .items_start()
        .justify_between()
        .child(
            v_flex()
                .flex_1()
                .min_w(px(160.))
                .gap_0p5()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(label.to_owned()),
                )
                .child(
                    div()
                        .id(link_id)
                        .w_full()
                        .min_w_0()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(rgb(NoticeTone::InfoBlue.border_hex(cx.theme().is_dark())))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(url_for_link.clone()));
                            this.set_local_status_notice(
                                format!(
                                    "Copied verified URL to clipboard (open in your browser when online): {url_for_link}"
                                ),
                                cx,
                            );
                        }))
                        .child(url_display),
                ),
        )
        .child(
            Button::new(btn_id)
                .xsmall()
                .ghost()
                .label("Copy URL")
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(url_for_btn.clone()));
                    this.set_local_status_notice(
                        format!("Copied download URL to clipboard: {url_for_btn}"),
                        cx,
                    );
                })),
        )
}

/// Renders a calm empty-state block with clear guidance and optional primary action.
pub(crate) fn render_empty_state(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
    action: Option<AnyElement>,
    cx: &App,
) -> Stateful<Div> {
    v_flex()
        .id(id)
        .w_full()
        .min_w_0()
        .p_4()
        .gap_2()
        .rounded(px(10.))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .text_sm()
                .font_semibold()
                .text_color(cx.theme().foreground)
                .child(title.into()),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(body.into()),
        )
        .when_some(action, |el, btn| el.child(h_flex().pt_1().child(btn)))
}

/// Shared virtualized list wrapper (`v_virtual_list`) supporting 1,000+ rows at 60fps
/// with ZERO pagination footers (`"Show N more"` is never used).
pub(crate) fn render_virtual_rows<R, F>(
    id: impl Into<ElementId>,
    count: usize,
    row_height_px: f32,
    viewport_height_px: f32,
    scroll_handle: &VirtualListScrollHandle,
    cx: &mut Context<WorkspaceWindow>,
    render_row: F,
) -> Div
where
    R: IntoElement + Styled,
    F: 'static + Fn(&mut WorkspaceWindow, usize, &mut Window, &mut Context<WorkspaceWindow>) -> R,
{
    let clamped_h = ((count as f32) * row_height_px + 4.0)
        .min(viewport_height_px)
        .max(row_height_px);
    let sizes = Rc::new(vec![size(px(0.), px(row_height_px)); count]);
    let list_el = v_virtual_list(
        cx.entity(),
        id,
        sizes,
        move |this, range: Range<usize>, window, cx| {
            range
                .map(|ix| render_row(this, ix, window, cx).w_full())
                .collect::<Vec<_>>()
        },
    )
    .track_scroll(scroll_handle)
    .h(px(clamped_h))
    .w_full();

    div()
        .w_full()
        .min_w_0()
        .h(px(clamped_h))
        .rounded(px(10.))
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
        .overflow_hidden()
        .child(list_el)
}

/// Renders a compact posture badge for an individual Local feature boundary.
pub(crate) fn local_boundary_pill(label: &str, tone: PrivacyBadgeTone, cx: &App) -> Div {
    privacy_pill(label.to_owned(), tone, cx)
}

/// Responsive Apple Settings row that places trailing controls side-by-side on desktop widths
/// and wraps them cleanly beneath the label on 320px narrow panes (zero horizontal squeeze).
pub(crate) fn adaptive_row(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    right: impl IntoElement,
    cx: &App,
) -> Div {
    let mut left = v_flex().flex_1().min_w(px(160.)).gap_0p5().child(
        div()
            .text_sm()
            .font_medium()
            .text_color(cx.theme().foreground)
            .child(title.into()),
    );
    if let Some(sub) = subtitle {
        left = left.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(sub),
        );
    }
    h_flex()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2p5()
        .gap_2()
        .flex_wrap()
        .items_start()
        .justify_between()
        .child(left)
        .child(
            h_flex()
                .flex_shrink_0()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(right),
        )
}
