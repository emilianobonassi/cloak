//! Regents sphere renderer (`WP-2J` ownership seam).
//!
//! Covers `All Apps` (`gallery`) + all 11 Regents slugs (preserving `tauri.regents.today`
//! alias cleanly while never displaying `"Today"` in primary headers), distinct colored
//! 13-block Crown logos, Regents Account (OAuth PKCE + Techtree orders/downloads),
//! Regents Agents modal, Phone Companion (`cloak-handoff` + `aztec-zktls` Revolut queue),
//! native `v_virtual_list`, and dev-only `/break-ui` stress mode.

mod companion;
mod schema;
mod shell;
mod state;

use crate::workspace::WorkspaceWindow;
use cloak_ui_kit::SphereViewRegistry;
use gpui_kit::*;
use state::RegentsWorkbenchView;

pub(crate) fn remove_regents_view(ws_id: EntityId, cx: &mut App) {
    SphereViewRegistry::<RegentsWorkbenchView>::remove(ws_id, cx);
}

impl WorkspaceWindow {
    fn regents_view(&self, cx: &mut Context<Self>) -> Entity<RegentsWorkbenchView> {
        let (ws_id, ws_entity, svc) = (cx.entity_id(), cx.entity(), self.service.clone());
        let (sess_ent, host_ent) = (self.session.clone(), self.host_readonly.clone());
        let initial_sess = self.session.read(cx).clone();
        SphereViewRegistry::get_or_insert(ws_id, cx, |cx| {
            RegentsWorkbenchView::new(ws_entity, svc, sess_ent, host_ent, &initial_sess, cx)
        })
    }

    pub fn apply_regents_sub_route(
        &mut self,
        sub: Option<&str>,
        item_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let view = self.regents_view(cx);
        view.update(cx, |v, cx| {
            v.apply_sub_route(sub, item_id);
            cx.notify();
        });
    }

    pub(crate) fn render_regents_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.regents_view(cx);
        div()
            .id("regents-sphere-surface")
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .child(view)
    }
}
