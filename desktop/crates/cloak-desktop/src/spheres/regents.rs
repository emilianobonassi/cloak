//! Regents sphere renderer (`WP-2J` ownership seam).

use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::*;

impl WorkspaceWindow {
    pub(crate) fn render_regents_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let host = self.host_readonly.read(cx).host.clone();
        let allowed = !sess.offline_session_enforced
            && sess.security_profile == SecurityProfile::PrivateCloud;
        v_flex()
            .id("regents-sphere-surface")
            .size_full()
            .p_4()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Regents Account & Workspace (Read-Only Projection)"),
            )
            .child(
                v_flex()
                    .p_3()
                    .gap_1()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(div().text_xs().font_semibold().child(if allowed {
                        "Cloud profile active — ready for authenticated workspace sync"
                    } else {
                        "Offline / Local boundary active — Regents cloud sync paused"
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "Door port: 127.0.0.1:{} · Apps paused: {} · Read-only enforced: {}",
                                host.door_port, sess.apps_paused, host.read_only_enforced
                            )),
                    ),
            )
    }
}
