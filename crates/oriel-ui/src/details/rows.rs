use super::{
    columns::Columns,
    format, permutation,
    scroll::{self, Axis, Bar},
    toggle_sort,
};
use super::{
    double_click::DoubleClick,
    icons::IconStore,
    selection::{Move, Selection},
    typeahead::TypeAhead,
    types::TypeNames,
};
use crate::strings::Strings;
use oriel_fs::{FolderListing, SortColumn, SortDirection, SortOrder};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
use std::{collections::HashMap, sync::Arc};

struct CachedRow {
    position: usize,
    cells: [Option<TextLayout>; 4],
}
#[derive(Clone, Copy)]
struct Drag {
    horizontal: bool,
    grab: f32,
}

pub struct Details {
    pub panel: super::state::Panel,
    pub selection: Selection,
    pub double_click: DoubleClick,
    pub typeahead: TypeAhead,
    pub listing: Option<Arc<FolderListing>>,
    pub icons: IconStore,
    pub types: TypeNames,
    /// Identity = entry index in listing, independent of its current view position.
    pub indices: Vec<u32>,
    pub order: SortOrder,
    show_file_extensions: bool,
    pub show_hidden: bool,
    pub x: Axis,
    pub y: Axis,
    pub rect: [f32; 4],
    pub columns: Columns,
    body: [f32; 4],
    dpi: u32,
    strings: &'static Strings,
    cache: HashMap<u32, CachedRow>,
    headers: Vec<TextLayout>,
    message: String,
    message_layout: Option<TextLayout>,
    pub load_error: bool,
    pub hover: Option<u32>,
    drag: Option<Drag>,
    pub bars: Vec<Bar>,
    pub layouts_created: usize,
}
impl Details {
    pub fn new(strings: &'static Strings) -> Self {
        Self {
            panel: Default::default(),
            selection: Selection::default(),
            double_click: DoubleClick::default(),
            typeahead: TypeAhead::default(),
            listing: None,
            icons: IconStore::default(),
            types: TypeNames::default(),
            indices: Vec::new(),
            order: SortOrder::default(),
            show_file_extensions: true,
            show_hidden: false,
            x: Axis::default(),
            y: Axis::default(),
            rect: [0.0; 4],
            body: [0.0; 4],
            columns: Columns::new(0.0, 96, [200.0, 150.0, 100.0]),
            dpi: 96,
            strings,
            cache: HashMap::new(),
            headers: Vec::new(),
            message: strings.loading.into(),
            message_layout: None,
            load_error: false,
            hover: None,
            drag: None,
            bars: Vec::new(),
            layouts_created: 0,
        }
    }
    pub fn set_listing(&mut self, listing: Arc<FolderListing>) {
        self.panel.error = None;
        let (types, strings) = (&self.types, self.strings);
        self.indices = permutation(&listing, self.order, self.show_hidden, &|e| {
            types.name(e, strings)
        });
        self.listing = Some(listing);
        self.icons.new_listing();
        self.selection = Selection::default();
        self.selection.focus = self.indices.first().copied();
        self.hover = None;
        self.drag = None;
        self.double_click = DoubleClick::default();
        self.typeahead.clear();
        self.x.jump(0.0, 0.0);
        self.y.jump(0.0, 0.0);
        self.message = if self.indices.is_empty() {
            self.strings.empty.into()
        } else {
            String::new()
        };
        self.load_error = false;
        self.invalidate_text();
        self.layout(self.rect, self.dpi);
    }
    pub fn view_state(&self) -> super::navigation::ViewState {
        super::navigation::ViewState {
            scroll_y: self.y.position * 96.0 / self.dpi.max(96) as f32,
            focus: self
                .selection
                .focus
                .and_then(|id| self.listing.as_ref()?.entries.get(id as usize))
                .map(|e| e.name().to_vec()),
        }
    }
    pub fn restore_view(&mut self, state: &super::navigation::ViewState) {
        let focus = state.focus.as_ref().and_then(|name| {
            super::navigation::focus_name(self.listing.as_ref()?, &self.indices, name)
        });
        self.selection = Selection::default();
        if let Some(id) = focus {
            self.selection.click(&self.indices, id, false, false);
            self.y.jump(
                state.scroll_y * self.dpi.max(96) as f32 / 96.0,
                self.max_y(),
            );
        } else {
            self.selection.focus = self.indices.first().copied();
            self.y.jump(0.0, self.max_y());
        }
        self.update_bars();
    }
    /// Compatibility entry point; every refresh uses the same diff-sync path.
    pub fn refresh_listing(&mut self, listing: Arc<FolderListing>) {
        self.sync_listing(
            listing,
            std::path::Path::new("C:\\"),
            std::path::Path::new("C:\\"),
        );
    }
    pub fn sync_listing(
        &mut self,
        listing: Arc<FolderListing>,
        old_parent: &std::path::Path,
        parent: &std::path::Path,
    ) -> super::state::SyncReport {
        let Some(old) = self.listing.clone() else {
            self.set_listing(listing);
            return super::state::SyncReport {
                entries: self.indices.len(),
                ..Default::default()
            };
        };
        let plan = oriel_fs::diff_listings(old_parent, &old.entries, parent, &listing.entries);
        let mut map = vec![None; old.entries.len()];
        let names: HashMap<_, _> = old
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (oriel_fs::fold_name(e.name()), i))
            .collect();
        let mut icons = map.clone();
        let mut added = 0;
        for (new, row) in plan.rows.iter().enumerate() {
            let old_id = if plan.replace {
                names
                    .get(&oriel_fs::fold_name(listing.entries[new].name()))
                    .copied()
            } else {
                row.old_index
            };
            if let Some(id) = old_id {
                map[id] = Some(new as u32);
                if old_parent == parent && old.entries[id] == listing.entries[new] {
                    icons[id] = Some(new as u32);
                }
            } else {
                added += 1;
            }
        }
        let remap = |id: u32| map.get(id as usize).copied().flatten();
        self.selection.selected = self
            .selection
            .selected
            .iter()
            .copied()
            .filter_map(remap)
            .collect();
        self.selection.focus = self.selection.focus.and_then(remap);
        self.selection.anchor = self.selection.anchor.and_then(remap);
        self.icons.remap(&icons);
        let report = super::state::SyncReport {
            entries: 0,
            added,
            removed: map.iter().filter(|id| id.is_none()).count(),
            renamed: usize::from(plan.rename.is_some()),
        };
        self.listing = Some(listing);
        let (types, strings) = (&self.types, self.strings);
        self.indices = permutation(
            self.listing.as_ref().map(|l| l.as_ref()).unwrap_or(&old),
            self.order,
            self.show_hidden,
            &|e| types.name(e, strings),
        );
        self.selection.retain(&self.indices);
        if self.selection.focus.is_none() {
            self.selection.focus = self.indices.first().copied();
        }
        self.hover = None;
        self.drag = None;
        self.double_click = DoubleClick::default();
        self.message.clear();
        self.load_error = false;
        self.panel.error = None;
        self.invalidate_text();
        self.layout(self.rect, self.dpi);
        super::state::SyncReport {
            entries: self.indices.len(),
            ..report
        }
    }
    pub fn set_error(&mut self, message: String) {
        self.panel.error = Some(oriel_fs::ErrorKind::LoadFailed);
        self.listing = None;
        self.indices.clear();
        self.hover = None;
        self.drag = None;
        self.selection = Selection::default();
        self.double_click = DoubleClick::default();
        self.typeahead.clear();
        self.message = message;
        self.load_error = true;
        self.invalidate_text();
        self.layout(self.rect, self.dpi);
    }
    pub fn set_folder_error(&mut self, kind: oriel_fs::ErrorKind) {
        self.set_error(self.strings.folder_error(kind).into());
        self.panel.error = Some(kind);
    }
    /// Call after data, sort, extension-setting, DPI or column width changes.
    pub fn invalidate_text(&mut self) {
        self.cache.clear();
        self.headers.clear();
        self.message_layout = None;
    }
    pub fn set_show_file_extensions(&mut self, show: bool) {
        if self.show_file_extensions != show {
            self.show_file_extensions = show;
            self.invalidate_text();
        }
    }
    /// Rebuilds the view order (sort or hidden filter changed); selection, anchor
    /// and focus are identities and survive unless their row left the view.
    pub fn resort(&mut self) {
        if let Some(listing) = &self.listing {
            let (types, strings) = (&self.types, self.strings);
            self.indices = permutation(listing, self.order, self.show_hidden, &|e| {
                types.name(e, strings)
            });
        }
        self.selection.retain(&self.indices);
        self.double_click = DoubleClick::default();
        self.typeahead.clear();
        self.hover = None;
        if self.listing.is_some() {
            self.message = if self.indices.is_empty() {
                self.strings.empty.into()
            } else {
                String::new()
            };
        }
        self.invalidate_text();
        self.layout(self.rect, self.dpi);
        self.ensure_focus_visible();
    }
    pub fn set_order(&mut self, order: SortOrder) {
        if self.order != order {
            self.order = order;
            self.resort();
        }
    }
    /// Re-filters the loaded snapshot (hidden entries are always enumerated), so
    /// toggling never re-enumerates the folder.
    pub fn set_show_hidden(&mut self, show: bool) {
        if self.show_hidden != show {
            self.show_hidden = show;
            self.resort();
        }
    }
    pub fn show_file_extensions(&self) -> bool {
        self.show_file_extensions
    }
    /// Shell type names arrived: redraw Type cells; re-sort a Type-sorted view once
    /// every requested name is in, so rows do not jump on each arrival.
    pub fn type_names_changed(&mut self) {
        for row in self.cache.values_mut() {
            row.cells[2] = None;
        }
        if self.order.column == SortColumn::Type && self.types.pending() == 0 {
            let typeahead = std::mem::take(&mut self.typeahead);
            let y = self.y.position;
            self.resort();
            self.typeahead = typeahead;
            self.y.jump(y, self.max_y());
            self.update_bars();
        }
    }
    pub fn visible_range(&self) -> std::ops::Range<usize> {
        scroll::visible_range(
            self.y.position,
            self.height(),
            self.columns.row_height,
            self.indices.len(),
        )
    }
    pub fn layout(&mut self, rect: [f32; 4], dpi: u32) {
        self.rect = rect;
        let scale = dpi.max(96) as f32 / 96.0;
        let w = (rect[2] - rect[0]).max(0.0);
        let h = (rect[3] - rect[1]).max(0.0);
        let bar = (14.0 * scale).round();
        let row = (28.0 * scale).round();
        let content = self.indices.len() as f32 * row;
        let mut vertical = false;
        let mut horizontal = false;
        // Monotone fixed point: one scrollbar may require the other.
        for _ in 0..3 {
            let width = (w - if vertical { bar } else { 0.0 }).max(0.0);
            horizontal |= Columns::new(width, dpi, [200.0, 150.0, 100.0]).total > width;
            let height = (h - row - if horizontal { bar } else { 0.0 }).max(0.0);
            vertical |= content > height;
        }
        let width = (w - if vertical { bar } else { 0.0 }).max(0.0);
        let columns = Columns::new(width, dpi, [200.0, 150.0, 100.0]);
        if self.dpi != dpi || self.columns.widths != columns.widths {
            self.invalidate_text();
        }
        self.dpi = dpi;
        self.columns = columns;
        self.body = [
            rect[0],
            (rect[1] + row).min(rect[3]),
            rect[0] + width,
            (rect[3] - if horizontal { bar } else { 0.0 }).max((rect[1] + row).min(rect[3])),
        ];
        self.x.clamp(self.max_x());
        self.y.clamp(self.max_y());
        self.update_bars();
    }
    pub fn max_x(&self) -> f32 {
        (self.columns.total - self.width()).max(0.0)
    }
    pub fn max_y(&self) -> f32 {
        (self.indices.len() as f32 * self.columns.row_height - self.height()).max(0.0)
    }
    fn width(&self) -> f32 {
        (self.body[2] - self.body[0]).max(0.0)
    }
    pub fn height(&self) -> f32 {
        (self.body[3] - self.body[1]).max(0.0)
    }
    fn update_bars(&mut self) {
        self.bars.clear();
        let minimum = 24.0 * self.dpi as f32 / 96.0;
        if self.max_y() > 0.0 {
            self.bars.push(Bar::new(
                [self.body[2], self.body[1], self.rect[2], self.body[3]],
                false,
                self.height(),
                self.indices.len() as f32 * self.columns.row_height,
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
    pub fn wheel(&mut self, delta: i16, horizontal: bool, lines: u32, now: f64) {
        let (page, max) = if horizontal {
            (self.width(), self.max_x())
        } else {
            (self.height(), self.max_y())
        };
        let axis = if horizontal { &mut self.x } else { &mut self.y };
        let target = scroll::wheel_target(
            axis.target,
            delta,
            lines,
            self.columns.row_height,
            page,
            max,
        );
        axis.retarget(target, now);
    }
    /// A smooth-scroll animation has not reached its target yet.
    pub fn animating(&self) -> bool {
        self.x.position != self.x.target || self.y.position != self.y.target
    }
    pub fn tick(&mut self, now: f64) -> bool {
        let active = self.x.tick(now) | self.y.tick(now);
        self.update_bars();
        active
    }
    pub fn key_move(&mut self, movement: Move, ctrl: bool, shift: bool) {
        let page = (self.height() / self.columns.row_height).floor().max(1.0) as usize;
        self.selection
            .move_focus(&self.indices, movement, page, ctrl, shift);
        self.typeahead.clear();
        self.ensure_focus_visible();
    }
    pub fn ensure_focus_visible(&mut self) {
        if let Some(index) = self
            .selection
            .focus
            .and_then(|id| self.indices.iter().position(|&row| row == id))
        {
            let target = scroll::keep_visible(
                self.y.position,
                self.height(),
                self.columns.row_height,
                index,
                self.indices.len(),
            );
            self.y.jump(target, self.max_y());
            self.update_bars();
        }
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
        self.update_bars();
    }
    pub fn in_body(&self, x: f32, y: f32) -> bool {
        scroll::contains(self.body, x, y)
    }
    pub fn row_at(&self, x: f32, y: f32) -> Option<u32> {
        if !self.in_body(x, y) {
            return None;
        }
        let index =
            ((y - self.body[1] + self.y.position) / self.columns.row_height).floor() as usize;
        self.indices.get(index).copied()
    }
    pub fn select_pointer(&mut self, x: f32, y: f32, ctrl: bool, shift: bool) -> Option<u32> {
        self.typeahead.clear();
        let row = self.row_at(x, y);
        if let Some(id) = row {
            self.selection.click(&self.indices, id, ctrl, shift);
        } else if self.in_body(x, y) {
            self.selection.empty_click(ctrl);
        }
        row
    }
    pub fn character(&mut self, c: char, now: u64, equal: impl Fn(&[u16], &[u16]) -> bool) -> bool {
        if !self.typeahead.input(c, now, &equal) {
            if c == ' ' {
                self.selection.space(false);
                self.ensure_focus_visible();
                return true;
            }
            return false;
        }
        if let Some(listing) = &self.listing {
            if let Some(id) = self.typeahead.find(
                &self.indices,
                self.selection.focus,
                |id| listing.entries[id as usize].display_name(self.show_file_extensions),
                equal,
            ) {
                self.selection.click(&self.indices, id, false, false);
                self.ensure_focus_visible();
            }
        }
        true
    }
    pub fn pointer_move(&mut self, x: f32, y: f32) -> bool {
        let scale = self.dpi.max(96) as f32 / 96.0;
        let hover = self.panel.hit_retry(x / scale, y / scale);
        let changed = std::mem::replace(&mut self.panel.hovered, hover) != hover;
        if self.panel.page(self.indices.len()) != super::state::Page::Rows {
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
                self.update_bars();
            }
            return true;
        }
        let hover = if scroll::contains(self.body, x, y) {
            let index = ((y - self.body[1] + self.y.position) / self.columns.row_height) as usize;
            self.indices.get(index).copied()
        } else {
            None
        };
        std::mem::replace(&mut self.hover, hover) != hover
    }
    /// Returns true when a thumb needs native capture (performed outside APP).
    pub fn pointer_down(&mut self, x: f32, y: f32) -> bool {
        let scale = self.dpi.max(96) as f32 / 96.0;
        if self.panel.page(self.indices.len()) != super::state::Page::Rows {
            self.panel.pressed = self.panel.hit_retry(x / scale, y / scale);
            return self.panel.pressed;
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
                return true;
            }
            let direction = if pointer < bar.thumb[a] { -1.0 } else { 1.0 };
            let page = if bar.horizontal {
                self.width()
            } else {
                self.height()
            };
            if bar.horizontal {
                let max = self.max_x();
                self.x.jump(self.x.position + direction * page, max);
            } else {
                let max = self.max_y();
                self.y.jump(self.y.position + direction * page, max);
            }
            self.update_bars();
            return false;
        }
        if y >= self.rect[1] && y < self.body[1] && x >= self.rect[0] && x < self.body[2] {
            if let Some(index) = self.columns.hit(x - self.rect[0] + self.x.position) {
                toggle_sort(
                    &mut self.order,
                    [
                        SortColumn::Name,
                        SortColumn::Modified,
                        SortColumn::Type,
                        SortColumn::Size,
                    ][index],
                );
                self.resort();
            }
        }
        false
    }
    pub fn release(&mut self) {
        self.panel.pressed = false;
        self.drag = None;
    }
    pub fn bench_scroll(&mut self, step_dip: f32) {
        let max = self.max_y();
        self.y
            .jump(self.y.position + step_dip * self.dpi as f32 / 96.0, max);
        self.update_bars();
    }
    pub fn prepare(
        &mut self,
        engine: &TextEngine,
        date: impl Fn(u64) -> String,
        separator: &str,
    ) -> windows::core::Result<()> {
        self.layouts_created = 0;
        let scale = self.dpi as f32 / 96.0;
        let row = self.columns.row_height / scale;
        if self.headers.is_empty() {
            for i in 0..4 {
                let selected = self.order.column
                    == [
                        SortColumn::Name,
                        SortColumn::Modified,
                        SortColumn::Type,
                        SortColumn::Size,
                    ][i];
                let suffix = if !selected {
                    ""
                } else if self.order.direction == SortDirection::Ascending {
                    " ▲"
                } else {
                    " ▼"
                };
                let text: Vec<_> = format!("{}{}", self.strings.headers[i], suffix)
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
        if !self.message.is_empty() && self.message_layout.is_none() {
            self.message_layout = Some(engine.layout(
                &self.message.encode_utf16().collect::<Vec<_>>(),
                (self.width() / scale - 32.0).max(1.0),
                row,
                TextStyle::Name,
                false,
            )?);
            self.layouts_created += 1;
        }
        let range = scroll::visible_range(
            self.y.position,
            self.height(),
            self.columns.row_height,
            self.indices.len(),
        );
        let keep = range.start.saturating_sub(200)..range.end.saturating_add(200);
        self.cache.retain(|_, r| keep.contains(&r.position));
        let Some(listing) = &self.listing else {
            return Ok(());
        };
        for position in range {
            let id = self.indices[position];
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
                    0 => entry.display_name(self.show_file_extensions).to_vec(),
                    1 => date(entry.modified).encode_utf16().collect(),
                    2 => self
                        .types
                        .name(entry, self.strings)
                        .encode_utf16()
                        .collect(),
                    _ => format::size(entry.size, entry.is_dir(), separator)
                        .encode_utf16()
                        .collect(),
                };
                let inset = if i == 0 { 38.0 } else { 12.0 };
                cached.cells[i] = Some(engine.layout(
                    &text,
                    self.columns.widths[i] / scale - inset,
                    row,
                    if i == 0 {
                        TextStyle::Name
                    } else {
                        TextStyle::Secondary
                    },
                    i == 3,
                )?);
                self.layouts_created += 1;
            }
        }
        Ok(())
    }
    pub fn prepare_panel(
        &mut self,
        engine: &TextEngine,
        icons_ready: bool,
    ) -> windows::core::Result<()> {
        let scale = self.dpi.max(96) as f32 / 96.0;
        self.panel.prepare(
            engine,
            self.body.map(|v| v / scale),
            self.indices.len(),
            self.strings,
            icons_ready,
        )
    }
    pub fn retry_release(&mut self, x: f32, y: f32) -> bool {
        let pressed = std::mem::take(&mut self.panel.pressed);
        let scale = self.dpi.max(96) as f32 / 96.0;
        pressed && self.panel.hit_retry(x / scale, y / scale)
    }
    pub fn draw(&self, frame: &Frame<'_>, focus: bool, active: bool) {
        let scale = self.dpi as f32 / 96.0;
        let dip = |r: [f32; 4]| r.map(|v| v / scale);
        frame.fill(dip(self.rect), 0xFFFFFF);
        frame.clip(dip(self.body));
        if let Some(listing) = self
            .listing
            .as_ref()
            .filter(|_| self.panel.page(self.indices.len()) == super::state::Page::Rows)
        {
            for position in scroll::visible_range(
                self.y.position,
                self.height(),
                self.columns.row_height,
                self.indices.len(),
            ) {
                let id = self.indices[position];
                let entry = &listing.entries[id as usize];
                let top = (self.body[1] + position as f32 * self.columns.row_height
                    - self.y.position)
                    .round();
                let mut bg = if position % 2 == 1 {
                    0xF4F6F9
                } else {
                    0xFFFFFF
                };
                bg = super::selection::row_background(
                    bg,
                    self.hover == Some(id),
                    self.selection.selected.contains(&id),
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
                if let Some(icon) = self.icons.icon(id, entry) {
                    let px = self.icons.size().pixels() as f32;
                    let x = (name_left + 8.0 * scale).round();
                    let y = (top + (self.columns.row_height - px) * 0.5).round();
                    frame.bitmap(
                        dip([x, y, x + px, y + px]),
                        icon.width,
                        icon.height,
                        icon.stride,
                        &icon.pixels,
                        entry.opacity(),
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
                if focus && self.selection.focus == Some(id) {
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
        self.panel.draw(frame, focus);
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
        for bar in self
            .bars
            .iter()
            .filter(|_| self.panel.page(self.indices.len()) == super::state::Page::Rows)
        {
            frame.fill(dip(bar.track), 0xF4F6F9);
            frame.fill(dip(bar.thumb), 0xA4A4AA);
        }
        if focus && self.selection.focus.is_none() {
            let mut r = dip(self.rect);
            r[0] += 2.0;
            r[1] += 2.0;
            r[2] -= 2.0;
            r[3] -= 2.0;
            frame.outline(r, 0x1769D2);
        }
    }
}
