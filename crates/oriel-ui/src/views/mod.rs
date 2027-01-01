//! View framework (spec 03 §1–§2, §10–§12): every browsing view lays out, hit-tests,
//! scrolls, paints and supplies keyboard geometry for the one shared pane model
//! (`pane::model::FolderModel`: listing, order, selection, type-ahead). Switching
//! views swaps only the `View`; model, selection, focus and anchor stay.
//!
//! Coordinates are physical client pixels (like the M2 Details view); scroll offsets
//! exchanged with history are DIP along the view's scroll axis.
pub mod checkbox;
pub mod details;
pub(crate) mod grouped;
pub mod icon;
pub mod image;
pub mod list;
pub mod marquee;
pub mod miller;
pub mod placeholder;
pub mod scroll;
mod tag_marker;
#[doc(hidden)]
pub mod testing;
pub(crate) mod tree;

use crate::pane::{model::FolderModel, selection::Move};
pub use oriel_core::view_mode::{Metrics, ViewMode};
use oriel_fs::SortColumn;
use oriel_render::{Frame, TextEngine};
use std::ops::Range;

/// What a view position holds: a model item, or List's `..` parent pseudo item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Entry(u32),
    Up,
}
impl Item {
    pub fn entry(self) -> Option<u32> {
        match self {
            Item::Entry(id) => Some(id),
            Item::Up => None,
        }
    }
    /// Key for double-click tracking (never stored in the selection).
    pub fn click_key(self) -> u32 {
        match self {
            Item::Entry(id) => id,
            Item::Up => u32::MAX,
        }
    }
}

/// Outcome of a primary-button press inside the view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PointerDown {
    /// A scrollbar thumb (or the retry link) needs native mouse capture.
    pub capture: bool,
    /// A sortable header was clicked (the pane updates the active sort slot).
    pub sort: Option<SortColumn>,
}

/// Native rename EDIT geometry in physical px; font size remains DIP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenameBox {
    pub rect: [f32; 4],
    pub multiline: bool,
    pub centred: bool,
    pub font: f32,
    pub padding: f32,
}
impl RenameBox {
    pub fn clipped(
        rect: [f32; 4],
        body: [f32; 4],
        font: f32,
        padding: f32,
        multiline: bool,
    ) -> Option<Self> {
        let r = [
            rect[0].max(body[0]),
            rect[1].max(body[1]),
            rect[2].min(body[2]),
            rect[3].min(body[3]),
        ];
        (r[2] > r[0] && r[3] > r[1]).then_some(Self {
            rect: r,
            multiline,
            centred: multiline,
            font,
            padding,
        })
    }
}

