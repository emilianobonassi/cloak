//! Bundled offline Help -> Cloak Guide reader (`F1`, PRD Rev 1 §12).
//!
//! Renders all 52 canonical Cloak Guide pages + Desktop Supplements directly from the binary
//! via GPUI Kit `TextView::markdown` with:
//! - intercepted local navigation and `#anchor` section jumping,
//! - Back/Forward history scroll-position preservation,
//! - honest `AppRoute` handling (never closes Help if navigation fails),
//! - working `ExternalCopyOnly` clipboard copy + shared `ExternalBrowserConfirmState` dialog,
//! - per-window state evicted cleanly via `cx.on_window_closed`, and responsive 320px layout.

use crate::spheres::settings::ExternalConfirmOrigin;
use crate::workspace::WorkspaceWindow;
use cloak_desktop_service::GuideLinkTarget;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    text::TextView,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
struct HelpHistoryMeta {
    key: String,
    anchor: Option<String>,
    scroll_offset: Point<Pixels>,
}

#[derive(Debug, Clone, Copy)]
enum PendingHelpScroll {
    Offset(Point<Pixels>),
    Section(usize),
}

struct HelpUiState {
    scroll_handle: ScrollHandle,
    active_anchor: Option<String>,
    back_meta: Vec<HelpHistoryMeta>,
    forward_meta: Vec<HelpHistoryMeta>,
    pending_scroll: Option<PendingHelpScroll>,
    bound_window_id: Option<WindowId>,
    _close_sub: Option<Subscription>,
}

impl Default for HelpUiState {
    fn default() -> Self {
        Self {
            scroll_handle: ScrollHandle::new(),
            active_anchor: None,
            back_meta: Vec::new(),
            forward_meta: Vec::new(),
            pending_scroll: None,
            bound_window_id: None,
            _close_sub: None,
        }
    }
}

#[derive(Default)]
struct HelpUiGlobal {
    windows: BTreeMap<String, HelpUiState>,
}

impl Global for HelpUiGlobal {}

impl HelpUiGlobal {
    fn ensure(window_id: &str, cx: &mut App) {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
        }
        if !cx.global::<Self>().windows.contains_key(window_id) {
            cx.update_global::<Self, _>(|g, _| {
                g.windows.entry(window_id.to_owned()).or_default();
            });
        }
    }

    fn bind_window_close(window_id: &str, window: &mut Window, cx: &mut App) {
        Self::ensure(window_id, cx);
        let live_win_id = window.window_handle().window_id();
        let needs_bind = cx
            .global::<Self>()
            .windows
            .get(window_id)
            .is_some_and(|st| st.bound_window_id != Some(live_win_id));
        if !needs_bind {
            return;
        }
        let win_key = window_id.to_owned();
        let close_sub = cx.on_window_closed(move |cx, closed_id| {
            if closed_id == live_win_id && cx.has_global::<Self>() {
                let should_remove = cx
                    .global::<Self>()
                    .windows
                    .get(&win_key)
                    .is_some_and(|st| st.bound_window_id == Some(closed_id));
                if should_remove {
                    cx.update_global::<Self, _>(|g, _| {
                        g.windows.remove(&win_key);
                    });
                }
            }
        });
        cx.update_global::<Self, _>(|g, _| {
            if let Some(st) = g.windows.get_mut(window_id) {
                st.bound_window_id = Some(live_win_id);
                st._close_sub = Some(close_sub);
            }
        });
    }

    fn mutate<R>(window_id: &str, cx: &mut App, f: impl FnOnce(&mut HelpUiState) -> R) -> R {
        Self::ensure(window_id, cx);
        cx.update_global::<Self, R>(|g, _| f(g.windows.get_mut(window_id).expect("help ui")))
    }
}

#[derive(Debug, Clone)]
struct MarkdownSection {
    anchor: Option<String>,
    markdown: String,
}

