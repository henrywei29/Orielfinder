//! List view (spec 03 §6): items flow top-to-bottom, then wrap into the next
//! column; only horizontal scrolling. Item width `ListColumnWidth` (250 DIP), item
//! height = density row height, size on the right. A `..` pseudo item (parent)
//! comes first except at drive / share roots; it can take keyboard focus and be
//! highlighted, but it never enters the shared selection, never matches
//! type-ahead and is never handed to commands.
use crate::pane::{model::FolderModel, selection::Move, state::Page};
use crate::views::{
    details::format,
    scroll::{self, Axis, Bar},
    Item, Metrics, PointerDown, View,
};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
use std::{collections::HashMap, ops::Range};

/// Column-major list geometry in physical pixels (pure; unit-tested).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// Items including `..`.
    pub count: usize,
    /// Rows per column (≥ 1).
    pub rows: usize,
    pub item_width: f32,
    pub row_height: f32,
}
impl Geometry {
    pub fn intersected(&self, r: [f32; 4]) -> crate::views::marquee::Cells {
        use crate::views::marquee::{axis_range, Cells};
        let columns = axis_range(r[0], r[2], 0.0, self.item_width, self.columns());
        let rows = axis_range(r[1], r[3], 0.0, self.row_height, self.rows);
        let mut out = Cells::default();
        for col in columns {
            for row in rows.clone() {
                let p = col * self.rows + row;
                if p < self.count {
                    let (x, y) = self.origin(p);
                    out.visit(p, [x, y, x + self.item_width, y + self.row_height], r);
                }
            }
        }
        out
    }
    pub fn new(count: usize, body_height: f32, item_width: f32, row_height: f32) -> Self {
        let rows = if row_height > 0.0 {
            ((body_height / row_height).floor() as usize).max(1)
        } else {
            1
        };
        Self {
            count,
            rows,
            item_width,
            row_height,
        }
    }
    pub fn columns(&self) -> usize {
        self.count.div_ceil(self.rows)
    }
    /// Horizontal content extent.
    pub fn extent(&self) -> f32 {
        self.columns() as f32 * self.item_width
    }
    /// (column, row) of a position.
    pub fn cell(&self, position: usize) -> (usize, usize) {
        (position / self.rows, position % self.rows)
    }
    /// Content-space origin (x, y) of a position.
    pub fn origin(&self, position: usize) -> (f32, f32) {
        let (column, row) = self.cell(position);
        (
            column as f32 * self.item_width,
            row as f32 * self.row_height,
        )
    }
    /// Position under a content-space point; blank area (below the last row,
    /// right of the last column, the empty tail of the last column) is None.
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        if x < 0.0 || y < 0.0 || self.item_width <= 0.0 || self.row_height <= 0.0 {
            return None;
        }
        let column = (x / self.item_width).floor() as usize;
        let row = (y / self.row_height).floor() as usize;
        if row >= self.rows {
            return None;
        }
        let position = column * self.rows + row;
        (position < self.count).then_some(position)
    }
    /// Positions whose column intersects [offset, offset + width).
    pub fn visible(&self, offset: f32, width: f32) -> Range<usize> {
        if self.item_width <= 0.0 || width <= 0.0 || self.count == 0 {
            return 0..0;
        }
        let first = (offset.max(0.0) / self.item_width).floor() as usize;
        let last = ((offset.max(0.0) + width) / self.item_width).ceil() as usize;
        let start = (first * self.rows).min(self.count);
        let end = (last * self.rows).min(self.count);
        start..end.max(start)
    }
    /// Whole columns that fit the viewport (≥ 1), for PageUp / PageDown.
    pub fn page_columns(&self, width: f32) -> usize {
        if self.item_width <= 0.0 {
            return 1;
        }
        ((width / self.item_width).floor() as usize).max(1)
    }
    /// Offset that brings `position`'s column fully into [offset, offset + width).
    pub fn keep_visible(&self, offset: f32, width: f32, position: usize) -> f32 {
        let max = (self.extent() - width).max(0.0);
        if self.count == 0 {
            return 0.0;
        }
        let left = self.cell(position.min(self.count - 1)).0 as f32 * self.item_width;
        let value = if left < offset || width < self.item_width {
            left
        } else if left + self.item_width > offset + width {
            left + self.item_width - width
        } else {
            offset
        };
        value.clamp(0.0, max)
    }
    /// Keyboard target in column-major order (03 §11.5: ↑↓ within the flow, ←→
    /// across columns). Left in the first column and Right in the last column stay;
    /// Right into a shorter last column lands on its last item. Pages move by the
    /// whole columns that fit the viewport.
    pub fn target(
        &self,
        current: Option<usize>,
        movement: Move,
        page_columns: usize,
    ) -> Option<usize> {
        if self.count == 0 {
            return None;
        }
        let last = self.count - 1;
        let page = page_columns.max(1) * self.rows;
        Some(match (movement, current) {
            (Move::Home, _) => 0,
            (Move::End, _) => last,
            (_, None) => 0,
            (Move::Up, Some(i)) => i.saturating_sub(1),
            (Move::Down, Some(i)) => (i + 1).min(last),
            (Move::Left, Some(i)) => {
                if i >= self.rows {
                    i - self.rows
                } else {
                    i
                }
            }
            (Move::Right, Some(i)) => {
                if i + self.rows <= last {
                    i + self.rows
                } else if self.cell(i).0 < self.cell(last).0 {
                    last
                } else {
                    i
                }
            }
            (Move::PageUp, Some(i)) => i.saturating_sub(page),
            (Move::PageDown, Some(i)) => i.saturating_add(page).min(last),
        })
    }
}