/// One browsing view over the shared model. Every method that receives the model
/// first catches up with model changes (generation counters), so callers never
/// have to notify views explicitly.
pub trait View {
    fn group_header_at(&self, _x: f32, _y: f32) -> Option<usize> {
        None
    }
    fn set_checkboxes(&mut self, _enabled: bool) {}
    fn checkboxes_enabled(&self) -> bool {
        false
    }
    /// Item position is in this view's Ctrl+A universe, excluding List's `..`.
    fn checkbox_rect(&self, _model: &FolderModel, _position: usize) -> Option<[f32; 4]> {
        None
    }
    fn checkbox_header_rect(&self) -> Option<[f32; 4]> {
        None
    }
    fn checkbox_hit(&self, model: &FolderModel, x: f32, y: f32) -> Option<checkbox::Hit> {
        if !self.checkboxes_enabled() {
            return None;
        }
        if checkbox::hit(self.checkbox_header_rect(), x, y) {
            return Some(checkbox::Hit::Header);
        }
        if !self.in_body(x, y) {
            return None;
        }
        let id = self.item_at(model, x, y)?.entry()?;
        let position = model.position(id)?;
        checkbox::hit(self.checkbox_rect(model, position), x, y).then_some(checkbox::Hit::Item(id))
    }
    fn checkbox_press(&mut self, model: &mut FolderModel, x: f32, y: f32) -> bool {
        match self.checkbox_hit(model, x, y) {
            Some(checkbox::Hit::Item(id)) => model.selection.checkbox_toggle(&model.indices, id),
            Some(checkbox::Hit::Header) => {
                if model.indices.is_empty() {
                    return true;
                }
                if checkbox::header_state(&model.selection, &model.indices) == checkbox::Header::All
                {
                    model.selection.selected.clear();
                } else {
                    self.select_all(model);
                }
            }
            None => return false,
        }
        model.typeahead.clear();
        model.double_click = Default::default();
        self.selection_changed();
        true
    }
    fn rename_box(&self, _model: &FolderModel, _id: u32) -> Option<RenameBox> {
        None
    }
    fn marquee_enabled(&self) -> bool {
        false
    }
    /// Physical content offset and item geometry for the shared marquee engine.
    fn scroll_offset(&self) -> [f32; 2] {
        [0.0; 2]
    }
    fn cell_rect(&self, _model: &FolderModel, _position: usize) -> Option<[f32; 4]> {
        None
    }
    fn marquee_cells(&self, _model: &FolderModel, _rect: [f32; 4]) -> marquee::Cells {
        Default::default()
    }
    fn content_hit(&self, _model: &FolderModel, _x: f32, _y: f32) -> bool {
        false
    }
    /// Lays out for a client rect (physical px), DPI and density / zoom metrics.
    fn layout(&mut self, model: &FolderModel, rect: [f32; 4], dpi: u32, metrics: Metrics);
    /// Catches up with model changes and re-runs layout for the last rect.
    fn refresh(&mut self, model: &FolderModel);
    /// Search entries are immutable within one corpus; remap cached row keys.
    fn remap_search(&mut self, model: &FolderModel, _remap: &dyn Fn(u32) -> Option<u32>) {
        self.refresh(model);
    }
    /// Item area (physical px); the state panel (empty / loading / error) uses it.
    fn body(&self) -> [f32; 4];
    /// Model positions currently on screen (drives icon requests).
    fn visible_range(&self, model: &FolderModel) -> Range<usize>;
    fn wheel(&mut self, model: &FolderModel, delta: i16, horizontal: bool, lines: u32, now: f64);
    /// A smooth-scroll animation has not reached its target yet.
    fn animating(&self) -> bool;
    fn tick(&mut self, now: f64) -> bool;
    /// Scroll benchmark step along the view's scroll axis (DIP).
    fn bench_scroll(&mut self, model: &FolderModel, step_dip: f32);
    /// Offset along the view's scroll axis in DIP (history entries).
    fn scroll(&self) -> f32;
    fn set_scroll(&mut self, model: &FolderModel, dip: f32);
    /// Unlike `set_scroll`, sorting must also stop horizontal animation and
    /// scrolling in the other Miller columns.
    fn reset_scroll_after_sort(&mut self, model: &FolderModel) {
        self.set_scroll(model, 0.0);
    }
    /// Streaming reordering translates both ends of an ongoing scroll animation.
    fn shift_scroll(&mut self, model: &FolderModel, delta: f32) {
        self.set_scroll(model, self.scroll() + delta);
    }
    fn ensure_focus_visible(&mut self, model: &FolderModel);
    /// Keyboard navigation in this view's geometry; applies the selection rule
    /// (plain / Ctrl / Shift) through the shared model. Returns false if unused.
    fn key_move(
        &mut self,
        model: &mut FolderModel,
        movement: Move,
        ctrl: bool,
        shift: bool,
    ) -> bool;
    /// The item the keyboard focus is on (List may focus `..`).
    fn focused_item(&self, model: &FolderModel) -> Option<Item> {
        model.selection.focus.map(Item::Entry)
    }
    /// Ctrl+A: every real item (never `..`).
    fn select_all(&mut self, model: &mut FolderModel) {
        model.selection.select_all(&model.indices);
        self.ensure_focus_visible(model);
    }
    /// The model's focus / selection moved outside the view (type-ahead, refresh…).
    fn selection_changed(&mut self) {}
    fn in_body(&self, x: f32, y: f32) -> bool;
    fn item_at(&self, model: &FolderModel, x: f32, y: f32) -> Option<Item>;
    /// Click selection (03 §10.1); blank-area clicks clear unless Ctrl.
    fn select_pointer(
        &mut self,
        model: &mut FolderModel,
        x: f32,
        y: f32,
        ctrl: bool,
        shift: bool,
    ) -> Option<Item>;
    /// Hover / thumb drag; returns true when a repaint is needed.
    fn pointer_move(&mut self, model: &mut FolderModel, x: f32, y: f32) -> bool;
    fn pointer_down(&mut self, model: &mut FolderModel, x: f32, y: f32) -> PointerDown;
    fn release(&mut self);
    /// Pointer left the window; returns true when a repaint is needed.
    fn clear_hover(&mut self) -> bool;
    fn prepare(
        &mut self,
        model: &FolderModel,
        engine: &TextEngine,
        date: &dyn Fn(u64) -> String,
        separator: &str,
    ) -> windows::core::Result<()>;
    /// Text layouts created by the last `prepare` (scroll benchmark).
    fn layouts_created(&self) -> usize;
    fn draw(&self, model: &FolderModel, frame: &Frame<'_>, focus: bool, active: bool);
    /// Opaque HC drop backgrounds must precede the row's contrasting text.
    fn draw_with_drop_target(
        &self,
        model: &FolderModel,
        frame: &Frame<'_>,
        focus: bool,
        active: bool,
        _target: Option<(Option<usize>, u32)>,
    ) {
        self.draw(model, frame, focus, active);
    }
}

/// The views of one pane; exactly one is active for the current `ViewMode`.
pub struct Views {
    pub(crate) explicit_group_by: crate::pane::group::GroupBy,
    pub mode: ViewMode,
    pub details: details::Details,
    pub list: list::List,
    pub miller: miller::Miller,
    pub icon: icon::Icon,
    pub placeholder: placeholder::Placeholder,
}
impl Views {
    /// Direct Manipulation translations are physical pixels, like the axes.
    /// Report actual movement. Each view clears hover without releasing a press.
    pub(crate) fn touchpad(
        &mut self,
        model: &FolderModel,
        column: Option<usize>,
        [dx, dy]: [f32; 2],
    ) -> bool {
        let horizontal = dx.abs() > dy.abs();
        let step = if horizontal { dx } else { dy };
        match self.mode {
            ViewMode::Details => self.details.touchpad(model, horizontal, step),
            ViewMode::List => self.list.touchpad(model, step),
            ViewMode::MillerColumns => {
                self.miller
                    .touchpad(model, if horizontal { None } else { column }, step)
            }
            mode if mode.is_icon() => self
                .icon
                .touchpad(model, if horizontal { 0. } else { step }),
            _ => false,
        }
    }

