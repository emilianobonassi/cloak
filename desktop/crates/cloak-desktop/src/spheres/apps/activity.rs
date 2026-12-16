//! Connected Apps -> Live Activity (virtualized SQLite ledger, zero pagination footers)
//! and Permissions (Personal Permission Center + Independently Authoritative MCP Authz Matrix).

use super::break_ui::{LiveActivityRow, build_extra_activity_rows, preview_perm_grants};
use super::rules::apps_wrap_row;
use super::state::{AppsSphereGlobal, AppsUiState, PermissionGrantUiRow};
use crate::workspace::WorkspaceWindow;
use cloak_core::app_platform::{DomainMcpDescriptor, domain_mcp_registry};
use cloak_core::permissions::{ContextPermissionScope, PermissionDuration};
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, end_truncate, human_plural, notice_banner, quiet_value, row_divider,
    section_header, settings_group,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use std::rc::Rc;
use std::sync::OnceLock;

const BUNDLED_MCP_AUTHZ_MATRIX_JSON: &str =
    include_str!("../../../../../../reference/mcp-authz-matrix.v1.json");

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct McpMatrixDoc {
    policy_note: String,
    hard_blocked_scopes: Vec<String>,
    domains: Vec<McpMatrixDomainEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct McpMatrixDomainEntry {
    domain_id: String,
    prefixes: Vec<String>,
    remote_allowed_by_default: bool,
    explicit_remote_allowlist: Vec<String>,
    requires_proposal_for_mutations: bool,
    reviewed_by: String,
}

fn bundled_mcp_matrix() -> &'static McpMatrixDoc {
    static MATRIX: OnceLock<McpMatrixDoc> = OnceLock::new();
    MATRIX.get_or_init(|| {
        serde_json::from_str(BUNDLED_MCP_AUTHZ_MATRIX_JSON)
            .expect("reference/mcp-authz-matrix.v1.json valid")
    })
}

fn matches_registry_domain(matrix_id: &str, reg: &DomainMcpDescriptor) -> bool {
    reg.domain_id == matrix_id
        || (matrix_id == "science_bio_mol" && reg.domain_id == "science")
        || (matrix_id == "agent_home_packs" && reg.domain_id == "agent_home")
        || (matrix_id == "regents_work" && reg.domain_id == "regents")
}

