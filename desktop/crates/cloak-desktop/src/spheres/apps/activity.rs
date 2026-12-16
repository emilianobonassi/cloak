//! Connected Apps -> Live Activity (virtualized SQLite ledger, zero pagination footers)
//! and Permissions (Personal Permission Center + Independently Authoritative MCP Authz Matrix).

use super::break_ui::{LiveActivityRow, build_extra_activity_rows, preview_perm_grants};
use super::state::{AppsSphereGlobal, AppsUiState, PermissionGrantUiRow};
use crate::workspace::WorkspaceWindow;
use cloak_core::app_platform::{DomainMcpDescriptor, domain_mcp_registry};
use cloak_core::permissions::{ContextPermissionScope, PermissionDuration};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, act_btn, action_row, adaptive_row, banner, btn_pair,
    choice_strip, end_truncate, grouped_rows, header_bar, human_plural, kv_sub, list_or_notice,
    maybe_group_rows, pick, quiet_value, row_wrap, section_sub, v_scroll, vlist_flex_frame,
    vlist_row,
};
use gpui_kit::component::{
    ActiveTheme as _, h_flex,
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
    pub(super) fn render_live_activity_tab(
        &self,
        ui: &AppsUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cursor_seq = self.session.read(cx).cursor_seq;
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
                .0
                .entry_mut(&self.window_id);
            st.cached_audit_seq = Some(cursor_seq);
            st.cached_audit_rows = fresh.clone();
            fresh
        };

        let mut combined: Vec<LiveActivityRow> = Vec::new();
        if !matches!(ui.break_ui_mode, BreakUiMode::Empty | BreakUiMode::One) {
            combined.extend(live_audit_rows);
        }
        let max_seq = combined.iter().map(|r| r.seq).max().unwrap_or(0);
        combined.extend(build_extra_activity_rows(ui.break_ui_mode, max_seq));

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

        let (wid_cat, weak_cat) = (self.window_id.clone(), cx.weak_entity());
        let filters = btn_pair(
            choice_strip(
                "act-cat",
                &[
                    ("All", "All"),
                    ("Firewall", "Firewall"),
                    ("MCP", "MCP"),
                    ("Proposals", "Proposals"),
                    ("Lifecycle", "Lifecycle"),
                ],
                ui.activity_category_filter,
                move |cat, _, cx| {
                    cx.default_global::<AppsSphereGlobal>()
                        .0
                        .entry_mut(&wid_cat)
                        .activity_category_filter = cat;
                    let _ = weak_cat.update(cx, |_, cx| cx.notify());
                },
            ),
            act_btn(
                "act-open-search-btn",
                pick(
                    ui.activity_search_input.is_some(),
                    "Focus Filter",
                    "Filter text…",
                ),
                Btn::Ghost,
                cx.listener(|this, _, window, cx| {
                    AppsSphereGlobal::ensure_window_eviction(&this.window_id, window, cx);
                    let existing = cx
                        .default_global::<AppsSphereGlobal>()
                        .0
                        .entry_mut(&this.window_id)
                        .activity_search_input
                        .clone();
                    let inp = existing.unwrap_or_else(|| {
                        let i = cx.new(|cx| {
                            InputState::new(window, cx)
                                .placeholder("Filter events by app, tool, or action...")
                        });
                        let win_id = this.window_id.clone();
                        let sub = cx.subscribe(&i, move |_, state, ev: &InputEvent, cx| {
                            if matches!(ev, InputEvent::Change) {
                                cx.default_global::<AppsSphereGlobal>()
                                    .0
                                    .entry_mut(&win_id)
                                    .activity_search_query = state.read(cx).value().to_string();
                                cx.notify();
                            }
                        });
                        let g = &mut cx.default_global::<AppsSphereGlobal>().0;
                        g.entry_mut(&this.window_id).activity_search_input = Some(i.clone());
                        g.add_subscription(&this.window_id, sub);
                        i
                    });
                    let fh = inp.focus_handle(cx);
                    window.focus(&fh, cx);
                    cx.notify();
                }),
            ),
        )
        .gap_1()
        .into_any_element();

        v_flex()
            .id("apps-live-activity-surface")
            .size_full()
            .min_w_0()
            .gap_3()
            .child(header_bar(
                format!("Live Activity ({})", human_plural(count, "event", "events")),
                Some("SQLite WAL redacted audit + localhost:8742 events · virtualized (0 pagination footers).".into()),
                Some(filters),
                cx,
            ))
            .when_some(ui.activity_search_input.clone(), |el, inp| {
                el.child(Input::new(&inp).id("apps-activity-search-input").w_full())
            })
            .child(list_or_notice(
                count == 0,
                "No matching activity events",
                "Clear filters or trigger a Connected App or review action to record events.",
                cx,
                |cx| {
                    vlist_flex_frame(
                        "apps-activity-virtual-frame",
                        260.0,
                        uniform_list(
                            "apps-activity-uniform-list",
                            count,
                            cx.processor(move |_this, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .map(|ix| {
                                        let row = &rows_ref[ix];
                                        let right = h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(quiet_value(row.outcome, cx))
                                            .child(quiet_value(row.timestamp_label.clone(), cx));
                                        vlist_row(
                                            ("apps-act-row", ix),
                                            48.0,
                                            cx.theme().border,
                                            format!(
                                                "[{}] {}",
                                                row.category,
                                                end_truncate(&row.title, 60)
                                            ),
                                            Some(
                                                format!(
                                                    "{} · {}",
                                                    end_truncate(&row.source, 32),
                                                    end_truncate(&row.detail, 52)
                                                )
                                                .into(),
                                            ),
                                            right,
                                            cx,
                                        )
                                        .into_any_element()
                                    })
                                    .collect()
                            }),
                        )
                        .size_full(),
                        cx,
                    )
                },
            ))
    }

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

        v_scroll("apps-permissions-scroll")
            .gap_4()
            .child(section_sub(
                format!(
                    "Context Permission Grants ({})",
                    human_plural(display_grants.len(), "grant", "grants")
                ),
                "Scoped, revocable context grants; hard-blocked scopes can never be granted.",
                cx,
            ))
            .child(self.render_permission_grants_group(&display_grants, cx))
            .child(banner(
                NoticeTone::SecurityOrange,
                format!(
                    "Permanently Hard-Blocked Scopes ({})",
                    matrix.hard_blocked_scopes.len()
                ),
                ContextPermissionScope::ALL
                    .iter()
                    .filter(|s| s.is_hard_blocked())
                    .map(|s| s.title())
                    .collect::<Vec<_>>()
                    .join(" · "),
                cx,
            ))
            .child(section_sub(
                format!(
                    "MCP Authorization Matrix ({} matrix rows · {} live domains)",
                    matrix.domains.len(),
                    registry.len()
                ),
                matrix.policy_note.clone(),
                cx,
            ))
            .child(self.render_mcp_authz_matrix_group(ui, matrix, registry, cx))
    }

    fn render_permission_grants_group(
        &self,
        grants: &[PermissionGrantUiRow],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows: Vec<AnyElement> = grants
            .iter()
            .map(|grant| {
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
                action_row(
                    format!(
                        "{} · {}",
                        end_truncate(&grant.app_name, 34),
                        grant.scope.title()
                    ),
                    format!("{dur}{uses} · {}", grant.budget_label),
                    (format!("revoke-perm-{gid}"), "Revoke", Btn::Danger, false),
                    cx.listener(move |this, _, _, cx| {
                        let id_c = gid.clone();
                        this.update_apps_ui(cx, |st| {
                            st.perm_grants.retain(|g| g.id != id_c);
                            st.dismissed_preview_ids.insert(id_c);
                        });
                    }),
                    cx,
                )
            })
            .collect();
        maybe_group_rows(
            "apps-permission-grants-group",
            "No active Context Permission grants. Apps will prompt on next access.",
            rows,
            cx,
        )
    }

    fn render_mcp_authz_matrix_group(
        &self,
        ui: &AppsUiState,
        matrix: &McpMatrixDoc,
        registry: &[DomainMcpDescriptor],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut rows: Vec<AnyElement> = matrix
            .domains
            .iter()
            .map(|entry| {
                let reg_match = registry.iter().find(|d| matches_registry_domain(&entry.domain_id, d));
                let (read_cnt, propose_cnt) = if let Some(d) = reg_match {
                    (d.read_tools.len(), d.propose_tools.len())
                } else {
                    let w = entry
                        .explicit_remote_allowlist
                        .iter()
                        .filter(|t| t.contains("_write_") || t.contains("_propose_"))
                        .count();
                    (entry.explicit_remote_allowlist.len().saturating_sub(w), w)
                };
                let expanded = ui.expanded_mcp_domain.as_deref() == Some(entry.domain_id.as_str());
                let dom_id = entry.domain_id.clone();
                let summary = format!(
                    "Read-only: {read_cnt} · Mutating/Propose: {propose_cnt} · Proposal required: {} · Remote default: {}",
                    pick(entry.requires_proposal_for_mutations, "Yes", "No"),
                    pick(entry.remote_allowed_by_default, "true", "false (explicit allowlist only)"),
                );
                v_flex()
                    .child(adaptive_row(
                        format!("{} ({})", entry.domain_id, entry.prefixes.join(", ")),
                        Some(summary.into()),
                        row_wrap()
                            .child(quiet_value(
                                format!("{} remote allowed", entry.explicit_remote_allowlist.len()),
                                cx,
                            ))
                            .child(act_btn(
                                format!("mcp-matrix-exp-{}", entry.domain_id),
                                pick(expanded, "Hide", "Details"),
                                Btn::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    let d = dom_id.clone();
                                    this.update_apps_ui(cx, |st| {
                                        st.expanded_mcp_domain =
                                            (st.expanded_mcp_domain.as_deref() != Some(d.as_str()))
                                                .then_some(d);
                                    });
                                }),
                            )),
                        cx,
                    ))
                    .when(expanded, |el| {
                        let allow = if entry.explicit_remote_allowlist.is_empty() {
                            "None (local localhost MCP only)".to_owned()
                        } else {
                            entry.explicit_remote_allowlist.join(", ")
                        };
                        el.child(div().px_3().pb_2().child(quiet_value(
                            format!("Reviewed by: {} · Explicit remote allowlist: {allow}", entry.reviewed_by),
                            cx,
                        )))
                    })
                    .into_any_element()
            })
            .collect();

        for extra in registry.iter().filter(|d| {
            !matrix
                .domains
                .iter()
                .any(|m| matches_registry_domain(&m.domain_id, d))
        }) {
            rows.push(kv_sub(
                format!("{} (live registry)", extra.domain_id),
                format!(
                    "Read-only: {} · Mutating/Propose: {} · Remote default: false (local localhost only)",
                    extra.read_tools.len(),
                    extra.propose_tools.len()
                ),
                "0 remote allowed",
                cx,
            ));
        }

        grouped_rows("apps-mcp-authz-matrix-group", rows, cx)
    }
}
