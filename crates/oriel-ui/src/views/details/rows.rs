use super::{
    columns::Columns,
    format,
    scroll::{self, Axis, Bar},
};
use crate::pane::{model::FolderModel, selection::Move, state::Page};
use crate::views::{Item, Metrics, PointerDown, View};
use oriel_fs::{SortColumn, SortDirection};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
use std::collections::HashMap;

struct CachedRow {
    position: usize,
    cells: [Option<TextLayout>; 4],
}
#[derive(Clone, Copy)]
struct Drag {
    horizontal: bool,
    grab: f32,
}
const SORT_COLUMNS: [SortColumn; 4] = [
    SortColumn::Name,
    SortColumn::Modified,
    SortColumn::Type,
    SortColumn::Size,
];

/// Details view (03 §5): sortable header + one row per item, both scroll axes.
pub struct Details {
    pub x: Axis,
    pub y: Axis,
    pub rect: [f32; 4],
    pub columns: Columns,
    body: [f32; 4],
    dpi: u32,
    metrics: Metrics,
    cache: HashMap<u32, CachedRow>,
    headers: Vec<TextLayout>,
    message_layout: Option<TextLayout>,
    pub hover: Option<u32>,
    drag: Option<Drag>,
    pub bars: Vec<Bar>,
    pub layouts_created: usize,
    seen: [u64; 3],
    count: usize,
}
impl Default for Details {
    fn default() -> Self {
        Self::new()
    }
}
impl Details {
    pub fn new() -> Self {
        Self {
            x: Axis::default(),
            y: Axis::default(),
            rect: [0.0; 4],
            body: [0.0; 4],
            columns: Columns::new(0.0, 96, [200.0, 150.0, 100.0]),
            dpi: 96,
            metrics: Metrics::default(),
            cache: HashMap::new(),
            headers: Vec::new(),
            message_layout: None,
            hover: None,
            drag: None,
            bars: Vec::new(),
            layouts_created: 0,
            seen: [0; 3],
            count: 0,
        }
    }
    /// Drops cached text (DPI, column width, data, sort or format changed).
    pub fn invalidate_text(&mut self) {
        self.cache.clear();
        self.headers.clear();
        self.message_layout = None;
    }
    /// Applies model changes: new folder → reset scroll / hover; text → drop cache.
    /// Returns true when layout must be recomputed.
    fn catch_up(&mut self, model: &FolderModel) -> bool {
        let seen = [
            model.listing_generation,
            model.text_generation,
            model.types_generation,
        ];
        if seen == self.seen && self.count == model.indices.len() {
            return false;
        }
        if seen[0] != self.seen[0] {
            self.x.jump(0.0, 0.0);
            self.y.jump(0.0, 0.0);
            self.hover = None;
            self.drag = None;
        }
        if seen[1] != self.seen[1] {
            self.invalidate_text();
            self.hover = None;
        } else if seen[2] != self.seen[2] {
            for row in self.cache.values_mut() {
                row.cells[2] = None;
            }
        }
        self.seen = seen;
        self.count = model.indices.len();
        true
    }
    fn sync(&mut self, model: &FolderModel) {
        if self.catch_up(model) {
            self.relayout(model.indices.len());
        }
    }
    fn relayout(&mut self, count: usize) {
        let rect = self.rect;
        let dpi = self.dpi;
        let scale = dpi.max(96) as f32 / 96.0;
        let w = (rect[2] - rect[0]).max(0.0);
        let h = (rect[3] - rect[1]).max(0.0);
        let bar = (14.0 * scale).round();
        let row = (self.metrics.row * scale).round();
        let content = count as f32 * row;
        let mut vertical = false;
        let mut horizontal = false;
        // Monotone fixed point: one scrollbar may require the other.
        for _ in 0..3 {
            let width = (w - if vertical { bar } else { 0.0 }).max(0.0);
            horizontal |= Columns::with_row(width, dpi, [200.0, 150.0, 100.0], self.metrics.row)
                .total
                > width;
            let height = (h - row - if horizontal { bar } else { 0.0 }).max(0.0);
            vertical |= content > height;
        }
        let width = (w - if vertical { bar } else { 0.0 }).max(0.0);
        let columns = Columns::with_row(width, dpi, [200.0, 150.0, 100.0], self.metrics.row);
        if self.columns.widths != columns.widths || self.columns.row_height != columns.row_height {
            self.invalidate_text();
        }
        self.columns = columns;
        self.body = [
            rect[0],
            (rect[1] + row).min(rect[3]),
            rect[0] + width,
            (rect[3] - if horizontal { bar } else { 0.0 }).max((rect[1] + row).min(rect[3])),
        ];
        self.x.clamp(self.max_x());
        self.y.clamp(self.max_y_for(count));
        self.update_bars(count);
    }
    pub fn max_x(&self) -> f32 {
        (self.columns.total - self.width()).max(0.0)
    }
    fn max_y_for(&self, count: usize) -> f32 {
        (count as f32 * self.columns.row_height - self.height()).max(0.0)
    }
    pub fn max_y(&self) -> f32 {
        self.max_y_for(self.count)
    }
    fn width(&self) -> f32 {
        (self.body[2] - self.body[0]).max(0.0)
    }
    pub fn height(&self) -> f32 {
        (self.body[3] - self.body[1]).max(0.0)
    }
    fn update_bars(&mut self, count: usize) {
        self.bars.clear();
        let minimum = 24.0 * self.dpi as f32 / 96.0;
        if self.max_y_for(count) > 0.0 {
            self.bars.push(Bar::new(
                [self.body[2], self.body[1], self.rect[2], self.body[3]],
                false,
                self.height(),
                count as f32 * self.columns.row_height,
                self.y.position,
                minimum,
            ));
        }
        if self.max_x() > 0.0 {
            self.bars.push(Bar::new(
                [self.body[0], self.body[3], self.body[2], self.rect[3]],
                true,
                self.width(),
                self.columns.total,
                self.x.position,
                minimum,
            ));
        }
    }
    fn row_index(&self, y: f32) -> usize {
        ((y - self.body[1] + self.y.position) / self.columns.row_height).floor() as usize
    }
    pub fn row_at(&self, model: &FolderModel, x: f32, y: f32) -> Option<u32> {
        if !self.in_body(x, y) {
            return None;
        }
        model.indices.get(self.row_index(y)).copied()
    }
    pub fn horizontal_key(&mut self, right: bool) {
        let max = self.max_x();
        self.x.jump(
            self.x.position
                + if right {
                    self.columns.row_height
                } else {
                    -self.columns.row_height
                },
            max,
        );
        self.update_bars(self.count);
    }
}