/// Computes a GitHub / offline-manifest compatible heading slug matching `docs/offline/manifest.json`.
fn heading_anchor_slug(raw_heading: &str) -> String {
    let mut cleaned = String::with_capacity(raw_heading.len());
    for ch in raw_heading.trim().chars() {
        let low = ch.to_ascii_lowercase();
        if low.is_ascii_alphanumeric() || low == '-' || low.is_whitespace() {
            cleaned.push(low);
        }
    }
    let mut slug = String::with_capacity(cleaned.len());
    let mut prev_dash = false;
    for ch in cleaned.chars() {
        if ch.is_whitespace() || ch == '-' {
            if !slug.is_empty() && !prev_dash {
                slug.push('-');
                prev_dash = true;
            }
        } else {
            slug.push(ch);
            prev_dash = false;
        }
    }
    slug.trim_end_matches('-').to_owned()
}

/// Splits Markdown into heading-delimited sections (ignoring fenced code blocks) so each
/// `#anchor` (auto-slugged or explicit `{#anchor}`) maps to a scrollable child index.
fn split_markdown_sections(md: &str) -> Vec<MarkdownSection> {
    let mut sections: Vec<MarkdownSection> = Vec::new();
    let mut current_anchor: Option<String> = None;
    let mut current_lines: Vec<String> = Vec::new();
    let mut seen_slugs: BTreeMap<String, usize> = BTreeMap::new();
    let mut in_fence: Option<&str> = None;

    for line in md.lines() {
        let trimmed = line.trim_start();
        if let Some(fence) = in_fence {
            if trimmed.starts_with(fence) {
                in_fence = None;
            }
            current_lines.push(line.to_owned());
            continue;
        }
        if trimmed.starts_with("```") {
            in_fence = Some("```");
            current_lines.push(line.to_owned());
            continue;
        }
        if trimmed.starts_with("~~~") {
            in_fence = Some("~~~");
            current_lines.push(line.to_owned());
            continue;
        }

        if let Some((clean_line, title, explicit_anchor)) = parse_atx_heading(trimmed) {
            if !current_lines.is_empty() {
                sections.push(MarkdownSection {
                    anchor: current_anchor.take(),
                    markdown: current_lines.join("\n"),
                });
                current_lines.clear();
            }
            let base = explicit_anchor.unwrap_or_else(|| heading_anchor_slug(&title));
            let unique_slug = if base.is_empty() {
                None
            } else {
                let count = seen_slugs.entry(base.clone()).or_insert(0);
                let out = if *count == 0 {
                    base
                } else {
                    format!("{base}-{}", *count)
                };
                *count += 1;
                Some(out)
            };
            current_anchor = unique_slug;
            current_lines.push(clean_line);
        } else {
            current_lines.push(line.to_owned());
        }
    }

    if !current_lines.is_empty() || sections.is_empty() {
        sections.push(MarkdownSection {
            anchor: current_anchor,
            markdown: current_lines.join("\n"),
        });
    }
    sections
}

fn parse_atx_heading(trimmed: &str) -> Option<(String, String, Option<String>)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let raw_title = rest.trim().trim_end_matches('#').trim();
    if raw_title.is_empty() {
        return None;
    }
    let (title, explicit) = if let Some(start) = raw_title.rfind("{#")
        && raw_title.ends_with('}')
    {
        let cand = raw_title[start + 2..raw_title.len() - 1].trim();
        let valid = !cand.is_empty()
            && cand
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        if valid {
            (
                raw_title[..start].trim().to_owned(),
                Some(cand.to_ascii_lowercase()),
            )
        } else {
            (raw_title.to_owned(), None)
        }
    } else {
        (raw_title.to_owned(), None)
    };
    if title.is_empty() {
        return None;
    }
    let clean_line = format!("{} {title}", &trimmed[..hashes]);
    Some((clean_line, title, explicit))
}

#[derive(IntoElement)]
struct HelpGuideSurface {
    parent: Entity<WorkspaceWindow>,
}

impl RenderOnce for HelpGuideSurface {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let win_id = self.parent.read(cx).window_id.clone();
        HelpUiGlobal::bind_window_close(&win_id, window, cx);
        self.parent
            .update(cx, |this, cx| this.render_help_guide_body(window, cx))
    }
}

impl WorkspaceWindow {
    pub fn is_help_open(&self) -> bool {
        self.help_open
    }

    pub fn active_help_key(&self) -> &str {
        &self.help_active_key
    }

