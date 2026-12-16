//! Bundled offline Help -> Cloak Guide reader (`F1`, PRD Rev 1 §12).
//!
//! Renders all 51 canonical Cloak Guide pages + Desktop Supplements directly from the binary
//! via GPUI Kit `TextView::markdown` with intercepted local navigation, zero network calls,
//! strict-offline external link gating, and settings deep-link routing (navigation only).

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

impl WorkspaceWindow {
    pub fn is_help_open(&self) -> bool {
        self.help_open
    }

    pub fn active_help_key(&self) -> &str {
        &self.help_active_key
    }

    pub fn open_help_guide(
        &mut self,
        key: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.help_open = true;
        if let Some(k) = key {
            self.navigate_help_page(k, cx);
        }
        let fh = self.help_search_input.focus_handle(cx);
        window.focus(&fh, cx);
        cx.notify();
    }

    pub fn close_help_guide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.help_open = false;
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
        if self.help_catalog.page_meta(key).is_none() {
            return;
        }
        if self.help_active_key != key {
            self.help_back_stack.push(self.help_active_key.clone());
            self.help_forward_stack.clear();
            self.help_active_key = key.to_owned();
            self.help_link_notice = None;
        }
        cx.notify();
    }

    pub fn help_go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.help_back_stack.pop() {
            self.help_forward_stack.push(self.help_active_key.clone());
            self.help_active_key = prev;
            self.help_link_notice = None;
            cx.notify();
        }
    }

    pub fn help_go_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.help_forward_stack.pop() {
            self.help_back_stack.push(self.help_active_key.clone());
            self.help_active_key = next;
            self.help_link_notice = None;
            cx.notify();
        }
    }

    pub fn handle_help_link_click(
        &mut self,
        href: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let strict_offline = self.session.read(cx).offline_session_enforced;
        match self.help_catalog.resolve_link(href, strict_offline) {
            GuideLinkTarget::InternalPage { key, .. } => {
                self.navigate_help_page(&key, cx);
            }
            GuideLinkTarget::AppRoute { url } => {
                // Navigation & highlight ONLY — never mutates policy or grants permission!
                self.help_open = false;
                let _ = self.apply_deep_link(&url, window, cx);
            }
            GuideLinkTarget::ExternalCopyOnly { url } => {
                self.help_link_notice = Some(format!(
                    "Strict Offline is active — external link not opened (Copy link: {url})"
                ));
                cx.notify();
            }
            GuideLinkTarget::ExternalConfirm { url } => {
                self.help_link_notice = Some(format!(
                    "External link requires explicit browser confirmation: {url}"
                ));
                cx.notify();
            }
            GuideLinkTarget::Blocked { reason } => {
                self.help_link_notice = Some(format!("Blocked link: {reason}"));
                cx.notify();
            }
        }
    }

    pub(crate) fn render_help_guide_surface(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.help_search_input.read(cx).value().to_string();
        let hits = self.help_catalog.search(&query);
        let active_meta = self.help_catalog.page_meta(&self.help_active_key).cloned();
        let article_md = self
            .help_catalog
            .page_markdown(&self.help_active_key)
            .unwrap_or("Page unavailable in offline bundle.")
            .to_owned();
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

        h_flex()
            .id("cloak-offline-help-surface")
            .size_full()
            .p_3()
            .gap_3()
            .child(
                v_flex()
                    .id("help-nav-column")
                    .w(px(280.))
                    .h_full()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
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
                                let btn_id = format!("help-page-{}", hit.key.replace('/', "-"));
                                let mut btn = Button::new(btn_id)
                                    .xsmall()
                                    .w_full()
                                    .label(format!("[{}] {}", hit.group, hit.title))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate_help_page(&key_clone, cx);
                                    }));
                                btn = if selected { btn.primary() } else { btn.ghost() };
                                btn
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("help-article-column")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .justify_between()
                            .pb_2()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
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
                    .when_some(self.help_link_notice.clone(), |el, note| {
                        el.child(
                            div()
                                .id("help-link-notice")
                                .p_2()
                                .rounded_sm()
                                .border_1()
                                .border_color(cx.theme().border)
                                .bg(cx.theme().secondary)
                                .text_xs()
                                .child(note),
                        )
                    })
                    .child(
                        div()
                            .id("help-markdown-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_2()
                            .child(
                                TextView::markdown("help-article-view", article_md)
                                    .selectable(true)
                                    .on_link_click(move |href, _ev, window, cx| {
                                        let url = href.to_string();
                                        let _ = weak_self.update(cx, |this, cx| {
                                            this.handle_help_link_click(&url, window, cx);
                                        });
                                    }),
                            ),
                    ),
            )
    }
}
