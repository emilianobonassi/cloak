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
use gpui_kit::*;
use state::RegentsWorkbenchView;
use std::collections::HashMap;

#[derive(Default)]
struct RegentsSphereRegistry {
    views: HashMap<EntityId, Entity<RegentsWorkbenchView>>,
}

impl Global for RegentsSphereRegistry {}

pub(crate) fn remove_regents_view(ws_id: EntityId, cx: &mut App) {
    if !cx.has_global::<RegentsSphereRegistry>() {
        return;
    }
    cx.update_global::<RegentsSphereRegistry, _>(|reg, _| {
        reg.views.remove(&ws_id);
    });
}

impl WorkspaceWindow {
    pub(crate) fn render_regents_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ws_id = cx.entity_id();
        let existing = cx
            .try_global::<RegentsSphereRegistry>()
            .and_then(|reg| reg.views.get(&ws_id).cloned());

        let view = if let Some(v) = existing {
            v
        } else {
            let ws_entity = cx.entity();
            let svc = self.service.clone();
            let sess_ent = self.session.clone();
            let host_ent = self.host_readonly.clone();
            let initial_sess = self.session.read(cx).clone();
            let created = cx.new(|cx| {
                RegentsWorkbenchView::new(ws_entity, svc, sess_ent, host_ent, &initial_sess, cx)
            });
            if !cx.has_global::<RegentsSphereRegistry>() {
                cx.set_global(RegentsSphereRegistry::default());
            }
            cx.update_global::<RegentsSphereRegistry, _>(|reg, _| {
                reg.views.insert(ws_id, created.clone());
            });
            created
        };

        div()
            .id("regents-sphere-surface")
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .child(view)
    }
}