    pub fn active_help_anchor(&self, cx: &App) -> Option<String> {
        cx.try_global::<HelpUiGlobal>()
            .and_then(|g| g.windows.get(&self.window_id))
            .and_then(|st| st.active_anchor.clone())
    }

    pub fn help_scroll_offset(&self, cx: &App) -> Point<Pixels> {
        cx.try_global::<HelpUiGlobal>()
            .and_then(|g| g.windows.get(&self.window_id))
            .map(|st| st.scroll_handle.offset())
            .unwrap_or_default()
    }

    pub fn open_help_guide(
        &mut self,
        key: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_help_guide_at(key, None, window, cx);
    }

    pub fn open_help_guide_at(
        &mut self,
        key: Option<&str>,
        anchor: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        HelpUiGlobal::bind_window_close(&self.window_id, window, cx);
        let was_open = self.help_open;
        let record_history = was_open || !self.help_back_stack.is_empty();
        self.help_open = true;
        if let Some(k) = key {
            let resolved = self
                .help_catalog
                .resolve_page_key(k)
                .map(|m| m.key.clone())
                .unwrap_or_else(|| k.to_owned());
            let _ = self.navigate_help_page_anchor_inner(&resolved, anchor, record_history, cx);
        } else if let Some(a) = anchor {
            let current = self.help_active_key.clone();
            let _ = self.navigate_help_page_anchor_inner(&current, Some(a), record_history, cx);
        }
        let fh = self.help_search_input.focus_handle(cx);
        window.focus(&fh, cx);
        cx.notify();
    }