impl WorkspaceWindow {
    /// Virtualized SQLite-backed Live Activity ledger (`uniform_list`, zero pagination footers).
    pub(super) fn render_live_activity_tab(
        &self,
        ui: &AppsUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cursor_seq = self.session.read(cx).cursor_seq;
        // Cache SQLite recent_audit rows keyed by cursor_seq so scroll/hover frames never lock SQLite!
        let live_audit_rows = if ui.cached_audit_seq == Some(cursor_seq) {
            ui.cached_audit_rows.clone()
        } else {
            let fresh: Vec<LiveActivityRow> = self
                .service
                .snapshot()
                .map(|snap| {
                    snap.recent_audit
                        .into_iter()
                        .rev()
                        .map(|ev| LiveActivityRow {
                            seq: ev.sequence,
                            category: if ev.event_kind.contains("proposal")
                                || ev.event_kind.contains("owner")
                                || ev.event_kind.contains("attempt")
                            {
                                "Proposals"
                            } else {
                                "Lifecycle"
                            },
                            source: format!("SQLite Ledger · {}", ev.proposal_id),
                            title: ev.event_kind,
                            detail: ev.opaque_message,
                            outcome: "Logged",
                            timestamp_label: format!("seq #{}", ev.sequence),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .entry_mut(&self.window_id);
            st.cached_audit_seq = Some(cursor_seq);
            st.cached_audit_rows = fresh.clone();
            fresh
        };

        // Normal shows ONLY live SQLite WAL audit events; One shows strictly 1 preview row;
        // Empty shows 0; WorstCase / Huge merge live audit + synthetic stress rows.
        let mut combined: Vec<LiveActivityRow> = Vec::new();
        if !matches!(ui.break_ui_mode, BreakUiMode::Empty | BreakUiMode::One) {
            combined.extend(live_audit_rows);
        }
        let max_seq = combined.iter().map(|r| r.seq).max().unwrap_or(0);
        combined.extend(build_extra_activity_rows(ui.break_ui_mode, max_seq));

        // Read live InputState directly as single source of truth for text filtering.
        let live_query = ui
            .activity_search_input
            .as_ref()
            .map(|inp| inp.read(cx).value().to_string())
            .unwrap_or_else(|| ui.activity_search_query.clone());
        let q = live_query.trim().to_ascii_lowercase();
        let filtered: Rc<Vec<LiveActivityRow>> = Rc::new(
            combined
                .into_iter()
                .filter(|r| {
                    (ui.activity_category_filter == "All"
                        || r.category == ui.activity_category_filter)
                        && (q.is_empty()
                            || r.title.to_ascii_lowercase().contains(&q)
                            || r.source.to_ascii_lowercase().contains(&q)
                            || r.detail.to_ascii_lowercase().contains(&q))
                })
                .collect(),
        );
        let count = filtered.len();
        let rows_ref = Rc::clone(&filtered);

        v_flex()
            .id("apps-live-activity-surface")
            .size_full()
            .min_w_0()
            .gap_3()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(section_header(
                        format!(
                            "Live Activity ({})",
                            human_plural(count, "event", "events")
                        ),
                        Some(
                            "SQLite WAL redacted audit + localhost:8742 events · virtualized (0 pagination footers)."
                                .into(),
                        ),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .children(["All", "Firewall", "MCP", "Proposals", "Lifecycle"].into_iter().map(
                                |cat| {
                                    let active = ui.activity_category_filter == cat;
                                    let b = Button::new(format!("act-cat-{cat}"))
                                        .xsmall()
                                        .label(cat)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.default_global::<AppsSphereGlobal>()
                                                .entry_mut(&this.window_id)
                                                .activity_category_filter = cat;
                                            cx.notify();
                                        }));
                                    if active { b.primary() } else { b.ghost() }
                                },
                            ))
                            .child(
                                Button::new("act-open-search-btn")
                                    .xsmall()
                                    .ghost()
                                    .label(if ui.activity_search_input.is_some() {
                                        "Focus Filter"
                                    } else {
                                        "Filter text…"
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let existing = cx
                                            .default_global::<AppsSphereGlobal>()
                                            .entry_mut(&this.window_id)
                                            .activity_search_input
                                            .clone();
                                        let inp = existing.unwrap_or_else(|| {
                                            let i = cx.new(|cx| {
                                                InputState::new(window, cx)
                                                    .placeholder("Filter events by app, tool, or action...")
                                            });
                                            let win_id = this.window_id.clone();
                                            // Use cx.subscribe (NOT subscribe_in) so live typing always updates!
                                            cx.subscribe(&i, move |_, state, ev: &InputEvent, cx| {
                                                if matches!(ev, InputEvent::Change) {
                                                    cx.default_global::<AppsSphereGlobal>()
                                                        .entry_mut(&win_id)
                                                        .activity_search_query =
                                                        state.read(cx).value().to_string();
                                                    cx.notify();
                                                }
                                            })
                                            .detach();
                                            cx.default_global::<AppsSphereGlobal>()
                                                .entry_mut(&this.window_id)
                                                .activity_search_input = Some(i.clone());
                                            i
                                        });
                                        let fh = inp.focus_handle(cx);
                                        window.focus(&fh, cx);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when_some(ui.activity_search_input.clone(), |el, inp| {
                el.child(Input::new(&inp).id("apps-activity-search-input").w_full())
            })
            .when(count == 0, |el| {
                el.child(notice_banner(
                    NoticeTone::Neutral,
                    "No matching activity events",
                    Some("Clear filters or trigger a Connected App or review action to record events.".into()),
                    cx,
                ))
            })
            .when(count > 0, |el| {
                el.child(
                    div()
                        .id("apps-activity-virtual-frame")
                        .flex_1()
                        .min_h(px(260.))
                        .w_full()
                        .min_w_0()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().secondary)
                        .overflow_hidden()
                        .child(
                            uniform_list(
                                "apps-activity-uniform-list",
                                count,
                                cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                                    let mut items = Vec::with_capacity(range.len());
                                    for ix in range {
                                        let row = &rows_ref[ix];
                                        items.push(
                                            h_flex()
                                                .id(("apps-act-row", ix))
                                                .w_full()
                                                .min_w_0()
                                                .h(px(48.))
                                                .px_3()
                                                .gap_2()
                                                .items_center()
                                                .justify_between()
                                                .overflow_hidden()
                                                .border_b_1()
                                                .border_color(cx.theme().border)
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .gap_0p5()
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_medium()
                                                                .whitespace_nowrap()
                                                                .overflow_hidden()
                                                                .child(format!(
                                                                    "[{}] {}",
                                                                    row.category,
                                                                    end_truncate(&row.title, 60)
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .whitespace_nowrap()
                                                                .overflow_hidden()
                                                                .text_color(
                                                                    cx.theme().muted_foreground,
                                                                )
                                                                .child(format!(
                                                                    "{} · {}",
                                                                    end_truncate(&row.source, 32),
                                                                    end_truncate(&row.detail, 52)
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    h_flex()
                                                        .flex_shrink_0()
                                                        .gap_2()
                                                        .items_center()
                                                        .child(quiet_value(row.outcome, cx))
                                                        .child(quiet_value(
                                                            row.timestamp_label.clone(),
                                                            cx,
                                                        )),
                                                )
                                                .into_any_element(),
                                        );
                                    }
                                    items
                                }),
                            )
                            .size_full(),
                        ),
                )
            })
    }

    /// Context Permission grants + Independently Authoritative MCP Authorization Matrix viewer.
    pub(super) fn render_permissions_tab(
        &self,
        ui: &AppsUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let matrix = bundled_mcp_matrix();
        let registry = domain_mcp_registry();
        let mut display_grants = preview_perm_grants(ui.break_ui_mode, &ui.dismissed_preview_ids);
        if ui.break_ui_mode != BreakUiMode::Empty {
            display_grants.extend(ui.perm_grants.iter().cloned());
        }

        v_flex()
            .id("apps-permissions-scroll")
            .size_full()
            .min_w_0()
            .gap_4()
            .overflow_y_scroll()
            // 1. Personal Permission Center Active Grants
            .child(section_header(
                format!(
                    "Context Permission Grants ({})",
                    human_plural(display_grants.len(), "grant", "grants")
                ),
                Some(
                    "Scoped, revocable context grants; hard-blocked scopes can never be granted."
                        .into(),
                ),
                cx,
            ))
            .child(self.render_permission_grants_group(&display_grants, cx))
            // 2. Hard-Blocked Scopes Notice
            .child(notice_banner(
                NoticeTone::SecurityOrange,
                format!(
                    "Permanently Hard-Blocked Scopes ({})",
                    matrix.hard_blocked_scopes.len()
                ),
                Some(
                    ContextPermissionScope::ALL
                        .iter()
                        .filter(|s| s.is_hard_blocked())
                        .map(|s| s.title())
                        .collect::<Vec<_>>()
                        .join(" · ")
                        .into(),
                ),
                cx,
            ))
            // 3. Independently Authoritative MCP Authorization Matrix Viewer
            .child(section_header(
                format!(
                    "MCP Authorization Matrix ({} matrix rows · {} live domains)",
                    matrix.domains.len(),
                    registry.len()
                ),
                Some(matrix.policy_note.clone().into()),
                cx,
            ))
            .child(self.render_mcp_authz_matrix_group(ui, matrix, registry, cx))
    }

    fn render_permission_grants_group(
        &self,
        grants: &[PermissionGrantUiRow],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut group = settings_group("apps-permission-grants-group", cx);
        if grants.is_empty() {
            return group.p_3().child(quiet_value(
                "No active Context Permission grants. Apps will prompt on next access.",
                cx,
            ));
        }
        for (idx, grant) in grants.iter().enumerate() {
            if idx > 0 {
                group = group.child(row_divider(cx));
            }
            let gid = grant.id.clone();
            let dur = match grant.duration {
                PermissionDuration::Once => "Once",
                PermissionDuration::OneHour => "1 hour",
                PermissionDuration::UntilRevoked => "Until revoked",
            };
            let uses = grant
                .remaining_uses
                .map(|u| format!(" · {} left", human_plural(u as usize, "use", "uses")))
                .unwrap_or_default();
            group = group.child(apps_wrap_row(
                format!(
                    "{} · {}",
                    end_truncate(&grant.app_name, 34),
                    grant.scope.title()
                ),
                Some(format!("{dur}{uses} · {}", grant.budget_label).into()),
                Button::new(format!("revoke-perm-{gid}"))
                    .xsmall()
                    .danger()
                    .label("Revoke")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let st = cx
                            .default_global::<AppsSphereGlobal>()
                            .entry_mut(&this.window_id);
                        st.perm_grants.retain(|g| g.id != gid);
                        st.dismissed_preview_ids.insert(gid.clone());
                        cx.notify();
                    })),
                cx,
            ));
        }
        group
    }

    fn render_mcp_authz_matrix_group(
        &self,
        ui: &AppsUiState,
        matrix: &McpMatrixDoc,
        registry: &[DomainMcpDescriptor],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut group = settings_group("apps-mcp-authz-matrix-group", cx);
        for (idx, entry) in matrix.domains.iter().enumerate() {
            if idx > 0 {
                group = group.child(row_divider(cx));
            }
            let reg_match = registry
                .iter()
                .find(|d| matches_registry_domain(&entry.domain_id, d));
            // Keep read-only vs mutating counts strictly honest (e.g., core_context has
            // 4 read-only tools + 1 mutating cloak_write_draft tool!).
            let (read_cnt, propose_cnt) = if let Some(d) = reg_match {
                (d.read_tools.len(), d.propose_tools.len())
            } else {
                let write_cnt = entry
                    .explicit_remote_allowlist
                    .iter()
                    .filter(|t| t.contains("_write_") || t.contains("_propose_"))
                    .count();
                (
                    entry
                        .explicit_remote_allowlist
                        .len()
                        .saturating_sub(write_cnt),
                    write_cnt,
                )
            };
            let expanded = ui.expanded_mcp_domain.as_deref() == Some(entry.domain_id.as_str());
            let dom_id = entry.domain_id.clone();

            let summary = format!(
                "Read-only: {read_cnt} · Mutating/Propose: {propose_cnt} · Proposal required: {} · Remote default: {}",
                if entry.requires_proposal_for_mutations {
                    "Yes"
                } else {
                    "No"
                },
                if entry.remote_allowed_by_default {
                    "true"
                } else {
                    "false (explicit allowlist only)"
                },
            );

            group = group
                .child(apps_wrap_row(
                    format!("{} ({})", entry.domain_id, entry.prefixes.join(", ")),
                    Some(summary.into()),
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .flex_wrap()
                        .child(quiet_value(
                            format!("{} remote allowed", entry.explicit_remote_allowlist.len()),
                            cx,
                        ))
                        .child(
                            Button::new(format!("mcp-matrix-exp-{}", entry.domain_id))
                                .xsmall()
                                .ghost()
                                .label(if expanded { "Hide" } else { "Details" })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let st = cx
                                        .default_global::<AppsSphereGlobal>()
                                        .entry_mut(&this.window_id);
                                    if st.expanded_mcp_domain.as_deref() == Some(dom_id.as_str()) {
                                        st.expanded_mcp_domain = None;
                                    } else {
                                        st.expanded_mcp_domain = Some(dom_id.clone());
                                    }
                                    cx.notify();
                                })),
                        ),
                    cx,
                ))
                .when(expanded, |el| {
                    let allowlist_str = if entry.explicit_remote_allowlist.is_empty() {
                        "None (local localhost MCP only)".to_owned()
                    } else {
                        entry.explicit_remote_allowlist.join(", ")
                    };
                    el.child(div().px_3().pb_2().child(quiet_value(
                        format!(
                            "Reviewed by: {} · Explicit remote allowlist: {}",
                            entry.reviewed_by, allowlist_str
                        ),
                        cx,
                    )))
                });
        }

        // Also surface any live registry domains not yet in the bundled matrix JSON (remoteAllowed=false).
        for extra in registry.iter().filter(|d| {
            !matrix
                .domains
                .iter()
                .any(|m| matches_registry_domain(&m.domain_id, d))
        }) {
            group = group.child(row_divider(cx)).child(apps_wrap_row(
                format!("{} (live registry)", extra.domain_id),
                Some(
                    format!(
                        "Read-only: {} · Mutating/Propose: {} · Remote default: false (local localhost only)",
                        extra.read_tools.len(),
                        extra.propose_tools.len()
                    )
                    .into(),
                ),
                quiet_value("0 remote allowed", cx),
                cx,
            ));
        }
        group
    }
}
