//! Work -> Yukon Research Workbench panel (`Challenges`, `Runs`, `Submissions`, `Settings`).

use super::state::WorkWorkbenchView;
use cloak_ui_kit::{BreakUiMode, col, metrics_rows, section_header};
use gpui_kit::*;

impl WorkWorkbenchView {
    pub(super) fn render_yukon_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let preview = matches!(
            self.break_ui_mode,
            BreakUiMode::One | BreakUiMode::WorstCase | BreakUiMode::Huge
        );
        let (f_val, f_sub, p_val) = if preview {
            ("1.82 ms", "arm-matmul-q4 (preview)", "6 / 19")
        } else {
            ("Not loaded", "No local Yukon runs recorded", "0 / 0")
        };
        col()
            .child(section_header(
                "Yukon Research Workbench · Frontier, Pareto & O_NOFOLLOW Inspector",
                Some(
                    "Checkout refuses symlinks; Privacy Shield preflight scans diffs locally."
                        .into(),
                ),
                cx,
            ))
            .child(metrics_rows(
                [
                    ("Frontier", f_val, f_sub),
                    ("Pareto Frontier", p_val, "Accuracy vs memory"),
                    ("Checkout Guard", "O_NOFOLLOW", "0 symlink escapes"),
                ],
                cx,
            ))
    }
}
