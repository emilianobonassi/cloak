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
use gpui_kit::*;
use state::WorkWorkbenchView;
use std::collections::HashMap;

#[derive(Default)]
struct WorkSphereRegistry {
    views: HashMap<EntityId, Entity<WorkWorkbenchView>>,
}

impl Global for WorkSphereRegistry {}

pub(crate) fn remove_work_view(ws_id: EntityId, cx: &mut App) {
    if !cx.has_global::<WorkSphereRegistry>() {
        return;
    }
    cx.update_global::<WorkSphereRegistry, _>(|reg, _| {
        reg.views.remove(&ws_id);
    });
}

impl WorkspaceWindow {
    pub(crate) fn render_work_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ws_id = cx.entity_id();
        let existing = cx
            .try_global::<WorkSphereRegistry>()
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
                WorkWorkbenchView::new(ws_entity, svc, sess_ent, host_ent, &initial_sess, cx)
            });
            if !cx.has_global::<WorkSphereRegistry>() {
                cx.set_global(WorkSphereRegistry::default());
            }
            cx.update_global::<WorkSphereRegistry, _>(|reg, _| {
                reg.views.insert(ws_id, created.clone());
            });
            created
        };

        div()
            .id("work-sphere-surface")
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .child(view)
    }
}
