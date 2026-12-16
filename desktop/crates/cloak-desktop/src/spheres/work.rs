//! Local Work sphere renderer (`WP-2H` / `WP-2I` ownership seam).
//!
//! Drives ALL 12 Local Work tabs (Overview, Darkbloom, Antseed, Malibu, Taskmarket, POIDH,
//! Arkhai SCM, Yukon, Bio & Molecule, Pearl, IMD, Visa CLI Work) from ONE schema-driven
//! `WorkWorkbenchShell` with an Action-Graph readiness strip, native `v_virtual_list` scrolling,
//! `ApprovalBindingV3` clear-sign drawer, and dev-only `/break-ui` toggle.

mod panels;
mod schema;
mod shell;
mod state;

use crate::workspace::WorkspaceWindow;
use cloak_ui_kit::SphereViewRegistry;
use gpui_kit::*;
use state::WorkWorkbenchView;

pub(crate) fn remove_work_view(ws_id: EntityId, cx: &mut App) {
    SphereViewRegistry::<WorkWorkbenchView>::remove(ws_id, cx);
}

impl WorkspaceWindow {
    fn work_view(&self, cx: &mut Context<Self>) -> Entity<WorkWorkbenchView> {
        let (ws_id, ws_entity, svc) = (cx.entity_id(), cx.entity(), self.service.clone());
        let (sess_ent, host_ent) = (self.session.clone(), self.host_readonly.clone());
        let initial_sess = self.session.read(cx).clone();
        SphereViewRegistry::get_or_insert(ws_id, cx, |cx| {
            WorkWorkbenchView::new(ws_entity, svc, sess_ent, host_ent, &initial_sess, cx)
        })
    }

    pub fn apply_work_sub_route(
        &mut self,
        sub: Option<&str>,
        item_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let view = self.work_view(cx);
        view.update(cx, |v, cx| {
            v.apply_sub_route(sub, item_id);
            cx.notify();
        });
    }

    pub(crate) fn render_work_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.work_view(cx);
        div()
            .id("work-sphere-surface")
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .child(view)
    }
}
