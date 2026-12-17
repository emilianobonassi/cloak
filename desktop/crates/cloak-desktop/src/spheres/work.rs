//! Local Work sphere renderer (`WP-2H` / `WP-2I` ownership seam).
//!
//! Drives ALL 12 Local Work tabs (Overview, Darkbloom, Antseed, Malibu, Taskmarket, POIDH,
//! Arkhai SCM, Yukon, Bio & Molecule, Pearl, IMD, Visa CLI Work) from ONE schema-driven
//! `WorkWorkbenchShell` with an Action-Graph readiness strip, native `v_virtual_list` scrolling,
//! `ApprovalBindingV3` clear-sign drawer, and dev-only `/break-ui` toggle.

pub(crate) mod bio_viewer;
mod darkbloom;
mod panels;
mod schema;
mod shell;
mod state;
mod yukon;

use crate::state::CloakSphere;
use crate::workspace::WorkspaceWindow;
use cloak_platform::chrome::CloakDestination;
use cloak_ui_kit::{BreakUiMode, SphereViewRegistry};
use gpui_kit::*;
use state::WorkWorkbenchView;

pub(crate) fn pick<T>(cond: bool, t: T, f: T) -> T {
    if cond { t } else { f }
}

pub(crate) fn remove_work_view(ws_id: EntityId, cx: &mut App) {
    SphereViewRegistry::<WorkWorkbenchView>::remove(ws_id, cx);
}

pub(crate) fn notify_work_break_ui_changed(ws_id: EntityId, next: BreakUiMode, cx: &mut App) {
    if let Some(view) = SphereViewRegistry::<WorkWorkbenchView>::get(ws_id, cx) {
        view.update(cx, |v, cx| v.on_break_ui_mode_changed(next, cx));
    }
}

impl WorkspaceWindow {
    fn work_view(&self, cx: &mut Context<Self>) -> Entity<WorkWorkbenchView> {
        let (ws_id, ws_entity, svc) = (cx.entity_id(), cx.entity(), self.service.clone());
        let (sess_ent, host_ent) = (self.session.clone(), self.host_readonly.clone());
        let initial_visible = self.active_sphere == CloakSphere::Work && !self.help_open;
        let win_id = self.window_id.clone();
        SphereViewRegistry::get_or_insert(ws_id, cx, |cx| {
            WorkWorkbenchView::new(
                ws_entity,
                win_id,
                svc,
                sess_ent,
                host_ent,
                initial_visible,
                cx,
            )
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
            v.apply_sub_route(sub, item_id, cx);
            v.maybe_auto_refresh_darkbloom_from_session(cx);
            cx.notify();
        });
    }

    pub(crate) fn sync_work_from_router(&self, cx: &mut Context<Self>) -> bool {
        let Some(CloakDestination::Work { sub, item_id }) =
            crate::router::consume_destination_for_window(&self.window_id, cx, |d| {
                matches!(d, CloakDestination::Work { .. })
            })
        else {
            return false;
        };
        let view = self.work_view(cx);
        view.update(cx, |v, cx| {
            v.apply_sub_route(Some(sub.canonical_slug()), item_id.as_deref(), cx);
            v.maybe_auto_refresh_darkbloom_from_session(cx);
            cx.notify();
        });
        true
    }

    pub(crate) fn render_work_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = self.sync_work_from_router(cx);
        let view = self.work_view(cx);
        div()
            .id("work-sphere-surface")
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .child(view)
    }
}
