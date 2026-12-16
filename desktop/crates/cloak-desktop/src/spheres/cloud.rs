//! Cloud & Credits sphere renderer (`WP-2D` ownership seam).

use crate::state::cloud_tabs_for_profile;
use crate::workspace::WorkspaceWindow;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl WorkspaceWindow {
    pub(crate) fn render_cloud_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let profile = self.session.read(cx).security_profile;
        let tabs = cloud_tabs_for_profile(profile);
        v_flex()
            .id("cloud-sphere-surface")
            .size_full()
            .p_4()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Profile-Gated Cloud & Credits Tabs"),
            )
            .when(tabs.is_empty(), |el| {
                el.child(
                    div()
                        .p_3()
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().border)
                        .text_sm()
                        .child("Local only mode is active: cloud providers and funding tabs are disabled."),
                )
            })
            .when(!tabs.is_empty(), |el| {
                el.child(h_flex().gap_2().flex_wrap().children(tabs.iter().map(|t| {
                    div()
                        .px_3()
                        .py_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(cx.theme().border)
                        .text_xs()
                        .child(*t)
                })))
            })
            .child(self.render_cloud_catalog_summary(cx))
    }

    fn render_cloud_catalog_summary(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let host = self.host_readonly.read(cx).host.clone();
        v_flex()
            .id("cloud-catalog-summary")
            .p_3()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .child(div().text_xs().font_semibold().child(format!(
                "Bundled Signed Provider Catalog (rev {} · {} providers · {} models)",
                host.catalog_revision, host.provider_count, host.catalog_model_count
            )))
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .children(host.providers.into_iter().take(12).map(|p| {
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .text_xs()
                            .text_color(if p.allowed_in_active_profile {
                                cx.theme().foreground
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(format!(
                                "{} ({}){}",
                                p.display_name,
                                p.model_count,
                                if p.allowed_in_active_profile {
                                    ""
                                } else {
                                    " · blocked"
                                }
                            ))
                    })),
            )
    }
}
