//! Chat sphere renderer & draft send action (`WP-2A` ownership seam).

use crate::workspace::WorkspaceWindow;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::*;

impl WorkspaceWindow {
    pub(crate) fn send_chat_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.chat_input.read(cx).value().to_string();
        if draft.trim().is_empty() {
            return;
        }
        let updated = self.service.append_chat_user_message(&draft);
        self.chat.update(cx, |store, cx| {
            store.replay = updated;
            cx.notify();
        });
        self.chat_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        cx.notify();
    }

    pub(crate) fn render_chat_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let replay = self.chat.read(cx).replay.clone();
        v_flex()
            .id("chat-sphere-surface")
            .size_full()
            .p_4()
            .gap_3()
            .child(self.render_chat_preferences_header(cx))
            .child(
                v_flex()
                    .id("chat-transcript-scroll")
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .overflow_y_scroll()
                    .children(replay.messages.into_iter().rev().take(24).rev().map(|m| {
                        v_flex()
                            .id(format!("chat-msg-{}", m.id))
                            .p_2()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if m.streaming {
                                        format!("{} (streaming...)", m.role)
                                    } else {
                                        m.role
                                    }),
                            )
                            .child(div().text_sm().child(m.content))
                    })),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Input::new(&self.chat_input).id("chat-draft-input").flex_1())
                    .child(
                        Button::new("chat-send-btn")
                            .small()
                            .primary()
                            .label("Send")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.send_chat_draft(window, cx);
                            })),
                    ),
            )
    }
}