struct Cached {
    position: usize,
    name: TextLayout,
    size: Option<TextLayout>,
    size_width: f32,
}
#[derive(Clone, Copy)]
struct Drag {
    grab: f32,
}

/// Inputs of the cached grouped layout: (model revisions, count, rect, dpi, metrics, column width, `..` row).
type LayoutKey = ([u64; 2], usize, [f32; 4], u32, Metrics, f32, bool);

pub struct List {
    grouped: crate::views::grouped::Layout,
    headers: crate::views::grouped::Headers,
    layout_key: Option<LayoutKey>,
    parent: bool,
    checkboxes: crate::views::checkbox::Checkboxes,
    pub x: Axis,
    rect: [f32; 4],
    body: [f32; 4],
    dpi: u32,
    metrics: Metrics,
    /// Item width in DIP (`listColumnWidth`).
    pub column_width: f32,
    pub geometry: Geometry,
    /// `..` is shown (not at drive / share roots).
    pub up: bool,
    /// Keyboard focus is on `..` (the model focus is left untouched).
    pub up_focus: bool,
    hover: Option<usize>,
    pressed: Option<usize>,
    drag: Option<Drag>,
    pub bar: Option<Bar>,
    cache: HashMap<u32, Cached>,
    up_text: Option<TextLayout>,
    chevrons: Option<[TextLayout; 2]>,
    tree_error: Option<(u32, String, Option<TextLayout>)>,
    layouts_created: usize,
    seen: [u64; 2],
    count: usize,
}
impl Default for List {
    fn default() -> Self {
        Self::new()
    }
}
impl List {
    pub(super) fn touchpad(&mut self, model: &FolderModel, step: f32) -> bool {
        self.catch_up(model);
        let before = self.x.position;
        self.x.jump(self.x.position - step, self.max_x());
        if self.x.position == before {
            return false;
        }
        self.hover = None;
        self.clear_tree_error();
        self.update_bar();
        true
    }