impl View for Details {
    fn marquee_enabled(&self) -> bool {
        true
    }
    fn scroll_offset(&self) -> [f32; 2] {
        [self.x.position, self.y.position]
    }
    fn cell_rect(&self, m: &FolderModel, p: usize) -> Option<[f32; 4]> {
        (p < m.indices.len()).then(|| {
            let top = p as f32 * self.columns.row_height;
            [0.0, top, self.columns.total, top + self.columns.row_height]
        })
    }
    fn marquee_cells(&self, m: &FolderModel, r: [f32; 4]) -> crate::views::marquee::Cells {
        use crate::views::marquee::{axis_range, Cells};
        let mut out = Cells::default();
        if r[2] <= 0.0 || r[0] >= self.columns.total {
            return out;
        }
        for p in axis_range(r[1], r[3], 0.0, self.columns.row_height, m.indices.len()) {
            if let Some(cell) = self.cell_rect(m, p) {
                out.visit(p, cell, r);
            }
        }
        out
    }
    fn content_hit(&self, m: &FolderModel, x: f32, y: f32) -> bool {
        let Some(id) = self.row_at(m, x, y) else {
            return false;
        };
        let s = self.dpi as f32 / 96.0;
        let p = self.row_index(y);
        let top = self.body[1] + p as f32 * self.columns.row_height - self.y.position;
        let left = self.rect[0] + self.columns.starts[0] - self.x.position;
        let px = crate::views::image::small_icon_dip(self.metrics) * s;
        let iy = (top + (self.columns.row_height - px) * 0.5).round();
        if scroll::contains([left + 8.0 * s, iy, left + 8.0 * s + px, iy + px], x, y) {
            return true;
        }
        let Some(text) = self.cache.get(&id).and_then(|c| c.cells[0].as_ref()) else {
            return false;
        };
        let mut r = crate::views::marquee::translated(text.bounds(), [left + 32.0 * s, top], s);
        r[2] = r[2].min(left + self.columns.widths[0] - 6.0 * s);
        scroll::contains(r, x, y)
    }
    fn layout(&mut self, model: &FolderModel, rect: [f32; 4], dpi: u32, metrics: Metrics) {
        if self.dpi != dpi || self.metrics != metrics {
            self.invalidate_text();
        }
        self.rect = rect;
        self.dpi = dpi;
        self.metrics = metrics;
        self.catch_up(model);
        self.relayout(model.indices.len());
    }
    fn refresh(&mut self, model: &FolderModel) {
        self.catch_up(model);
        self.relayout(model.indices.len());
    }
    fn body(&self) -> [f32; 4] {
        self.body
    }
    fn visible_range(&self, model: &FolderModel) -> std::ops::Range<usize> {
        scroll::visible_range(
            self.y.position,
            self.height(),
            self.columns.row_height,
            model.indices.len(),
        )
    }
    fn wheel(&mut self, model: &FolderModel, delta: i16, horizontal: bool, lines: u32, now: f64) {
        self.sync(model);
        let (page, max) = if horizontal {
            (self.width(), self.max_x())
        } else {
            (self.height(), self.max_y())
        };
        let row = self.columns.row_height;
        let axis = if horizontal { &mut self.x } else { &mut self.y };
        let target = scroll::wheel_target(axis.target, delta, lines, row, page, max);
        axis.retarget(target, now);
    }
    fn animating(&self) -> bool {
        self.x.position != self.x.target || self.y.position != self.y.target
    }
    fn tick(&mut self, now: f64) -> bool {
        let active = self.x.tick(now) | self.y.tick(now);
        self.update_bars(self.count);
        active
    }
    fn bench_scroll(&mut self, model: &FolderModel, step_dip: f32) {
        self.sync(model);
        let max = self.max_y();
        self.y
            .jump(self.y.position + step_dip * self.dpi as f32 / 96.0, max);
        self.update_bars(self.count);
    }
    fn scroll(&self) -> f32 {
        self.y.position * 96.0 / self.dpi.max(96) as f32
    }
    fn set_scroll(&mut self, model: &FolderModel, dip: f32) {
        self.sync(model);
        self.y
            .jump(dip * self.dpi.max(96) as f32 / 96.0, self.max_y());
        self.update_bars(self.count);
    }
    fn ensure_focus_visible(&mut self, model: &FolderModel) {
        self.sync(model);
        if let Some(index) = model.focus_position() {
            let target = scroll::keep_visible(
                self.y.position,
                self.height(),
                self.columns.row_height,
                index,
                model.indices.len(),
            );
            self.y.jump(target, self.max_y());
            self.update_bars(self.count);
        }
    }
    fn key_move(
        &mut self,
        model: &mut FolderModel,
        movement: Move,
        ctrl: bool,
        shift: bool,
    ) -> bool {
        self.sync(model);
        if matches!(movement, Move::Left | Move::Right) {
            self.horizontal_key(movement == Move::Right);
            return true;
        }
        let page = (self.height() / self.columns.row_height).floor().max(1.0) as usize;
        model
            .selection
            .move_focus(&model.indices, movement, page, ctrl, shift);
        model.typeahead.clear();
        self.ensure_focus_visible(model);
        true
    }
    fn in_body(&self, x: f32, y: f32) -> bool {
        scroll::contains(self.body, x, y)
    }
    fn item_at(&self, model: &FolderModel, x: f32, y: f32) -> Option<Item> {
        self.row_at(model, x, y).map(Item::Entry)
    }
    fn select_pointer(
        &mut self,
        model: &mut FolderModel,
        x: f32,
        y: f32,
        ctrl: bool,
        shift: bool,
    ) -> Option<Item> {
        self.sync(model);
        model.typeahead.clear();
        let row = self.row_at(model, x, y);
        if let Some(id) = row {
            model.selection.click(&model.indices, id, ctrl, shift);
        } else if self.in_body(x, y) {
            model.selection.empty_click(ctrl);
        }
        row.map(Item::Entry)
    }
    fn pointer_move(&mut self, model: &mut FolderModel, x: f32, y: f32) -> bool {
        self.sync(model);
        let scale = self.dpi.max(96) as f32 / 96.0;
        let hover = model.panel.hit_retry(x / scale, y / scale);
        let changed = std::mem::replace(&mut model.panel.hovered, hover) != hover;
        if model.panel.page(model.indices.len()) != Page::Rows {
            return changed;
        }
        if let Some(drag) = self.drag {
            if let Some(bar) = self.bars.iter().find(|b| b.horizontal == drag.horizontal) {
                let pointer = if drag.horizontal { x } else { y };
                let max = if drag.horizontal {
                    self.max_x()
                } else {
                    self.max_y()
                };
                let target = bar.drag_offset(pointer, drag.grab, max);
                if drag.horizontal {
                    self.x.jump(target, max);
                } else {
                    self.y.jump(target, max);
                }
                self.update_bars(self.count);
            }
            return true;
        }
        let hover = if scroll::contains(self.body, x, y) {
            model.indices.get(self.row_index(y)).copied()
        } else {
            None
        };
        std::mem::replace(&mut self.hover, hover) != hover
    }
    fn pointer_down(&mut self, model: &mut FolderModel, x: f32, y: f32) -> PointerDown {
        self.sync(model);
        let scale = self.dpi.max(96) as f32 / 96.0;
        if model.panel.page(model.indices.len()) != Page::Rows {
            model.panel.pressed = model.panel.hit_retry(x / scale, y / scale);
            return PointerDown {
                capture: model.panel.pressed,
                sort: None,
            };
        }
        for bar in &self.bars {
            if !scroll::contains(bar.track, x, y) {
                continue;
            }
            let a = usize::from(!bar.horizontal);
            let pointer = if bar.horizontal { x } else { y };
            if scroll::contains(bar.thumb, x, y) {
                self.drag = Some(Drag {
                    horizontal: bar.horizontal,
                    grab: pointer - bar.thumb[a],
                });
                return PointerDown {
                    capture: true,
                    sort: None,
                };
            }
            let direction = if pointer < bar.thumb[a] { -1.0 } else { 1.0 };
            if bar.horizontal {
                let (page, max) = (self.width(), self.max_x());
                self.x.jump(self.x.position + direction * page, max);
            } else {
                let (page, max) = (self.height(), self.max_y());
                self.y.jump(self.y.position + direction * page, max);
            }
            self.update_bars(self.count);
            return PointerDown::default();
        }
        if y >= self.rect[1] && y < self.body[1] && x >= self.rect[0] && x < self.body[2] {
            if let Some(index) = self.columns.hit(x - self.rect[0] + self.x.position) {
                return PointerDown {
                    capture: false,
                    sort: Some(SORT_COLUMNS[index]),
                };
            }
        }
        PointerDown::default()
    }
    fn release(&mut self) {
        self.drag = None;
    }
    fn clear_hover(&mut self) -> bool {
        self.hover.take().is_some()
    }
    fn prepare(
        &mut self,
        model: &FolderModel,
        engine: &TextEngine,
        date: &dyn Fn(u64) -> String,
        separator: &str,
    ) -> windows::core::Result<()> {
        self.sync(model);
        self.layouts_created = 0;
        let scale = self.dpi as f32 / 96.0;
        let row = self.columns.row_height / scale;
        // Zoom 0 keeps the formats' own sizes (no per-layout override).
        let zoomed = self.metrics.zoom != 0.0;
        let name_size = zoomed.then_some(self.metrics.item_font);
        let secondary_size = zoomed.then_some(self.metrics.secondary_font);
        if self.headers.is_empty() {
            for (i, column) in SORT_COLUMNS.iter().enumerate() {
                let suffix = if model.order.column != *column {
                    ""
                } else if model.order.direction == SortDirection::Ascending {
                    " ▲"
                } else {
                    " ▼"
                };
                let text: Vec<_> = format!("{}{}", model.strings.headers[i], suffix)
                    .encode_utf16()
                    .collect();
                self.headers.push(engine.layout(
                    &text,
                    self.columns.widths[i] / scale - 12.0,
                    row,
                    TextStyle::Header,
                    false,
                )?);
                self.layouts_created += 1;
            }
        }
        if !model.message.is_empty() && self.message_layout.is_none() {
            self.message_layout = Some(engine.layout(
                &model.message.encode_utf16().collect::<Vec<_>>(),
                (self.width() / scale - 32.0).max(1.0),
                row,
                TextStyle::Name,
                false,
            )?);
            self.layouts_created += 1;
        }
        let range = self.visible_range(model);
        let keep = range.start.saturating_sub(200)..range.end.saturating_add(200);
        self.cache.retain(|_, r| keep.contains(&r.position));
        let Some(listing) = &model.listing else {
            return Ok(());
        };
        let show_extensions = model.show_file_extensions();
        for position in range {
            let id = model.indices[position];
            let entry = &listing.entries[id as usize];
            let cached = self.cache.entry(id).or_insert_with(|| CachedRow {
                position,
                cells: std::array::from_fn(|_| None),
            });
            for i in 0..4 {
                if cached.cells[i].is_some() {
                    continue;
                }
                let text = match i {
                    0 => entry.display_name(show_extensions).to_vec(),
                    1 => date(entry.modified).encode_utf16().collect(),
                    2 => model
                        .types
                        .name(entry, model.strings)
                        .encode_utf16()
                        .collect(),
                    _ => format::size(entry.size, entry.is_dir(), separator)
                        .encode_utf16()
                        .collect(),
                };
                let inset = if i == 0 { 38.0 } else { 12.0 };
                let (style, size) = if i == 0 {
                    (TextStyle::Name, name_size)
                } else {
                    (TextStyle::Secondary, secondary_size)
                };
                cached.cells[i] = Some(engine.layout_sized(
                    &text,
                    self.columns.widths[i] / scale - inset,
                    row,
                    style,
                    i == 3,
                    size,
                )?);
                self.layouts_created += 1;
            }
        }
        Ok(())
    }
    fn layouts_created(&self) -> usize {
        self.layouts_created
    }
    fn draw(&self, model: &FolderModel, frame: &Frame<'_>, focus: bool, active: bool) {
        let scale = self.dpi as f32 / 96.0;
        let dip = |r: [f32; 4]| r.map(|v| v / scale);
        let rows = model.panel.page(model.indices.len()) == Page::Rows;
        let zebra = crate::theme::zebra_enabled();
        frame.fill(dip(self.rect), 0xFFFFFF);
        frame.clip(dip(self.body));
        if let Some(listing) = model.listing.as_ref().filter(|_| rows) {
            for position in self.visible_range(model) {
                let id = model.indices[position];
                let entry = &listing.entries[id as usize];
                let top = (self.body[1] + position as f32 * self.columns.row_height
                    - self.y.position)
                    .round();
                let mut bg = if zebra && position % 2 == 1 {
                    crate::theme::ZEBRA
                } else {
                    0xFFFFFF
                };
                bg = super::selection::row_background(
                    bg,
                    self.hover == Some(id),
                    model.selection.selected.contains(&id),
                    active,
                );
                frame.fill(
                    dip([
                        self.body[0],
                        top,
                        self.body[2],
                        top + self.columns.row_height,
                    ]),
                    bg,
                );
                let name_left = self.rect[0] + self.columns.starts[0] - self.x.position;
                {
                    let px = crate::views::image::small_icon_dip(self.metrics) * scale;
                    let x = (name_left + 8.0 * scale).round();
                    let y = (top + (self.columns.row_height - px) * 0.5).round();
                    crate::views::image::draw_thumb_or_icon(
                        frame,
                        dip([x, y, x + px, y + px]),
                        crate::views::image::Fit::Fill,
                        model.thumbs.bitmap(id),
                        model.icons.icon(id, entry),
                        model.icons.generic_icon(entry.is_dir()),
                        entry.opacity(),
                    );
                    crate::views::image::draw_badges(
                        frame,
                        dip([
                            self.body[0],
                            top,
                            self.body[2],
                            top + self.columns.row_height,
                        ]),
                        dip([x, y, x + px, y + px]),
                    );
                }
                if let Some(row) = self.cache.get(&id) {
                    for (i, cell) in row.cells.iter().enumerate() {
                        let Some(cell) = cell else {
                            continue;
                        };
                        let left = self.rect[0] + self.columns.starts[i] - self.x.position;
                        let inset = if i == 0 { 32.0 } else { 6.0 } * scale;
                        frame.text_layout(
                            cell,
                            dip([
                                left + inset,
                                top,
                                left + self.columns.widths[i] - 6.0 * scale,
                                top + self.columns.row_height,
                            ]),
                            if i == 0 { 0x242428 } else { 0x62626A },
                            entry.opacity(),
                        );
                    }
                }
                if focus && model.selection.focus == Some(id) {
                    frame.outline(
                        dip([
                            self.body[0] + 1.0,
                            top + 1.0,
                            self.body[2] - 1.0,
                            top + self.columns.row_height - 1.0,
                        ]),
                        super::selection::focus_color(bg),
                    );
                }
            }
        }
        model.panel.draw(frame, focus);
        frame.unclip();
        let header = [self.rect[0], self.rect[1], self.body[2], self.body[1]];
        frame.fill(dip(header), 0xF4F6F9);
        frame.clip(dip(header));
        for (i, text) in self.headers.iter().enumerate() {
            let left = self.rect[0] + self.columns.starts[i] - self.x.position;
            frame.text_layout(
                text,
                dip([
                    left + 6.0 * scale,
                    self.rect[1],
                    left + self.columns.widths[i] - 6.0 * scale,
                    self.body[1],
                ]),
                0x62626A,
                1.0,
            );
            if i > 0 {
                frame.line(
                    [
                        (left - self.columns.gap * 0.5) / scale,
                        self.rect[1] / scale + 4.0,
                    ],
                    [
                        (left - self.columns.gap * 0.5) / scale,
                        self.body[1] / scale - 4.0,
                    ],
                    0xDADAE0,
                );
            }
        }
        frame.unclip();
        for bar in self.bars.iter().filter(|_| rows) {
            frame.fill(dip(bar.track), 0xF4F6F9);
            frame.fill(dip(bar.thumb), 0xA4A4AA);
        }
        if focus && model.selection.focus.is_none() {
            let mut r = dip(self.rect);
            r[0] += 2.0;
            r[1] += 2.0;
            r[2] -= 2.0;
            r[3] -= 2.0;
            frame.outline(r, 0x1769D2);
        }
    }
}
