//! Private Funds sphere renderer (`WP-2F` / `WP-2G` ownership seam).

use crate::workspace::WorkspaceWindow;
use cloak_desktop_service::LifecycleEvent;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, button::Button, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wallet_clear_sign_core::format_exact_decimal;

impl WorkspaceWindow {
    pub(crate) fn render_private_funds_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let funds = self.funds.read(cx).clone();
        let locale = self.session.read(cx).display_locale;
        v_flex()
            .id("private-funds-surface")
            .size_full()
            .p_4()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_sm().font_semibold().child(format!(
                        "Active rail: {}",
                        funds.selected_rail
                    )))
                    .child(
                        Button::new("private-switch-rail")
                            .xsmall()
                            .label("Switch to Zcash rail (triggers teardown)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.service.handle_lifecycle_event(
                                    LifecycleEvent::RailChanged {
                                        new_rail: "zcash-fixture".into(),
                                    },
                                );
                                this.funds.update(cx, |f, cx| {
                                    f.selected_rail = "zcash-fixture".into();
                                    f.deactivated_message = Some(
                                        "Previous rail deactivated and clipboard cleared on rail switch."
                                            .into(),
                                    );
                                    cx.notify();
                                });
                                this.refresh_all_stores(cx);
                                cx.notify();
                            })),
                    ),
            )
            .when_some(funds.deactivated_message, |el, msg| {
                el.child(div().text_xs().text_color(cx.theme().muted_foreground).child(msg))
            })
            .children(funds.positions.into_iter().map(|pos| {
                let obs = pos
                    .observed
                    .format_with_unit(locale)
                    .unwrap_or_else(|_| pos.observed.atomic_decimal.clone());
                let holds = pos
                    .total_unresolved_holds()
                    .map(|h| format_exact_decimal(h, pos.observed.decimals, true))
                    .unwrap_or_else(|_| "0".into());
                div()
                    .p_3()
                    .rounded_sm()
                    .border_1()
                    .border_color(cx.theme().border)
                    .text_sm()
                    .child(format!(
                        "{} · Observed: {} · Unresolved holds: {}",
                        pos.account_id, obs, holds
                    ))
            }))
    }
}
