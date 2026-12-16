//! Local Work sphere renderer (`WP-2H` / `WP-2I` ownership seam).

use crate::state::LOCAL_WORK_INTEGRATIONS;
use crate::workspace::WorkspaceWindow;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::*;

impl WorkspaceWindow {
    pub(crate) fn render_work_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("work-sphere-surface")
            .size_full()
            .p_4()
            .gap_2()
            .overflow_y_scroll()
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Local Work Integrations (Overview + all 10 macOS integrations)"),
            )
            .children(LOCAL_WORK_INTEGRATIONS.iter().map(|item| {
                h_flex()
                    .p_2()
                    .rounded_sm()
                    .border_1()
                    .border_color(cx.theme().border)
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .child(format!("{} · {}", item.label, item.category)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(item.scope_note),
                    )
            }))
    }
}
