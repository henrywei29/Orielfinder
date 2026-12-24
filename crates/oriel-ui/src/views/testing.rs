//! Test support: one view over its own model, with the pane's call sequence
//! (model change → view catch-up), so unit tests exercise model + view together.
use super::{details::Details, icon::Icon, list::List, Metrics, View, ViewMode};
use crate::pane::{model::FolderModel, navigation::ViewState, selection::Move};
use oriel_fs::FolderListing;
use std::{path::Path, sync::Arc};

pub struct Harness<V: View> {
    pub m: FolderModel,
    pub v: V,
    pub metrics: Metrics,
}
impl Harness<Details> {
    pub fn details(strings: &'static crate::strings::Strings) -> Self {
        Self {
            m: FolderModel::new(strings),
            v: Details::new(),
            metrics: Metrics::default(),
        }
    }
    pub fn max_y(&self) -> f32 {
        self.v.max_y()
    }
    pub fn height(&self) -> f32 {
        self.v.height()
    }
}
impl Harness<List> {
    pub fn list(strings: &'static crate::strings::Strings) -> Self {
        Self {
            m: FolderModel::new(strings),
            v: List::new(),
            metrics: Metrics::default(),
        }
    }
}
impl Harness<Icon> {
    pub fn icon(strings: &'static crate::strings::Strings, mode: ViewMode) -> Self {
        Self {
            m: FolderModel::new(strings),
            v: Icon::new(mode),
            metrics: Metrics::default(),
        }
    }
}
impl<V: View> Harness<V> {
    pub fn layout(&mut self, rect: [f32; 4], dpi: u32) {
        let metrics = self.metrics;
        self.v.layout(&self.m, rect, dpi, metrics);
    }
    pub fn set_listing(&mut self, listing: Arc<FolderListing>) {
        self.m.set_listing(listing);
        self.v.refresh(&self.m);
    }
    pub fn refresh_listing(&mut self, listing: Arc<FolderListing>) {
        let root = Path::new("C:\\");
        self.sync_listing(listing, root, root);
    }
    pub fn sync_listing(
        &mut self,
        listing: Arc<FolderListing>,
        old_parent: &Path,
        parent: &Path,
    ) -> crate::pane::state::SyncReport {
        let report = self.m.sync_listing(listing, old_parent, parent);
        self.v.refresh(&self.m);
        report
    }
    pub fn view_state(&self) -> ViewState {
        self.m.view_state(self.v.scroll())
    }
    /// Same sequence as a Back / Forward commit in the pane.
    pub fn restore_view(&mut self, state: &ViewState) {
        let scroll = if self.m.restore_focus(state) {
            state.scroll_y
        } else {
            0.0
        };
        self.v.set_scroll(&self.m, scroll);
    }
    pub fn ensure_focus_visible(&mut self) {
        self.v.ensure_focus_visible(&self.m);
    }
    /// True when the press needs native capture (scrollbar thumb / retry).
    pub fn pointer_down(&mut self, x: f32, y: f32) -> bool {
        self.v.pointer_down(&mut self.m, x, y).capture
    }
    pub fn release(&mut self) {
        self.m.panel.pressed = false;
        self.v.release();
    }
    pub fn key_move(&mut self, movement: Move, ctrl: bool, shift: bool) -> bool {
        self.v.key_move(&mut self.m, movement, ctrl, shift)
    }
    pub fn type_names_changed(&mut self) {
        self.m.type_names_changed();
        self.v.refresh(&self.m);
    }
    pub fn set_show_hidden(&mut self, show: bool) {
        if self.m.set_show_hidden(show) {
            self.v.ensure_focus_visible(&self.m);
        }
    }
    pub fn set_order(&mut self, order: oriel_fs::SortOrder) {
        if self.m.set_order(order) {
            self.v.ensure_focus_visible(&self.m);
        }
    }
    pub fn click(&mut self, id: u32, ctrl: bool, shift: bool) {
        self.m.selection.click(&self.m.indices, id, ctrl, shift);
        self.v.selection_changed();
    }
}