    pub(crate) fn set_checkboxes(&mut self, enabled: bool) {
        self.details.set_checkboxes(enabled);
        self.list.set_checkboxes(enabled);
        self.icon.set_checkboxes(enabled);
        self.miller.set_checkboxes(enabled);
    }
    pub(crate) fn invalidate_text(&mut self) {
        self.details.invalidate_text();
        self.list.invalidate_text();
        self.icon.invalidate_text();
        self.miller.invalidate_text();
    }
    pub fn new(mode: ViewMode, strings: &'static crate::strings::Strings) -> Self {
        Self {
            explicit_group_by: Default::default(),
            mode,
            details: details::Details::new(),
            list: list::List::new(),
            miller: miller::Miller::default(),
            icon: icon::Icon::new(mode),
            placeholder: placeholder::Placeholder::new(strings, mode),
        }
    }
    pub fn active(&self) -> &dyn View {
        match self.mode {
            ViewMode::Details => &self.details,
            ViewMode::MillerColumns => &self.miller,
            ViewMode::List => &self.list,
            m if m.is_icon() => &self.icon,
            _ => &self.placeholder,
        }
    }
    pub fn active_mut(&mut self) -> &mut dyn View {
        match self.mode {
            ViewMode::Details => &mut self.details,
            ViewMode::MillerColumns => &mut self.miller,
            ViewMode::List => &mut self.list,
            m if m.is_icon() => &mut self.icon,
            _ => &mut self.placeholder,
        }
    }
    /// Which sort slot the active view uses (03 §7: Details vs Miller / List).
    pub fn sort_slot(&self) -> crate::pane::model::SortSlot {
        if self.mode == ViewMode::Details {
            crate::pane::model::SortSlot::Details
        } else {
            crate::pane::model::SortSlot::MillerList
        }
    }
    /// Switches the active view (no-op for the current mode). The caller re-sorts
    /// the model for the new slot and calls `layout` + `ensure_focus_visible`.
    pub fn set_mode(&mut self, mode: ViewMode) -> bool {
        if self.mode == mode {
            return false;
        }
        self.mode = mode;
        self.icon.set_mode(mode);
        self.placeholder.set_mode(mode);
        true
    }
}