    pub fn new() -> Self {
        Self {
            grouped: Default::default(),
            headers: Default::default(),
            layout_key: None,
            parent: false,
            checkboxes: Default::default(),
            x: Axis::default(),
            rect: [0.0; 4],
            body: [0.0; 4],
            dpi: 96,
            metrics: Metrics::default(),
            column_width: 250.0,
            geometry: Geometry::new(0, 0.0, 250.0, 28.0),
            up: false,
            up_focus: false,
            hover: None,
            pressed: None,
            drag: None,
            bar: None,
            cache: HashMap::new(),
            up_text: None,
            chevrons: None,
            tree_error: None,
            layouts_created: 0,
            seen: [0; 2],
            count: 0,
        }
    }
    fn scale(&self) -> f32 {
        self.dpi.max(96) as f32 / 96.0
    }
    fn offset(&self) -> usize {
        usize::from(self.up)
    }
    /// Shows / hides `..` (navigation commit: hidden at drive and share roots).
    pub fn set_up(&mut self, model: &FolderModel, up: bool) {
        if self.parent != up {
            self.parent = up;
            self.up_focus &= up && model.groups.is_empty();
            self.hover = None;
            self.relayout(model);
        }
    }
    /// Item width from settings (DIP); read-only in M3.1.
    pub fn set_column_width(&mut self, dip: f32) {
        let dip = dip.clamp(150., 500.);
        if self.column_width != dip {
            self.column_width = dip;
            self.cache.clear();
        }
    }
    pub fn invalidate_text(&mut self) {
        self.headers.clear();
        self.cache.clear();
        self.up_text = None;
        self.chevrons = None;
        if let Some(error) = &mut self.tree_error {
            error.2 = None;
        }
    }
    pub fn show_tree_error(&mut self, id: u32, message: String) {
        self.tree_error = Some((id, message, None));
    }
    pub fn clear_tree_error(&mut self) -> bool {
        self.tree_error.take().is_some()
    }
    fn catch_up(&mut self, model: &FolderModel) {
        let seen = [model.listing_generation, model.text_generation];
        if seen == self.seen && self.count == model.indices.len() {
            return;
        }
        if seen[0] != self.seen[0] {
            self.x.jump(0.0, 0.0);
            self.hover = None;
            self.drag = None;
            self.up_focus = false;
            self.tree_error = None;
        }
        if seen[1] != self.seen[1] {
            self.invalidate_text();
            self.hover = None;
        }
        self.seen = seen;
        self.count = model.indices.len();
        self.relayout(model);
    }
    fn total(&self, model: &FolderModel) -> usize {
        if model.listing.is_some() && !model.indices.is_empty() {
            model.indices.len() + self.offset()
        } else {
            0
        }
    }
    fn relayout(&mut self, model: &FolderModel) {
        let key = (
            [model.listing_generation, model.text_generation],
            model.indices.len(),
            self.rect,
            self.dpi,
            self.metrics,
            self.column_width,
            self.parent,
        );
        if self.layout_key == Some(key) {
            return;
        }
        self.layout_key = Some(key);
        self.headers.clear();
        self.up = self.parent && model.groups.is_empty();
        self.up_focus &= self.up;
        let scale = self.scale();
        let rect = self.rect;
        let w = (rect[2] - rect[0]).max(0.0);
        let h = (rect[3] - rect[1]).max(0.0);
        let bar = (14.0 * scale).round();
        let row = (self.metrics.row * scale).round();
        let item = (self.column_width * scale).round();
        let total = self.total(model);
        let header = if model.groups.is_empty() {
            0.
        } else {
            22. * scale
        };
        let mut geometry = Geometry::new(total, (h - header).max(0.), item, row);
        let config = |rows| crate::views::grouped::Config {
            flow: crate::views::grouped::Flow::List {
                rows,
                cell: [item, row],
            },
            width: w,
            header,
        };
        self.grouped
            .update(&model.groups, model.text_generation, config(geometry.rows));
        let horizontal = if self.grouped.enabled() {
            self.grouped.extent
        } else {
            geometry.extent()
        } > w;
        if horizontal {
            geometry = Geometry::new(total, (h - bar - header).max(0.0), item, row);
            self.grouped
                .update(&model.groups, model.text_generation, config(geometry.rows));
        }
        if geometry.rows != self.geometry.rows || geometry.item_width != self.geometry.item_width {
            self.hover = None;
        }
        self.geometry = geometry;
        self.body = [
            rect[0],
            rect[1],
            rect[2],
            (rect[3] - if horizontal { bar } else { 0.0 }).max(rect[1]),
        ];
        self.x.clamp(self.max_x());
        self.update_bar();
    }
    pub fn max_x(&self) -> f32 {
        (self.extent() - self.width()).max(0.0)
    }
    fn extent(&self) -> f32 {
        if self.grouped.enabled() {
            self.grouped.extent
        } else {
            self.geometry.extent()
        }
    }
    fn visible(&self) -> Range<usize> {
        if self.grouped.enabled() {
            self.grouped.visible(self.x.position, self.width())
        } else {
            self.geometry.visible(self.x.position, self.width())
        }
    }
    fn width(&self) -> f32 {
        (self.body[2] - self.body[0]).max(0.0)
    }
    fn update_bar(&mut self) {
        self.bar = (self.max_x() > 0.0).then(|| {
            Bar::new(
                [self.body[0], self.body[3], self.body[2], self.rect[3]],
                true,
                self.width(),
                self.extent(),
                self.x.position,
                24.0 * self.dpi as f32 / 96.0,
            )
        });
    }
    /// List position (including `..`) under a client point.
    fn position_at(&self, x: f32, y: f32) -> Option<usize> {
        if !scroll::contains(self.body, x, y) {
            return None;
        }
        let (x, y) = (x - self.body[0] + self.x.position, y - self.body[1]);
        if self.grouped.enabled() {
            self.grouped.hit(x, y)
        } else {
            self.geometry.hit(x, y)
        }
    }
    fn item(&self, model: &FolderModel, position: usize) -> Option<Item> {
        if self.up && position == 0 {
            return Some(Item::Up);
        }
        model
            .indices
            .get(position - self.offset())
            .copied()
            .map(Item::Entry)
    }
    fn focus_list_position(&self, model: &FolderModel) -> Option<usize> {
        if self.up_focus {
            Some(0)
        } else {
            model.focus_position().map(|p| p + self.offset())
        }
    }
    fn keep_visible(&mut self, position: usize) {
        let target = if self.grouped.enabled() {
            self.grouped
                .keep_visible(self.x.position, self.width(), position)
        } else {
            self.geometry
                .keep_visible(self.x.position, self.width(), position)
        };
        self.x.jump(target, self.max_x());
        self.update_bar();
    }
    /// Selects `..` alone (plain) or just moves the focus onto it (Ctrl / Shift).
    fn focus_up(&mut self, model: &mut FolderModel, ctrl: bool, shift: bool) {
        self.up_focus = true;
        if !ctrl && !shift {
            model.selection.selected.clear();
            model.selection.anchor = None;
        }
    }
    fn item_rect(&self, position: usize) -> [f32; 4] {
        let (x, y) = if self.grouped.enabled() {
            let r = self.grouped.cells[position].rect;
            (r[0], r[1])
        } else {
            self.geometry.origin(position)
        };
        let left = (self.body[0] + x - self.x.position).round();
        let top = (self.body[1] + y).round();
        [
            left,
            top,
            left + self.geometry.item_width,
            top + self.geometry.row_height,
        ]
    }
    fn indent(&self, model: &FolderModel, position: usize) -> f32 {
        position.checked_sub(self.offset()).map_or(0.0, |p| {
            f32::from(model.depth(p)) * crate::pane::tree::INDENT
        })
    }
    /// Folder expand button in client pixels, including the column and tree indent.
    pub fn tree_button_at(&self, model: &FolderModel, x: f32, y: f32) -> Option<u32> {
        if !model.tree_enabled() || model.panel.page(model.display_count()) != Page::Rows {
            return None;
        }
        let position = self.position_at(x, y)?;
        let Item::Entry(id) = self.item(model, position)? else {
            return None;
        };
        if !model.entry(id)?.is_dir() {
            return None;
        }
        let left = self.item_rect(position)[0]
            + (self.checkboxes.inset(self.metrics) + 4.0 + self.indent(model, position))
                * self.scale();
        (x >= left && x < left + 20.0 * self.scale()).then_some(id)
    }
}

