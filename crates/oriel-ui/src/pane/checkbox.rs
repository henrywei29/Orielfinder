use super::*;
#[cfg(not(feature = "release"))]
use crate::views::{checkbox::header_state, ViewMode};

impl Pane<'_> {
    pub(crate) fn apply_checkboxes(&mut self, ctx: &mut PaneContext<'_>) {
        let enabled = ctx.settings.bool_value("ShowCheckboxes").unwrap_or(false);
        self.s.views.set_checkboxes(enabled);
        self.s.search.set_checkboxes(enabled);
        self.drag_cancel_press();
        self.finish_marquee(ctx);
        self.cancel_miller_open(ctx);
        ctx.changed(true);
    }

    #[cfg(not(feature = "release"))]
    pub(crate) fn checkbox_state(&self, ctx: &PaneContext<'_>) {
        let view = self.s.views.active();
        let m = self.interaction_model();
        record(
            ctx.diag,
            "checkbox_state",
            &[
                ("enabled", &view.checkboxes_enabled().to_string()),
                (
                    "view",
                    match self.s.views.mode {
                        ViewMode::Details => "details",
                        ViewMode::List => "list",
                        ViewMode::MillerColumns => "miller",
                        _ => "icon",
                    },
                ),
                (
                    "checked",
                    &m.indices
                        .iter()
                        .filter(|id| m.selection.selected.contains(id))
                        .count()
                        .to_string(),
                ),
                ("total", &m.indices.len().to_string()),
                (
                    "header",
                    if self.s.views.mode == ViewMode::Details {
                        header_state(&m.selection, &m.indices).name()
                    } else {
                        ""
                    },
                ),
                (
                    "focus",
                    &m.selection.focus.map_or(String::new(), |id| id.to_string()),
                ),
                (
                    "anchor",
                    &m.selection
                        .anchor
                        .map_or(String::new(), |id| id.to_string()),
                ),
                ("pane", &self.s.id.0.to_string()),
                ("columns", &self.s.views.miller.column_count().to_string()),
                ("path", &m.root.to_string_lossy()),
                ("listing_generation", &m.listing_generation.to_string()),
            ],
        );
    }

    #[cfg(not(feature = "release"))]
    pub(crate) fn checkbox_point(&mut self, index: Option<usize>) -> Option<[f32; 2]> {
        if !self.s.views.active().checkboxes_enabled() {
            return None;
        }
        if let Some(index) = index {
            // Use the real view rect and hit path, including a scrolled item.
            let m = self.interaction_model_mut();
            let id = *m.indices.get(index)?;
            let focus = m.selection.focus;
            m.selection.focus = Some(id);
            self.s.views.active_mut().selection_changed();
            self.ensure_focus_visible();
            self.interaction_model_mut().selection.focus = focus;
        }
        let view = self.s.views.active();
        let r = if let Some(index) = index {
            view.checkbox_rect(&self.s.model, index)?
        } else {
            view.checkbox_header_rect()?
        };
        Some([(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5])
    }
}