    pub fn close_help_guide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.help_open = false;
        self.clear_shared_external_browser_confirm(ExternalConfirmOrigin::Help, cx);
        window.focus(&self.window_focus, cx);
        cx.notify();
    }

    pub fn set_help_search_query(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.help_search_input.update(cx, |inp, cx| {
            inp.set_value(query.to_owned(), window, cx);
        });
        cx.notify();
    }

    pub fn navigate_help_page(&mut self, key: &str, cx: &mut Context<Self>) {
        let _ = self.navigate_help_page_anchor(key, None, cx);
    }

    pub fn navigate_help_page_anchor(
        &mut self,
        key: &str,
        anchor: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.navigate_help_page_anchor_inner(key, anchor, true, cx)
    }

    fn navigate_help_page_anchor_inner(
        &mut self,
        key: &str,
        anchor: Option<String>,
        record_history: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.help_catalog.page_meta(key).is_none() {
            return false;
        }
        let norm_anchor = anchor
            .map(|a| a.trim().trim_start_matches('#').to_ascii_lowercase())
            .filter(|a| !a.is_empty());
        let md = self.help_catalog.page_markdown(key).unwrap_or("");
        let sections = split_markdown_sections(md);
        let section_ix = norm_anchor.as_deref().and_then(|target| {
            sections
                .iter()
                .position(|s| s.anchor.as_deref() == Some(target))
        });

        let same_page = self.help_active_key == key;
        let prev_anchor = HelpUiGlobal::mutate(&self.window_id, cx, |st| st.active_anchor.clone());
        if !same_page || prev_anchor != norm_anchor {
            HelpUiGlobal::mutate(&self.window_id, cx, |st| {
                if record_history {
                    let offset = st.scroll_handle.offset();
                    st.back_meta.push(HelpHistoryMeta {
                        key: self.help_active_key.clone(),
                        anchor: st.active_anchor.clone(),
                        scroll_offset: offset,
                    });
                    st.forward_meta.clear();
                }
                st.active_anchor = norm_anchor.clone();
                st.pending_scroll = Some(match section_ix {
                    Some(ix) => PendingHelpScroll::Section(ix),
                    None => PendingHelpScroll::Offset(Point::default()),
                });
            });
            if record_history {
                self.help_back_stack.push(self.help_active_key.clone());
                self.help_forward_stack.clear();
            }
            self.help_active_key = key.to_owned();
            self.clear_shared_external_browser_confirm(ExternalConfirmOrigin::Help, cx);
        } else if let Some(ix) = section_ix {
            HelpUiGlobal::mutate(&self.window_id, cx, |st| {
                st.pending_scroll = Some(PendingHelpScroll::Section(ix));
            });
        }

        self.help_link_notice = match (&norm_anchor, section_ix) {
            (Some(a), None) => Some(format!(
                "Section '#{a}' was not found on this page — showing top of page."
            )),
            _ => None,
        };
        cx.notify();
        true
    }

    pub fn help_go_back(&mut self, cx: &mut Context<Self>) {
        self.step_help_history(false, cx);
    }

    pub fn help_go_forward(&mut self, cx: &mut Context<Self>) {
        self.step_help_history(true, cx);
    }

    fn step_help_history(&mut self, forward: bool, cx: &mut Context<Self>) {
        let next_key = if forward {
            self.help_forward_stack.pop()
        } else {
            self.help_back_stack.pop()
        };
        let Some(target) = next_key else {
            return;
        };
        let current_key = self.help_active_key.clone();
        let target_md = self
            .help_catalog
            .page_markdown(&target)
            .unwrap_or("")
            .to_owned();
        HelpUiGlobal::mutate(&self.window_id, cx, |st| {
            let cur = HelpHistoryMeta {
                key: current_key,
                anchor: st.active_anchor.clone(),
                scroll_offset: st.scroll_handle.offset(),
            };
            let popped = if forward {
                st.back_meta.push(cur);
                st.forward_meta.pop()
            } else {
                st.forward_meta.push(cur);
                st.back_meta.pop()
            };
            if let Some(meta) = popped.filter(|m| m.key == target) {
                let restore = if meta.scroll_offset == Point::default()
                    && let Some(ref a) = meta.anchor
                    && let Some(ix) = split_markdown_sections(&target_md)
                        .iter()
                        .position(|s| s.anchor.as_deref() == Some(a.as_str()))
                {
                    PendingHelpScroll::Section(ix)
                } else {
                    PendingHelpScroll::Offset(meta.scroll_offset)
                };
                st.active_anchor = meta.anchor;
                st.pending_scroll = Some(restore);
            } else {
                st.active_anchor = None;
                st.pending_scroll = Some(PendingHelpScroll::Offset(Point::default()));
            }
        });
        if forward {
            self.help_back_stack.push(self.help_active_key.clone());
        } else {
            self.help_forward_stack.push(self.help_active_key.clone());
        }
        self.help_active_key = target;
        self.help_link_notice = None;
        self.clear_shared_external_browser_confirm(ExternalConfirmOrigin::Help, cx);
        cx.notify();
    }

    pub fn handle_help_link_click(
        &mut self,
        href: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let strict_offline = self.session.read(cx).offline_session_enforced;
        match self
            .help_catalog
            .resolve_link_from(&self.help_active_key, href, strict_offline)
        {
            GuideLinkTarget::InternalPage { key, anchor } => {
                let _ = self.navigate_help_page_anchor(&key, anchor, cx);
            }
            GuideLinkTarget::AppRoute { url } => {
                // Navigation & highlight ONLY — never mutates policy or grants permission!
                // Check `apply_deep_link` success BEFORE closing Help; on failure keep Help open.
                let routed = self.apply_deep_link(&url, window, cx);
                if routed {
                    self.clear_shared_external_browser_confirm(ExternalConfirmOrigin::Help, cx);
                    if !self.help_open {
                        self.help_link_notice = None;
                    }
                } else {
                    self.help_open = true;
                    self.help_link_notice = Some(format!(
                        "Could not open app route '{url}' — keeping Cloak Guide open."
                    ));
                    cx.notify();
                }
            }
            GuideLinkTarget::ExternalCopyOnly { url } => {
                let _ = self.open_shared_external_browser_confirm(
                    ExternalConfirmOrigin::Help,
                    &url,
                    true,
                    window,
                    cx,
                );
                self.help_link_notice = Some(format!(
                    "Strict Offline is active — external link not opened ({url}). Use Copy Link below."
                ));
                cx.notify();
            }
            GuideLinkTarget::ExternalConfirm { url } => {
                match self.open_shared_external_browser_confirm(
                    ExternalConfirmOrigin::Help,
                    &url,
                    false,
                    window,
                    cx,
                ) {
                    Ok(_) => self.help_link_notice = None,
                    Err(err) => self.help_link_notice = Some(format!("Blocked link: {err}")),
                }
                cx.notify();
            }
            GuideLinkTarget::Blocked { reason } => {
                self.clear_shared_external_browser_confirm(ExternalConfirmOrigin::Help, cx);
                self.help_link_notice = Some(format!("Blocked link: {reason}"));
                cx.notify();
            }
        }
    }

    pub(crate) fn render_help_guide_surface(&self, cx: &mut Context<Self>) -> impl IntoElement {
        HelpGuideSurface {
            parent: cx.entity(),
        }
    }

    fn render_help_guide_body(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let query = self.help_search_input.read(cx).value().to_string();
        let hits = self.help_catalog.search(&query);
        let active_meta = self.help_catalog.page_meta(&self.help_active_key).cloned();
        let article_md = self
            .help_catalog
            .page_markdown(&self.help_active_key)
            .unwrap_or("Page unavailable in offline bundle.")
            .to_owned();
        let sections = split_markdown_sections(&article_md);
        let (scroll_handle, active_anchor) = HelpUiGlobal::mutate(&self.window_id, cx, |st| {
            if let Some(pending) = st.pending_scroll.take() {
                match pending {
                    PendingHelpScroll::Offset(off) => st.scroll_handle.set_offset(off),
                    PendingHelpScroll::Section(ix) => st.scroll_handle.scroll_to_item(ix),
                }
            }
            (st.scroll_handle.clone(), st.active_anchor.clone())
        });
        let pending_ext = self.pending_shared_external_browser(ExternalConfirmOrigin::Help, cx);
        let narrow = window.viewport_size().width < px(640.);
        let weak_self = cx.weak_entity();
        let can_back = !self.help_back_stack.is_empty();
        let can_forward = !self.help_forward_stack.is_empty();
        let total_pages = self.help_catalog.pages.len();
        let degraded_note = if self.help_catalog.degraded_manifest {
            Some("Offline guide metadata degraded — showing compiled-in recovery guide.")
        } else if self.help_catalog.degraded_index {
            Some("Search index degraded — browsing all bundled pages remains available.")
        } else {
            None
        };

        let mut nav_col = v_flex().id("help-nav-column").gap_2().min_w_0();
        nav_col = if narrow {
            nav_col.w_full().max_h(px(180.))
        } else {
            nav_col.w(px(280.)).h_full().flex_shrink_0()
        };
        let nav_col = nav_col
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child(format!("Cloak Guide ({total_pages} pages)")),
                    )
                    .child(
                        Button::new("help-close")
                            .xsmall()
                            .ghost()
                            .label("Close")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_help_guide(window, cx);
                            })),
                    ),
            )
            .child(Input::new(&self.help_search_input).id("help-search-input"))
            .when_some(degraded_note, |el, msg| {
                el.child(
                    div()
                        .p_2()
                        .rounded_sm()
                        .border_1()
                        .border_color(cx.theme().warning)
                        .text_xs()
                        .child(msg),
                )
            })
            .child(
                v_flex()
                    .id("help-results-scroll")
                    .flex_1()
                    .min_h_0()
                    .gap_1()
                    .overflow_y_scroll()
                    .children(hits.into_iter().take(60).map(|hit| {
                        let selected = hit.key == self.help_active_key;
                        let key_clone = hit.key.clone();
                        let anchor_clone = hit.matched_anchor.clone();
                        let snippet_opt = (!query.trim().is_empty())
                            .then_some(hit.matched_snippet)
                            .flatten();
                        let btn_id = format!("help-page-{}", hit.key.replace('/', "-"));
                        let mut btn = Button::new(btn_id)
                            .xsmall()
                            .w_full()
                            .label(format!("[{}] {}", hit.group, hit.title))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let _ = this.navigate_help_page_anchor(
                                    &key_clone,
                                    anchor_clone.clone(),
                                    cx,
                                );
                            }));
                        btn = if selected { btn.primary() } else { btn.ghost() };
                        v_flex().w_full().min_w_0().gap_0p5().child(btn).when_some(
                            snippet_opt,
                            |row, snippet| {
                                row.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .px_2()
                                        .pb_1()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(snippet),
                                )
                            },
                        )
                    })),
            );

        let headings = active_meta
            .as_ref()
            .map(|m| m.headings.clone())
            .unwrap_or_default();
        let active_key_for_toc = self.help_active_key.clone();
        let toc_buttons: Vec<Button> = if headings.len() > 1 {
            headings
                .into_iter()
                .take(12)
                .map(|h| {
                    let is_active = active_anchor.as_deref() == Some(h.anchor.as_str());
                    let page_k = active_key_for_toc.clone();
                    let target_a = h.anchor.clone();
                    let mut b = Button::new(format!("help-toc-{}", h.anchor))
                        .xsmall()
                        .label(h.title)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ =
                                this.navigate_help_page_anchor(&page_k, Some(target_a.clone()), cx);
                        }));
                    b = if is_active { b.primary() } else { b.ghost() };
                    b
                })
                .collect()
        } else {
            Vec::new()
        };

        let article_col = v_flex()
            .id("help-article-column")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .gap_2()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .pb_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .flex_wrap()
                            .min_w_0()
                            .child(
                                Button::new("help-back")
                                    .xsmall()
                                    .ghost()
                                    .label("Back")
                                    .disabled(!can_back)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.help_go_back(cx);
                                    })),
                            )
                            .child(
                                Button::new("help-forward")
                                    .xsmall()
                                    .ghost()
                                    .label("Forward")
                                    .disabled(!can_forward)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.help_go_forward(cx);
                                    })),
                            )
                            .child(
                                div().text_sm().font_semibold().child(
                                    active_meta
                                        .as_ref()
                                        .map(|m| m.title.clone())
                                        .unwrap_or_else(|| "Cloak Guide".into()),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Bundled offline · Zero network"),
                    ),
            )
            .when(!toc_buttons.is_empty(), |el| {
                el.child(
                    h_flex()
                        .id("help-section-jumps")
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .gap_1()
                        .flex_wrap()
                        .children(toc_buttons),
                )
            })
            .when_some(pending_ext, |el, ext| {
                el.child(self.render_external_browser_confirm_card(
                    ExternalConfirmOrigin::Help,
                    narrow,
                    &sess,
                    &ext,
                    |this, msg, cx| {
                        this.help_link_notice = msg;
                        cx.notify();
                    },
                    cx,
                ))
            })
            .when_some(self.help_link_notice.clone(), |el, note| {
                el.child(
                    h_flex()
                        .id("help-link-notice")
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .p_2()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .rounded_sm()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().secondary)
                        .child(div().flex_1().min_w_0().text_xs().child(note))
                        .child(
                            Button::new("help-notice-dismiss")
                                .xsmall()
                                .ghost()
                                .label("Dismiss")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.help_link_notice = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(
                v_flex()
                    .id("help-markdown-scroll")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll_handle)
                    .p_2()
                    .gap_2()
                    .children(sections.into_iter().enumerate().map(|(ix, sec)| {
                        let is_target = active_anchor.is_some()
                            && sec.anchor.as_deref() == active_anchor.as_deref();
                        let weak_click = weak_self.clone();
                        let md_id = format!(
                            "help-article-sec-{}-{ix}",
                            self.help_active_key.replace('/', "-")
                        );
                        div()
                            .id(("help-section-wrap", ix))
                            .w_full()
                            .min_w_0()
                            .when(is_target, |el| {
                                el.pl_2()
                                    .border_l_2()
                                    .border_color(cx.theme().primary)
                                    .rounded_sm()
                            })
                            .child(
                                TextView::markdown(md_id, sec.markdown)
                                    .selectable(true)
                                    .on_link_click(move |href, _ev, window, cx| {
                                        let url = href.to_string();
                                        let _ = weak_click.update(cx, |this, cx| {
                                            this.handle_help_link_click(&url, window, cx);
                                        });
                                    }),
                            )
                    })),
            );

        let container = if narrow { v_flex() } else { h_flex() };
        container
            .id("cloak-offline-help-surface")
            .size_full()
            .min_w_0()
            .p_3()
            .gap_3()
            .child(nav_col)
            .child(article_col)
    }
}
