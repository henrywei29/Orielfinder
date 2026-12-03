//! New-tab targets share the same capture and hit testing as file operations.
use super::*;
use crate::window::tabs::TabRequest;
use crate::workspace::tabs::new_tab_targets;
use std::path::PathBuf;

impl Pane<'_> {
    pub(crate) fn open_path_tab(&mut self, path: PathBuf) {
        if self
            .s
            .model
            .search_paths
            .as_ref()
            .is_some_and(|paths| paths.contains(&path))
        {
            self.record_search_pick(&path);
        }
        if let Some(location) = oriel_core::location::parse_address(&path.to_string_lossy()) {
            self.w
                .tab_requests
                .push(TabRequest::OpenSpecial(location.into()));
        } else {
            self.w.tab_requests.push(TabRequest::OpenFolder {
                path,
                view: self.s.views.mode,
            });
        }
    }
    pub(crate) fn open_selected_tabs(&mut self, ctx: &PaneContext<'_>) {
        if let Some(target) = self.file_target(ctx) {
            for path in new_tab_targets(target.items.into_iter().map(|i| (i.path, i.is_dir))) {
                self.open_path_tab(path);
            }
        }
    }
    pub(crate) fn middle_target(&self, ctx: &PaneContext<'_>, point: [f32; 2]) -> Option<PathBuf> {
        if self.overlay_modal() || self.w.edit.dialog_open {
            return None;
        }
        if self.s.location == special::Location::Home {
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            return self
                .s
                .home_page
                .hit(point[0] / scale, point[1] / scale)
                .and_then(|i| self.s.home_page.cards.get(i))
                .map(|c| c.path.clone());
        }
        match self.browse_spot(ctx, point) {
            drag::Spot::Item {
                path, is_dir: true, ..
            } => Some(path),
            _ => None,
        }
    }
    #[cfg(not(feature = "release"))]
    pub(crate) fn middle_named(&mut self, name: &str) {
        if self.s.location != special::Location::Folder {
            return;
        }
        let model = self.interaction_model();
        let path = model
            .indices
            .iter()
            .filter_map(|&id| model.entry(id).map(|e| (id, e)))
            .find(|(_, e)| e.is_dir() && e.name_string() == name)
            .and_then(|(id, _)| model.path_of(id));
        if let Some(path) = path {
            self.open_path_tab(path);
        }
    }
}