impl View for List {
    fn group_header_at(&self, x: f32, y: f32) -> Option<usize> {
        self.in_body(x, y)
            .then(|| {
                self.grouped
                    .header_at(x - self.body[0] + self.x.position, y - self.body[1])
            })
            .flatten()
    }
    fn set_checkboxes(&mut self, enabled: bool) {
        if self.checkboxes.set(enabled) {
            self.invalidate_text();
            self.release();
        }
    }
    fn checkboxes_enabled(&self) -> bool {
        self.checkboxes.enabled
    }
    fn checkbox_rect(&self, m: &FolderModel, p: usize) -> Option<[f32; 4]> {
        if p >= m.indices.len() {
            return None;
        }
        self.checkboxes.rect(
            self.item_rect(p + self.offset()),
            self.scale(),
            self.metrics,
            false,
        )
    }
    fn rename_box(&self, model: &FolderModel, id: u32) -> Option<crate::views::RenameBox> {
        let p = model.position(id)? + self.offset();
        let mut r = self.item_rect(p);
        let s = self.scale();
        r[0] +=
            (self.checkboxes.inset(self.metrics) + 4.0 + self.indent(model, p) + 20.0 + 30.0) * s;
        r[2] -= 4.0 * s;
        crate::views::RenameBox::clipped(r, self.body, self.metrics.item_font, 4.0 * s, false)
    }
    fn marquee_enabled(&self) -> bool {
        true
    }
    fn scroll_offset(&self) -> [f32; 2] {
        [self.x.position, 0.0]
    }
    fn cell_rect(&self, m: &FolderModel, p: usize) -> Option<[f32; 4]> {
        (p < m.indices.len()).then(|| {
            let (x, y) = if self.grouped.enabled() {
                let r = self.grouped.cells[p].rect;
                (r[0], r[1])
            } else {
                self.geometry.origin(p + self.offset())
            };
            [
                x,
                y,
                x + self.geometry.item_width,
                y + self.geometry.row_height,
            ]
        })
    }
    fn marquee_cells(&self, _m: &FolderModel, r: [f32; 4]) -> crate::views::marquee::Cells {
        if self.grouped.enabled() {
            return self.grouped.intersected(r);
        }
        let mut out = self.geometry.intersected(r);
        let offset = self.offset();
        out.positions = out
            .positions
            .into_iter()
            .filter_map(|p| p.checked_sub(offset))
            .collect();
        out
    }
    fn content_hit(&self, m: &FolderModel, x: f32, y: f32) -> bool {
        let Some(p) = self.position_at(x, y) else {
            return false;
        };
        let Some(Item::Entry(id)) = self.item(m, p) else {
            return true;
        };
        let s = self.scale();
        let r = self.item_rect(p);
        let left = r[0] + (self.checkboxes.inset(self.metrics) + 24.0 + self.indent(m, p)) * s;
        let px = crate::views::image::small_icon_dip(self.metrics) * s;
        let ix = (left + (30.0 * s - px) * 0.5).round();
        let iy = (r[1] + (self.geometry.row_height - px) * 0.5).round();
        if scroll::contains([ix, iy, ix + px, iy + px], x, y) {
            return true;
        }
        let Some(c) = self.cache.get(&id) else {
            return false;
        };
        let mut text =
            crate::views::marquee::translated(c.name.bounds(), [left + 34.0 * s, r[1]], s);
        text[2] = text[2].min(
            r[2] - 4.0 * s
                - if c.size.is_some() {
                    (c.size_width + 8.0) * s
                } else {
                    0.0
                },
        );
        scroll::contains(text, x, y)
    }
    fn layout(&mut self, model: &FolderModel, rect: [f32; 4], dpi: u32, metrics: Metrics) {
        if self.dpi != dpi || self.metrics != metrics {
            self.invalidate_text();
        }
        if self.rect != rect {
            if let Some(error) = &mut self.tree_error {
                error.2 = None;
            }
        }
        self.rect = rect;
        self.dpi = dpi;
        self.metrics = metrics;
        self.catch_up(model);
        self.relayout(model);
    }
    fn refresh(&mut self, model: &FolderModel) {
        self.catch_up(model);
        self.relayout(model);
    }
    fn remap_search(&mut self, model: &FolderModel, remap: &dyn Fn(u32) -> Option<u32>) {
        if self.seen[1] + 1 == model.text_generation {
            self.cache = std::mem::take(&mut self.cache)
                .into_iter()
                .filter_map(|(id, mut row)| {
                    let next = remap(id)?;
                    row.position = model.position(next)?;
                    Some((next, row))
                })
                .collect();
            self.hover = None;
            self.seen[1] = model.text_generation;
        }
        self.refresh(model);
    }
    fn body(&self) -> [f32; 4] {
        self.body
    }
    fn visible_range(&self, model: &FolderModel) -> Range<usize> {
        let range = self.visible();
        let offset = self.offset();
        let n = model.indices.len();
        range.start.saturating_sub(offset).min(n)..range.end.saturating_sub(offset).min(n)
    }
    fn wheel(&mut self, model: &FolderModel, delta: i16, _horizontal: bool, lines: u32, now: f64) {
        self.catch_up(model);
        self.clear_tree_error();
        // Vertical and horizontal wheels both scroll the only (horizontal) axis;
        // three wheel lines move one column.
        let step = self.geometry.item_width / 3.0;
        let target = scroll::wheel_target(
            self.x.target,
            delta,
            lines,
            step,
            self.width(),
            self.max_x(),
        );
        self.x.wheel(target, delta, now, self.max_x());
        self.update_bar();
    }
    fn animating(&self) -> bool {
        self.x.position != self.x.target
    }
    fn tick(&mut self, now: f64) -> bool {
        let active = self.x.tick(now);
        self.update_bar();
        active
    }
    fn bench_scroll(&mut self, model: &FolderModel, step_dip: f32) {
        self.catch_up(model);
        let max = self.max_x();
        self.x.jump(self.x.position + step_dip * self.scale(), max);
        self.update_bar();
    }
    fn scroll(&self) -> f32 {
        self.x.position / self.scale()
    }
    fn set_scroll(&mut self, model: &FolderModel, dip: f32) {
        self.catch_up(model);
        self.x.jump(dip * self.scale(), self.max_x());
        self.update_bar();
    }
    fn shift_scroll(&mut self, model: &FolderModel, delta: f32) {
        self.catch_up(model);
        self.x.shift(delta * self.scale(), self.max_x());
        self.update_bar();
    }
    fn ensure_focus_visible(&mut self, model: &FolderModel) {
        self.catch_up(model);
        if let Some(position) = self.focus_list_position(model) {
            self.keep_visible(position);
        }
    }
    fn key_move(
        &mut self,
        model: &mut FolderModel,
        movement: Move,
        ctrl: bool,
        shift: bool,
    ) -> bool {
        self.catch_up(model);
        let total = self.total(model);
        if total == 0 {
            model.selection = Default::default();
            return true;
        }
        let current = self.focus_list_position(model);
        let page = self.geometry.page_columns(self.width());
        let target = if self.grouped.enabled() {
            self.grouped.target(current, movement, self.width())
        } else {
            self.geometry.target(current, movement, page)
        };
        let Some(target) = target else {
            return true;
        };
        model.typeahead.clear();
        if self.up && target == 0 {
            self.focus_up(model, ctrl, shift);
        } else {
            self.up_focus = false;
            model
                .selection
                .move_to(&model.indices, target - self.offset(), ctrl, shift);
        }
        self.keep_visible(target);
        true
    }
    fn focused_item(&self, model: &FolderModel) -> Option<Item> {
        if self.up_focus {
            Some(Item::Up)
        } else {
            model.selection.focus.map(Item::Entry)
        }
    }
    fn select_all(&mut self, model: &mut FolderModel) {
        self.up_focus = false;
        model.selection.select_all(&model.indices);
        self.ensure_focus_visible(model);
    }
    fn selection_changed(&mut self) {
        self.up_focus = false;
    }
    fn in_body(&self, x: f32, y: f32) -> bool {
        scroll::contains(self.body, x, y)
    }
    fn item_at(&self, model: &FolderModel, x: f32, y: f32) -> Option<Item> {
        self.position_at(x, y).and_then(|p| self.item(model, p))
    }
    fn select_pointer(
        &mut self,
        model: &mut FolderModel,
        x: f32,
        y: f32,
        ctrl: bool,
        shift: bool,
    ) -> Option<Item> {
        self.catch_up(model);
        model.typeahead.clear();
        let item = self.item_at(model, x, y);
        match item {
            Some(Item::Up) => self.focus_up(model, ctrl, shift),
            Some(Item::Entry(id)) => {
                self.up_focus = false;
                model.selection.click(&model.indices, id, ctrl, shift);
            }
            None if self.in_body(x, y) => model.selection.empty_click(ctrl),
            None => {}
        }
        item
    }
    fn pointer_move(&mut self, model: &mut FolderModel, x: f32, y: f32) -> bool {
        self.catch_up(model);
        let scale = self.scale();
        let hover = model.panel.hit_retry(x / scale, y / scale);
        let changed = std::mem::replace(&mut model.panel.hovered, hover) != hover;
        if model.panel.page(model.display_count()) != Page::Rows {
            return changed;
        }
        if let (Some(drag), Some(bar)) = (self.drag, self.bar) {
            let max = self.max_x();
            let target = bar.drag_offset(x, drag.grab, max);
            self.x.jump(target, max);
            self.update_bar();
            return true;
        }
        let hover = self.position_at(x, y);
        std::mem::replace(&mut self.hover, hover) != hover
    }
    fn pointer_down(&mut self, model: &mut FolderModel, x: f32, y: f32) -> PointerDown {
        self.catch_up(model);
        self.pressed = self.position_at(x, y);
        let scale = self.scale();
        if model.panel.page(model.display_count()) != Page::Rows {
            model.panel.pressed = model.panel.hit_retry(x / scale, y / scale);
            return PointerDown {
                capture: model.panel.pressed,
                sort: None,
            };
        }
        if let Some(bar) = self.bar.filter(|b| scroll::contains(b.track, x, y)) {
            if scroll::contains(bar.thumb, x, y) {
                self.drag = Some(Drag {
                    grab: x - bar.thumb[0],
                });
                return PointerDown {
                    capture: true,
                    sort: None,
                };
            }
            let direction = if x < bar.thumb[0] { -1.0 } else { 1.0 };
            let max = self.max_x();
            self.x.jump(self.x.position + direction * self.width(), max);
            self.update_bar();
        }
        PointerDown::default()
    }
    fn release(&mut self) {
        self.pressed = None;
        self.drag = None;
    }
    fn clear_hover(&mut self) -> bool {
        self.hover.take().is_some() | self.pressed.take().is_some()
    }
    fn prepare(
        &mut self,
        model: &FolderModel,
        engine: &TextEngine,
        _date: &dyn Fn(u64) -> String,
        separator: &str,
    ) -> windows::core::Result<()> {
        self.catch_up(model);
        self.layouts_created = 0;
        self.layouts_created += self.headers.prepare(
            &self.grouped,
            model,
            engine,
            self.x.position,
            self.width(),
            self.scale(),
        )?;
        self.layouts_created += self.checkboxes.prepare(engine, self.metrics, self.dpi)?;
        let scale = self.scale();
        let row = self.geometry.row_height / scale;
        let zoomed = self.metrics.zoom != 0.0;
        let name_size = zoomed.then_some(self.metrics.item_font);
        let size_size = zoomed.then_some(self.metrics.secondary_font);
        if self.chevrons.is_none() && model.tree_enabled() {
            let glyph =
                |c: u16| engine.layout_sized(&[c], 20.0, row, TextStyle::Icon, false, Some(9.0));
            self.chevrons = Some([glyph(0xE76C)?, glyph(0xE70D)?]);
            self.layouts_created += 2;
        }
        if let Some((_, message, layout @ None)) = &mut self.tree_error {
            let text: Vec<u16> = message.encode_utf16().collect();
            let width = ((self.body[2] - self.body[0]) / scale - 16.0).clamp(1.0, 340.0);
            *layout = Some(engine.layout_wrapped(&text, width, 80.0, 12.0, 4, false)?);
            self.layouts_created += 1;
        }
        // Item template (DIP): padding 4 | tree 20 | icon 30 | name (padding 4) … size (≥ 40) | padding 4.
        let inner = self.column_width - 8.0;
        let name_left = self.checkboxes.inset(self.metrics) + 20.0 + 30.0 + 4.0;
        if self.up && self.up_text.is_none() {
            let text: Vec<u16> = "..".encode_utf16().collect();
            self.up_text = Some(engine.layout_sized(
                &text,
                (inner - name_left).max(1.0),
                row,
                TextStyle::Name,
                false,
                name_size,
            )?);
            self.layouts_created += 1;
        }
        let range = self.visible_range(model);
        let keep = range.start.saturating_sub(400)..range.end.saturating_add(400);
        self.cache.retain(|_, c| keep.contains(&c.position));
        if model.listing.is_none() {
            return Ok(());
        }
        let show_extensions = model.show_file_extensions();
        for position in range {
            let id = model.indices[position];
            if self.cache.contains_key(&id) {
                continue;
            }
            let Some(entry) = model.entry(id) else {
                continue;
            };
            let name_left =
                name_left + f32::from(model.depth(position)) * crate::pane::tree::INDENT;
            let (size, size_width) = if entry.is_dir() {
                (None, 0.0)
            } else {
                let text: Vec<u16> = format::size(entry.size, false, separator)
                    .encode_utf16()
                    .collect();
                let layout = engine.layout_sized(
                    &text,
                    ((inner - name_left) * 0.5).max(1.0),
                    row,
                    TextStyle::Secondary,
                    // Leading alignment: the draw rect is right-aligned by the
                    // measured width, so the text ends exactly at the item edge.
                    false,
                    size_size,
                )?;
                self.layouts_created += 1;
                let width = layout.width().max(40.0);
                (Some(layout), width)
            };
            let name_width = (inner
                - name_left
                - 4.0
                - if size.is_some() {
                    size_width + 8.0
                } else {
                    0.0
                })
            .max(1.0);
            let name = engine.layout_sized(
                entry.display_name(show_extensions),
                name_width,
                row,
                TextStyle::Name,
                false,
                name_size,
            )?;
            self.layouts_created += 1;
            self.cache.insert(
                id,
                Cached {
                    position,
                    name,
                    size,
                    size_width,
                },
            );
        }
        Ok(())
    }
    fn layouts_created(&self) -> usize {
        self.layouts_created
    }
    fn draw(&self, model: &FolderModel, frame: &Frame<'_>, focus: bool, _active: bool) {
        self.draw_with_drop_target(model, frame, focus, _active, None);
    }
    fn draw_with_drop_target(
        &self,
        model: &FolderModel,
        frame: &Frame<'_>,
        focus: bool,
        _active: bool,
        target: Option<(Option<usize>, u32)>,
    ) {
        let palette = crate::theme::palette();
        let scale = self.scale();
        let dip = |r: [f32; 4]| r.map(|v| v / scale);
        let rows = model.panel.page(model.display_count()) == Page::Rows;
        let zebra = crate::theme::zebra_enabled();
        frame.fill(dip(self.rect), palette.content.rgb);
        frame.clip(dip(self.body));
        if model.listing.is_some() && rows {
            self.headers
                .draw(&self.grouped, frame, self.body, self.x.position, scale);
            let range = self.visible();
            let offset = self.offset();
            for position in range {
                let item = if self.up && position == 0 {
                    Item::Up
                } else {
                    Item::Entry(model.indices[position - offset])
                };
                let r = self.item_rect(position);
                let selected = match item {
                    Item::Up => self.up_focus && model.selection.selected.is_empty(),
                    Item::Entry(id) => {
                        model.selection.selected.contains(&id)
                            || palette.is_high_contrast && target.is_some_and(|(_, row)| row == id)
                    }
                };
                let base = if zebra && position % 2 == 1 {
                    palette.zebra.rgb
                } else {
                    palette.content.rgb
                };
                let bg = crate::pane::selection::row_background_pressed_with(
                    &palette,
                    base,
                    self.hover == Some(position),
                    selected,
                    self.pressed == Some(position),
                );
                crate::pane::selection::draw_row(frame, dip(r), base, bg, palette.content.rgb);
                let left = r[0] / scale
                    + self.checkboxes.inset(self.metrics)
                    + 4.0
                    + self.indent(model, position);
                let right = r[2] / scale - 4.0;
                let (top, bottom) = (r[1] / scale, r[3] / scale);
                let icon_cell = left + 20.0;
                let icon = match item {
                    Item::Up => model.icons.folder_icon(),
                    Item::Entry(id) => model.entry(id).and_then(|e| model.icons.icon(id, e)),
                };
                let opacity = match item {
                    Item::Up => 1.0,
                    Item::Entry(id) => model.entry(id).map_or(1.0, |e| model.opacity_of(id, e)),
                };
                let row_ink = crate::pane::selection::row_text_with(
                    &palette,
                    matches!(item, Item::Entry(id) if model.selection.selected.contains(&id)),
                    self.hover == Some(position),
                );
                frame.clip(dip(r));
                if let Some(id) = item.entry() {
                    if let Some(r) = self.checkboxes.rect(dip(r), 1., self.metrics, false) {
                        self.checkboxes.draw(
                            frame,
                            r,
                            if model.selection.selected.contains(&id) {
                                crate::views::checkbox::Header::All
                            } else {
                                crate::views::checkbox::Header::None
                            },
                            crate::controls::Visual {
                                hover: self.hover == Some(position),
                                pressed: self.pressed == Some(position),
                                focused: focus
                                    && !self.up_focus
                                    && model.selection.focus == Some(id),
                            },
                            true,
                        );
                    }
                }
                if let (Some(id), Some(glyphs)) = (item.entry(), &self.chevrons) {
                    if model.tree_enabled() && model.entry(id).is_some_and(|e| e.is_dir()) {
                        frame.text_layout(
                            &glyphs[usize::from(model.is_expanded(id))],
                            [left + 5.0, top, left + 20.0, bottom],
                            if palette.is_high_contrast {
                                row_ink
                            } else {
                                palette.text_secondary.rgb
                            },
                            1.0,
                        );
                    }
                }
                {
                    let px = crate::views::image::small_icon_dip(self.metrics) * scale;
                    let x = ((icon_cell * scale) + (30.0 * scale - px) * 0.5).round();
                    let y = (r[1] + (self.geometry.row_height - px) * 0.5).round();
                    if let Some(id) = item.entry() {
                        crate::views::image::draw_entry_icon(
                            frame,
                            dip([x, y, x + px, y + px]),
                            crate::views::image::Fit::Fill,
                            model,
                            id,
                            (model.is_expanded(id), row_ink, opacity),
                        );
                    } else if !crate::window::appearance_assets::file_icon(
                        frame,
                        &[],
                        true,
                        false,
                        dip([x, y, x + px, y + px]),
                        row_ink,
                        opacity,
                    ) {
                        crate::views::image::draw_thumb_or_icon(
                            frame,
                            dip([x, y, x + px, y + px]),
                            crate::views::image::Fit::Fill,
                            None,
                            icon,
                            model.icons.generic_icon(
                                matches!(item, Item::Up)
                                    || item
                                        .entry()
                                        .and_then(|id| model.entry(id))
                                        .is_some_and(|e| e.is_dir()),
                            ),
                            opacity,
                        );
                    }
                    crate::views::image::draw_badges(
                        frame,
                        dip(r),
                        dip([x, y, x + px, y + px]),
                        item.entry().and_then(|id| model.cloud_state(id)),
                        item.entry().and_then(|id| model.git_state(id)),
                        opacity,
                    );
                }
                let name_left = icon_cell + 30.0 + 4.0;
                match item {
                    Item::Up => {
                        if let Some(text) = &self.up_text {
                            frame.text_layout(text, [name_left, top, right, bottom], row_ink, 1.0);
                        }
                    }
                    Item::Entry(id) => {
                        if let Some(cached) = self.cache.get(&id) {
                            let name_right = if cached.size.is_some() {
                                right - cached.size_width - 8.0
                            } else {
                                right
                            };
                            frame.text_layout(
                                &cached.name,
                                [name_left, top, name_right.max(name_left), bottom],
                                row_ink,
                                opacity,
                            );
                            if let Some(size) = &cached.size {
                                frame.text_layout(
                                    size,
                                    [right - cached.size_width, top, right, bottom],
                                    if palette.is_high_contrast {
                                        row_ink
                                    } else {
                                        palette.text_tertiary.rgb
                                    },
                                    opacity,
                                );
                            }
                        }
                    }
                }
                frame.unclip();
                let focused = match item {
                    Item::Up => self.up_focus,
                    Item::Entry(id) => !self.up_focus && model.selection.focus == Some(id),
                };
                if focus && focused {
                    crate::pane::selection::draw_focus_with(
                        &palette,
                        frame,
                        crate::pane::selection::row_rect(dip(r)),
                    );
                }
                if let Some(id) = item.entry() {
                    super::tag_marker::draw(frame, dip(r), model, id);
                }
            }
        }
        model.panel.draw(frame, focus);
        if let Some((id, _, Some(text))) = &self.tree_error {
            if let Some(position) = model.position(*id) {
                let p = position + self.offset();
                let r = self.item_rect(p);
                let left = r[0] / scale + 4.0 + self.indent(model, p);
                let origin = crate::views::tree::error_origin(
                    [left, r[3] / scale],
                    [text.width().max(1.0) + 16.0, text.height() + 12.0],
                    dip(self.body),
                );
                crate::views::tree::draw_error(frame, text, origin[0], origin[1]);
            }
        }
        frame.unclip();
        if let Some(bar) = self.bar.as_ref().filter(|_| rows) {
            frame.fill(dip(bar.track), palette.bg_layer2.rgb);
            frame.fill(dip(bar.thumb), palette.scrollbar_thumb.rgb);
        }
        if focus && model.selection.focus.is_none() && !self.up_focus {
            let mut r = dip(self.rect);
            r[0] += 2.0;
            r[1] += 2.0;
            r[2] -= 2.0;
            r[3] -= 2.0;
            frame.rounded_outline(r, crate::theme::metrics::ROW_RADIUS, 1., palette.accent.rgb);
        }
    }
}
