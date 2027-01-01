use super::{
    columns::{self, Column, Layout, Shared, WidthMode, COUNT},
    format,
    header::HeaderDrag,
    scroll::{self, Axis, Bar},
};
use crate::pane::{model::FolderModel, selection::Move, state::Page};
use crate::views::{Item, Metrics, PointerDown, View};
use oriel_fs::Entry;
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
use std::collections::HashMap;

pub(super) struct CachedRow {
    pub(super) position: usize,
    cells: [CellText; COUNT],
    /// Last Size text shown for this folder, including empty or pending text.
    folder_size_text: Option<Box<str>>,
    /// Expand button state: None = no button (file / tree off), Some(expanded).
    chevron: Option<bool>,
    depth: u8,
}
enum CellText {
    Pending,
    Empty,
    Layout(TextLayout),
}
#[derive(Clone, Copy)]
struct Drag {
    horizontal: bool,
    grab: f32,
}
/// A display row: a group header or a model position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Header(usize),
    Item(usize),
}
/// Name cell (03 §5.1): [tree indent | 20 DIP expand button | icon | name].
/// Secondary cells pad 6 DIP on both sides.
pub(super) const TREE_BUTTON: f32 = 20.0;
const ICON_OFFSET: f32 = 4.0;
const TEXT_OFFSET: f32 = 28.0;
pub(super) const CELL_PAD: f32 = 6.0;
/// Name text start (DIP) for a tree level.
pub(super) fn name_inset(depth: u8) -> f32 {
    f32::from(depth) * crate::pane::tree::INDENT + TREE_BUTTON + TEXT_OFFSET
}
fn indent(depth: u8) -> f32 {
    f32::from(depth) * crate::pane::tree::INDENT
}

fn folder_size_text(model: &FolderModel, id: u32) -> &str {
    if let Some((_, text)) = model.folder_sizes.get(&id) {
        text
    } else if !crate::anim::enabled() && model.folder_sizes_pending.contains(&id) {
        model.strings.preview_hash_calculating()
    } else {
        ""
    }
}

/// The text one cell shows (shared by row shaping and divider autofit).
pub(super) fn cell_text(
    model: &FolderModel,
    id: u32,
    entry: &Entry,
    column: Column,
    date: &dyn Fn(u64) -> String,
    separator: &str,
) -> Vec<u16> {
    match column {
        Column::Name => entry.display_name(model.show_file_extensions()).to_vec(),
        Column::Git => model
            .git_state(id)
            .unwrap_or_default()
            .glyph()
            .encode_utf16()
            .collect(),
        Column::ColorTag if model.tags_enabled => model
            .path_of(id)
            .and_then(|p| crate::window::tags::get_cached_tag(&p))
            .filter(|c| *c != oriel_core::tags::FolderTagColor::None)
            .map(|c| {
                crate::window::tags::display_name(model.strings, c)
                    .encode_utf16()
                    .collect()
            })
            .unwrap_or_default(),
        Column::Location => model
            .search_location(id as usize)
            .map_or_else(Vec::new, |s| s.encode_utf16().collect()),
        Column::Modified => date(entry.modified).encode_utf16().collect(),
        Column::Type => model
            .types
            .name(entry, model.strings)
            .encode_utf16()
            .collect(),
        Column::Size if entry.is_dir() => folder_size_text(model, id).encode_utf16().collect(),
        Column::Size => format::size(entry.size, false, separator)
            .encode_utf16()
            .collect(),
        // Unavailable integrations and disabled tags have no cell text.
        _ => Vec::new(),
    }
}

/// Details view (03 §5): header (sort, resize, autofit, reorder) + one row per
/// item, both scroll axes. Column preferences are shared by every instance.
pub struct Details {
    pub(super) checkboxes: crate::views::checkbox::Checkboxes,
    pub(super) checkbox_header_hover: bool,
    pub x: Axis,
    pub y: Axis,
    pub rect: [f32; 4],
    /// Physical layout of the visible columns (`Layout::row_height` = row pitch).
    pub columns: Layout,
    pub(super) body: [f32; 4],
    pub(super) dpi: u32,
    pub(super) metrics: Metrics,
    pub(super) cache: HashMap<u32, CachedRow>,
    pub(super) headers: Vec<(Column, TextLayout)>,
    message_layout: Option<TextLayout>,
    pub hover: Option<u32>,
    pressed: Option<u32>,
    drag: Option<Drag>,
    pub bars: Vec<Bar>,
    pub layouts_created: usize,
    search_results: bool,
    cloud_folder: bool,
    seen: [u64; 4],
    order_changed: bool,
    /// Display rows: items plus one header row per group (03 §8).
    pub(super) count: usize,
    /// Group spans of the model order: first item position and header row.
    group_starts: Vec<usize>,
    group_rows: Vec<usize>,
    group_layouts: Vec<Option<TextLayout>>,
    /// Expand button glyphs: collapsed (▶) and expanded (▼).
    chevrons: Option<[TextLayout; 2]>,
    /// Failed expansion message shown under the folder's button (03 §9).
    tree_error: Option<(u32, String, Option<TextLayout>)>,
    pub(super) prefs: Shared,
    prefs_seen: u64,
    /// Preferences changed and must be written to settings (drag end, menu, autofit).
    pub(super) prefs_dirty: bool,
    pub(super) header_drag: Option<HeaderDrag>,
    /// Resizing or autofitting moves a column to the end until all preferred widths fit.
    pub(super) shrink_order: [Column; COUNT],
    /// Divider under the pointer (drawn at full opacity).
    pub(super) divider_hover: Option<Column>,
    /// Header clicks are ignored until then (500 ms after a header drag).
    pub(super) suppress_click: Option<std::time::Instant>,
    pub(super) autofit: Option<Column>,
}
impl Default for Details {
    fn default() -> Self {
        Self::new()
    }
}
impl Details {
    pub(in crate::views) fn touchpad(
        &mut self,
        model: &FolderModel,
        horizontal: bool,
        step: f32,
    ) -> bool {
        self.sync(model);
        let before = self.scroll_offset();
        self.x.jump(
            self.x.position - if horizontal { step } else { 0. },
            self.max_x(),
        );
        self.y.jump(
            self.y.position - if horizontal { 0. } else { step },
            self.max_y(),
        );
        if self.scroll_offset() == before {
            return false;
        }
        self.hover = None;
        self.divider_hover = None;
        self.checkbox_header_hover = false;
        self.update_bars(self.count);
        true
    }

    pub fn new() -> Self {
        Self::with_prefs(columns::shared(Default::default()))
    }
    pub(crate) fn shows_size(&self) -> bool {
        self.columns.shows(Column::Size)
    }
    /// A Details view over the process-wide column preferences.
    pub fn with_prefs(prefs: Shared) -> Self {
        Self {
            checkboxes: Default::default(),
            checkbox_header_hover: false,
            x: Axis::default(),
            y: Axis::default(),
            rect: [0.0; 4],
            body: [0.0; 4],
            columns: Layout::default(),
            dpi: 96,
            metrics: Metrics::default(),
            cache: HashMap::new(),
            headers: Vec::new(),
            message_layout: None,
            hover: None,
            pressed: None,
            drag: None,
            bars: Vec::new(),
            layouts_created: 0,
            search_results: false,
            cloud_folder: false,
            seen: [0; 4],
            order_changed: false,
            count: 0,
            group_starts: Vec::new(),
            group_rows: Vec::new(),
            group_layouts: Vec::new(),
            chevrons: None,
            tree_error: None,
            prefs,
            prefs_seen: 0,
            prefs_dirty: false,
            header_drag: None,
            shrink_order: columns::SHRINK_ORDER,
            divider_hover: None,
            suppress_click: None,
            autofit: None,
        }
    }
    pub fn prefs(&self) -> &Shared {
        &self.prefs
    }
    /// Takes the "write the column preferences to settings" flag.
    pub fn take_prefs_dirty(&mut self) -> bool {
        std::mem::take(&mut self.prefs_dirty)
    }
    /// Drops cached text (DPI, column width, data or format changed).
    pub fn invalidate_text(&mut self) {
        self.cache.clear();
        self.headers.clear();
        self.group_layouts.clear();
        self.chevrons = None;
        if let Some(error) = &mut self.tree_error {
            error.2 = None;
        }
        self.message_layout = None;
    }
    /// Shows why a folder could not be expanded, under its button, until the next
    /// press / scroll / folder change.
    pub fn show_tree_error(&mut self, id: u32, message: String) {
        self.tree_error = Some((id, message, None));
    }
    pub fn clear_tree_error(&mut self) -> bool {
        self.tree_error.take().is_some()
    }
    /// The expand button under a client point: the folder row's identity.
    pub fn tree_button_at(&self, model: &FolderModel, x: f32, y: f32) -> Option<u32> {
        if !model.tree_enabled() || !self.columns.shows(Column::Name) || !self.in_body(x, y) {
            return None;
        }
        let position = self.position_at(y)?;
        let id = *model.indices.get(position)?;
        if !model.entry(id)?.is_dir() {
            return None;
        }
        let s = self.scale();
        let left = self.column_left(Column::Name)
            + (self.checkboxes.inset(self.metrics) + indent(model.depth(position))) * s;
        (x >= left && x < left + TREE_BUTTON * s).then_some(id)
    }
    /// Applies model changes: new folder → reset scroll / hover; text → drop cache.
    /// Returns true when layout must be recomputed.
    fn catch_up(&mut self, model: &FolderModel) -> bool {
        let search_results = model.search_paths.is_some();
        let seen = [
            model.listing_generation,
            model.text_generation,
            model.types_generation,
            model.row_text_generation(),
        ];
        let prefs = self.prefs.borrow().generation;
        let count = model.indices.len() + model.groups.len();
        if seen == self.seen
            && self.count == count
            && prefs == self.prefs_seen
            && self.search_results == search_results
            && self.cloud_folder == model.cloud_folder
        {
            return false;
        }
        self.search_results = search_results;
        self.cloud_folder = model.cloud_folder;
        if seen[0] != self.seen[0] {
            self.x.jump(0.0, 0.0);
            self.y.jump(0.0, 0.0);
            self.hover = None;
            self.drag = None;
            self.tree_error = None;
        }
        if seen[0] != self.seen[0] || seen[3] != self.seen[3] {
            self.invalidate_text();
            self.hover = None;
        } else {
            if seen[1] != self.seen[1] {
                self.headers.clear();
                self.group_layouts.clear();
                self.hover = None;
                self.order_changed = true;
            }
            if seen[2] != self.seen[2] {
                for row in self.cache.values_mut() {
                    row.cells[Column::Type.index()] = CellText::Pending;
                }
            }
        }
        self.seen = seen;
        self.prefs_seen = prefs;
        self.count = count;
        self.group_starts = model.groups.iter().map(|g| g.start).collect();
        self.group_rows = model
            .groups
            .iter()
            .enumerate()
            .map(|(i, g)| g.start + i)
            .collect();
        true
    }
    pub(super) fn sync(&mut self, model: &FolderModel) {
        if self.catch_up(model) {
            self.relayout(self.count);
        }
    }
    /// Display row of a model position (group headers shift items down).
    pub fn row_of(&self, position: usize) -> usize {
        position + self.group_starts.partition_point(|&s| s <= position)
    }
    /// What a display row shows.
    pub fn row_kind(&self, row: usize) -> RowKind {
        let g = self.group_rows.partition_point(|&r| r <= row);
        if g > 0 && self.group_rows[g - 1] == row {
            RowKind::Header(g - 1)
        } else {
            RowKind::Item(row - g)
        }
    }
    /// Visible display rows.
    pub(crate) fn visible_rows(&self) -> std::ops::Range<usize> {
        scroll::visible_range(
            self.y.position,
            self.height(),
            self.columns.row_height,
            self.count,
        )
    }
    pub(super) fn scale(&self) -> f32 {
        self.dpi.max(96) as f32 / 96.0
    }
    pub(super) fn relayout(&mut self, count: usize) {
        let rect = self.rect;
        let dpi = self.dpi;
        let scale = self.scale();
        let w = (rect[2] - rect[0]).max(0.0);
        let h = (rect[3] - rect[1]).max(0.0);
        let bar = scroll::bar_thickness(scale);
        let row = (self.metrics.row * scale).round();
        let content = count as f32 * row;
        let mut width = w;
        let columns = {
            let mut prefs = self.prefs.borrow().prefs.clone();
            prefs.search_results = self.search_results;
            prefs.cloud_folder = self.cloud_folder;
            // A newly visible column has no width in the drag snapshot.
            // End the drag before calculating either scrollbar.
            if self.is_resizing_column() && prefs.visible_columns() != self.columns.visible {
                self.finish_resize();
            }
            let mode = match self.header_drag {
                Some(HeaderDrag::Resize { widths, .. }) => WidthMode::Resize(widths),
                _ => WidthMode::Fit(self.shrink_order),
            };
            let layout = |width| prefs.layout_with(width, dpi, self.metrics.row, mode);
            // A horizontal bar can require a vertical one. Only the vertical
            // bar changes the available width, so at most one retry is needed.
            let full = layout(w);
            let height = (h - row - if full.total > w { bar } else { 0.0 }).max(0.0);
            if content > height {
                width = (w - bar).max(0.0);
                layout(width)
            } else {
                full
            }
        };
        if !self.is_resizing_column() && !columns.shrunk {
            self.shrink_order = columns::SHRINK_ORDER;
        }
        let horizontal = columns.total > width;
        if self.columns.shows(Column::CloudStatus) != columns.shows(Column::CloudStatus) {
            // Detection can arrive after the first layout, even mid-interaction.
            self.x.jump(0.0, 0.0);
            self.drag = None;
            self.header_drag = None;
            self.divider_hover = None;
            self.autofit = None;
        }
        if self.columns.row_height != columns.row_height || self.columns.visible != columns.visible
        {
            self.invalidate_text();
        } else {
            // Only the columns whose width changed re-shape (a divider drag
            // touches one column per frame).
            for c in Column::ALL {
                if self.columns.width(c) != columns.width(c) {
                    for row in self.cache.values_mut() {
                        row.cells[c.index()] = CellText::Pending;
                    }
                    self.headers.clear();
                }
            }
        }
        self.columns = columns;
        if (self.body[2] - self.body[0]) != width {
            self.group_layouts.clear();
        }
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
    pub(super) fn width(&self) -> f32 {
        (self.body[2] - self.body[0]).max(0.0)
    }
    pub fn height(&self) -> f32 {
        (self.body[3] - self.body[1]).max(0.0)
    }
    pub(super) fn update_bars(&mut self, count: usize) {
        self.bars.clear();
        self.bars.extend(scroll::list_bars(
            self.rect,
            self.body,
            [self.columns.total, count as f32 * self.columns.row_height],
            [self.x.position, self.y.position],
            self.scale(),
        ));
    }
    fn row_index(&self, y: f32) -> usize {
        ((y - self.body[1] + self.y.position) / self.columns.row_height).floor() as usize
    }
    /// Model position under a client y (None on a group header or past the end).
    fn position_at(&self, y: f32) -> Option<usize> {
        let row = self.row_index(y);
        match self.row_kind(row) {
            RowKind::Item(p) if row < self.count => Some(p),
            _ => None,
        }
    }
    pub fn row_at(&self, model: &FolderModel, x: f32, y: f32) -> Option<u32> {
        if !self.in_body(x, y) {
            return None;
        }
        model.indices.get(self.position_at(y)?).copied()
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
    /// Left edge of a column on screen (physical px).
    pub(super) fn column_left(&self, column: Column) -> f32 {
        self.rect[0] + self.columns.start(column) - self.x.position
    }
    fn draw_tree_error(&self, model: &FolderModel, frame: &Frame<'_>) {
        let Some((id, _, Some(text))) = &self.tree_error else {
            return;
        };
        let Some(position) = model.position(*id) else {
            return;
        };
        let s = self.scale();
        let top = self.body[1] + (self.row_of(position) + 1) as f32 * self.columns.row_height
            - self.y.position;
        let left = self.column_left(Column::Name) + indent(model.depth(position)) * s;
        crate::views::tree::draw_error(frame, text, left / s, top / s);
    }
    /// Group header row (03 §8): layer-2 background, "name (count)" in the header
    /// style; it does not scroll horizontally.
    fn draw_group_header(&self, frame: &Frame<'_>, group: usize, top: f32) {
        let scale = self.scale();
        let dip = |r: [f32; 4]| r.map(|v| v / scale);
        let bottom = top + self.columns.row_height;
        frame.fill(
            dip([self.body[0], top, self.body[2], bottom]),
            crate::theme::palette().bg_layer2.rgb,
        );
        if let Some(Some(text)) = self.group_layouts.get(group) {
            frame.text_layout(
                text,
                dip([
                    self.body[0] + CELL_PAD * scale,
                    top,
                    self.body[2] - CELL_PAD * scale,
                    bottom,
                ]),
                crate::theme::palette().text_secondary.rgb,
                1.0,
            );
        }
    }
}

impl View for Details {
    fn group_header_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.in_body(x, y) {
            return None;
        }
        match self.row_kind(self.row_index(y)) {
            RowKind::Header(index) => Some(index),
            RowKind::Item(_) => None,
        }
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
        if p >= m.indices.len() || !self.columns.shows(Column::Name) {
            return None;
        }
        let top = self.body[1] + self.row_of(p) as f32 * self.columns.row_height - self.y.position;
        let left = self.column_left(Column::Name);
        self.checkboxes.rect(
            [
                left,
                top,
                left + self.columns.width(Column::Name),
                top + self.columns.row_height,
            ],
            self.scale(),
            self.metrics,
            false,
        )
    }
    fn checkbox_header_rect(&self) -> Option<[f32; 4]> {
        if !self.columns.shows(Column::Name) {
            return None;
        }
        let left = self.column_left(Column::Name);
        self.checkboxes.rect(
            [
                left,
                self.rect[1],
                left + self.columns.width(Column::Name),
                self.body[1],
            ],
            self.scale(),
            self.metrics,
            false,
        )
    }
    fn rename_box(&self, model: &FolderModel, id: u32) -> Option<crate::views::RenameBox> {
        let p = model.position(id)?;
        let s = self.scale();
        let top = self.body[1] + self.row_of(p) as f32 * self.columns.row_height - self.y.position;
        let x = self.body[0] + self.columns.start(Column::Name) - self.x.position;
        let right = (x + self.columns.width(Column::Name)).min(self.body[2]);
        let left = x + (self.checkboxes.inset(self.metrics) + name_inset(model.depth(p))) * s;
        let (left, right) = if self.columns.shows(Column::Name) && right > left.max(self.body[0]) {
            (left, right)
        } else {
            (self.body[0], self.body[2])
        };
        crate::views::RenameBox::clipped(
            [left, top, right, top + self.columns.row_height],
            self.body,
            self.metrics.item_font,
            6.0 * s,
            false,
        )
    }
    fn marquee_enabled(&self) -> bool {
        true
    }
    fn scroll_offset(&self) -> [f32; 2] {
        [self.x.position, self.y.position]
    }
    fn cell_rect(&self, m: &FolderModel, p: usize) -> Option<[f32; 4]> {
        (p < m.indices.len()).then(|| {
            let top = self.row_of(p) as f32 * self.columns.row_height;
            [0.0, top, self.columns.total, top + self.columns.row_height]
        })
    }
    fn marquee_cells(&self, m: &FolderModel, r: [f32; 4]) -> crate::views::marquee::Cells {
        use crate::views::marquee::{axis_range, Cells};
        let mut out = Cells::default();
        if r[2] <= 0.0 || r[0] >= self.columns.total {
            return out;
        }
        for row in axis_range(r[1], r[3], 0.0, self.columns.row_height, self.count) {
            if let RowKind::Item(p) = self.row_kind(row) {
                if let Some(cell) = self.cell_rect(m, p) {
                    out.visit(p, cell, r);
                }
            }
        }
        out
    }
    fn content_hit(&self, m: &FolderModel, x: f32, y: f32) -> bool {
        let Some(id) = self.row_at(m, x, y) else {
            return false;
        };
        if !self.columns.shows(Column::Name) {
            return false;
        }
        let s = self.dpi as f32 / 96.0;
        let row = self.row_index(y);
        let depth = self.position_at(y).map_or(0, |p| m.depth(p));
        let top = self.body[1] + row as f32 * self.columns.row_height - self.y.position;
        let left = self.column_left(Column::Name);
        let px = crate::views::image::small_icon_dip(self.metrics) * s;
        let iy = (top + (self.columns.row_height - px) * 0.5).round();
        let ix = left
            + (self.checkboxes.inset(self.metrics) + indent(depth) + TREE_BUTTON + ICON_OFFSET) * s;
        if scroll::contains([ix, iy, ix + px, iy + px], x, y) {
            return true;
        }
        let Some(CellText::Layout(text)) =
            self.cache.get(&id).map(|c| &c.cells[Column::Name.index()])
        else {
            return false;
        };
        let mut r = crate::views::marquee::translated(
            text.bounds(),
            [
                left + (self.checkboxes.inset(self.metrics) + name_inset(depth)) * s,
                top,
            ],
            s,
        );
        r[2] = r[2].min(left + self.columns.width(Column::Name) - CELL_PAD * s);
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
        self.relayout(self.count);
    }
    fn refresh(&mut self, model: &FolderModel) {
        self.catch_up(model);
        self.relayout(self.count);
    }
    fn remap_search(&mut self, model: &FolderModel, remap: &dyn Fn(u32) -> Option<u32>) {
        if self.seen[1] + 1 == model.text_generation && model.groups.is_empty() {
            self.cache = std::mem::take(&mut self.cache)
                .into_iter()
                .filter_map(|(id, mut row)| {
                    let next = remap(id)?;
                    row.position = model.position(next)?;
                    Some((next, row))
                })
                .collect();
            self.hover = self.hover.and_then(remap);
            self.seen[1] = model.text_generation;
            self.seen[3] = model.row_text_generation();
            self.message_layout = None;
        }
        self.refresh(model);
    }
    fn body(&self) -> [f32; 4] {
        self.body
    }
    fn visible_range(&self, model: &FolderModel) -> std::ops::Range<usize> {
        let rows = self.visible_rows();
        if rows.is_empty() {
            return 0..0;
        }
        let start = match self.row_kind(rows.start) {
            RowKind::Header(g) => self.group_starts[g],
            RowKind::Item(p) => p,
        };
        let end = match self.row_kind(rows.end - 1) {
            RowKind::Header(g) => self.group_starts[g],
            RowKind::Item(p) => p + 1,
        };
        let len = model.indices.len();
        let start = start.min(len);
        start..end.clamp(start, len)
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
        axis.wheel(target, delta, now, max);
        self.update_bars(self.count);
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
    fn reset_scroll_after_sort(&mut self, model: &FolderModel) {
        // Jumping to the current offset stops horizontal motion in place.
        self.x.jump(self.x.position, self.max_x());
        self.set_scroll(model, 0.0);
    }
    fn shift_scroll(&mut self, model: &FolderModel, delta: f32) {
        self.sync(model);
        self.y
            .shift(delta * self.dpi.max(96) as f32 / 96.0, self.max_y());
        self.update_bars(self.count);
    }
    fn ensure_focus_visible(&mut self, model: &FolderModel) {
        self.sync(model);
        if let Some(index) = model.focus_position() {
            let target = scroll::keep_visible(
                self.y.position,
                self.height(),
                self.columns.row_height,
                self.row_of(index),
                self.count,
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
        let scale = self.scale();
        let hover = model.panel.hit_retry(x / scale, y / scale);
        let changed = std::mem::replace(&mut model.panel.hovered, hover) != hover;
        if self.header_drag.is_some() {
            return self.header_move(x, y) | changed;
        }
        let divider = self.divider_hit(x, y);
        let checkbox_hover = crate::views::checkbox::hit(self.checkbox_header_rect(), x, y);
        let changed = changed
            | (std::mem::replace(&mut self.divider_hover, divider) != divider)
            | (std::mem::replace(&mut self.checkbox_header_hover, checkbox_hover)
                != checkbox_hover);
        if model.panel.page(model.display_count()) != Page::Rows {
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
            self.position_at(y)
                .and_then(|p| model.indices.get(p).copied())
        } else {
            None
        };
        (std::mem::replace(&mut self.hover, hover) != hover) | changed
    }
    fn pointer_down(&mut self, model: &mut FolderModel, x: f32, y: f32) -> PointerDown {
        self.sync(model);
        self.pressed = self.row_at(model, x, y);
        let scale = self.scale();
        if self.in_header(x, y) {
            return self.header_press(x, y);
        }
        if model.panel.page(model.display_count()) != Page::Rows {
            model.panel.pressed = model.panel.hit_retry(x / scale, y / scale);
            return PointerDown {
                capture: model.panel.pressed,
                sort: None,
            };
        }
        for bar in &self.bars {
            let direction = match bar.press(x, y) {
                None => continue,
                Some(scroll::BarPress::Grab(grab)) => {
                    self.drag = Some(Drag {
                        horizontal: bar.horizontal,
                        grab,
                    });
                    return PointerDown {
                        capture: true,
                        sort: None,
                    };
                }
                Some(scroll::BarPress::Page(direction)) => direction,
            };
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
        PointerDown::default()
    }
    fn release(&mut self) {
        self.pressed = None;
        self.drag = None;
        // Capture lost mid header drag: a resize keeps its width, a reorder cancels.
        self.header_cancel();
    }
    fn clear_hover(&mut self) -> bool {
        self.hover.take().is_some()
            | self.divider_hover.take().is_some()
            | self.pressed.take().is_some()
            | std::mem::take(&mut self.checkbox_header_hover)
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
        self.layouts_created += self.checkboxes.prepare(engine, self.metrics, self.dpi)?;
        if let Some(column) = self.autofit.take() {
            self.apply_autofit(model, engine, date, separator, column)?;
            self.sync(model);
        }
        let scale = self.dpi as f32 / 96.0;
        let row = self.columns.row_height / scale;
        let row_dip = row;
        // Zoom 0 keeps the formats' own sizes (no per-layout override).
        let zoomed = self.metrics.zoom != 0.0;
        let name_size = zoomed.then_some(self.metrics.item_font);
        let secondary_size = zoomed.then_some(self.metrics.secondary_font);
        if self.headers.is_empty() {
            self.prepare_headers(model, engine, row)?;
        }
        if self.chevrons.is_none() && model.tree_enabled() {
            let glyph = |c: u16| {
                engine.layout_sized(&[c], TREE_BUTTON, row, TextStyle::Icon, false, Some(9.0))
            };
            self.chevrons = Some([glyph(0xE76C)?, glyph(0xE70D)?]);
            self.layouts_created += 2;
        }
        if let Some((_, message, layout @ None)) = &mut self.tree_error {
            let text: Vec<u16> = message.encode_utf16().collect();
            *layout = Some(engine.layout_wrapped(&text, 340.0, 80.0, 12.0, 4, false)?);
            self.layouts_created += 1;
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
        if std::mem::take(&mut self.order_changed) && !self.cache.is_empty() {
            // Focus scrolling has settled. Remap only the retained viewport,
            // avoiding a full listing scan per cached ID on large folders.
            for position in keep.start..keep.end.min(model.indices.len()) {
                if let Some(row) = self.cache.get_mut(&model.indices[position]) {
                    row.position = position;
                }
            }
        }
        self.cache.retain(|id, r| {
            keep.contains(&r.position) && model.indices.get(r.position) == Some(id)
        });
        if model.listing.is_none() {
            return Ok(());
        }
        if self.group_layouts.len() != model.groups.len() {
            self.group_layouts = vec![None; model.groups.len()];
        }
        for row in self.visible_rows() {
            if let RowKind::Header(g) = self.row_kind(row) {
                if self.group_layouts[g].is_none() {
                    let text: Vec<u16> = model.group_heading(g).encode_utf16().collect();
                    self.group_layouts[g] = Some(engine.layout_sized(
                        &text,
                        (self.width() / scale - 2.0 * CELL_PAD).max(1.0),
                        row_dip,
                        TextStyle::Header,
                        false,
                        Some(11. + self.metrics.zoom),
                    )?);
                    self.layouts_created += 1;
                }
            }
        }
        let visible = self.columns.visible.clone();
        for position in range {
            let id = model.indices[position];
            let Some(entry) = model.entry(id) else {
                continue;
            };
            let depth = model.depth(position);
            let cached = self.cache.entry(id).or_insert_with(|| CachedRow {
                position,
                cells: std::array::from_fn(|_| CellText::Pending),
                folder_size_text: None,
                chevron: (model.tree_enabled() && entry.is_dir()).then(|| model.is_expanded(id)),
                depth,
            });
            cached.position = position;
            for &column in &visible {
                let i = column.index();
                let folder_text =
                    (column == Column::Size && entry.is_dir()).then(|| folder_size_text(model, id));
                if let Some(text) = folder_text {
                    if cached.folder_size_text.as_deref() != Some(text) {
                        cached.folder_size_text = Some(text.into());
                        cached.cells[i] = CellText::Pending;
                    }
                }
                if !matches!(cached.cells[i], CellText::Pending) {
                    continue;
                }
                let text = match folder_text {
                    Some(text) => text.encode_utf16().collect(),
                    None => cell_text(model, id, entry, column, date, separator),
                };
                if text.is_empty() {
                    cached.cells[i] = CellText::Empty;
                    continue;
                }
                let name = column == Column::Name;
                let inset = if name {
                    self.checkboxes.inset(self.metrics) + name_inset(depth)
                } else {
                    CELL_PAD
                } + CELL_PAD;
                let (style, size) = if name {
                    (TextStyle::Name, name_size)
                } else {
                    (TextStyle::Secondary, secondary_size)
                };
                let cell = engine.layout_sized(
                    &text,
                    self.columns.width(column) / scale - inset,
                    row,
                    style,
                    column == Column::Size,
                    size,
                )?;
                if column == Column::Git {
                    cell.style_span(0..text.len(), true, false, false, true, false)?;
                }
                cached.cells[i] = CellText::Layout(cell);
                self.layouts_created += 1;
            }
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
        let scale = self.dpi as f32 / 96.0;
        let dip = |r: [f32; 4]| r.map(|v| v / scale);
        let rows = model.panel.page(model.display_count()) == Page::Rows;
        let zebra = crate::theme::zebra_enabled();
        frame.fill(dip(self.rect), palette.content.rgb);
        frame.clip(dip(self.body));
        if model.listing.is_some() && rows {
            let name = self.columns.shows(Column::Name);
            for row in self.visible_rows() {
                let top =
                    (self.body[1] + row as f32 * self.columns.row_height - self.y.position).round();
                let position = match self.row_kind(row) {
                    RowKind::Item(p) if p < model.indices.len() => p,
                    RowKind::Item(_) => continue,
                    RowKind::Header(g) => {
                        self.draw_group_header(frame, g, top);
                        continue;
                    }
                };
                let id = model.indices[position];
                let Some(entry) = model.entry(id) else {
                    continue;
                };
                let depth = model.depth(position);
                let selected = model.selection.selected.contains(&id)
                    || palette.is_high_contrast && target.is_some_and(|(_, row)| row == id);
                let row_ink = crate::pane::selection::row_text_with(
                    &palette,
                    selected,
                    self.hover == Some(id),
                );
                let base = if zebra && position % 2 == 1 {
                    palette.zebra.rgb
                } else {
                    palette.content.rgb
                };
                let bg = super::selection::row_background_pressed_with(
                    &palette,
                    base,
                    self.hover == Some(id),
                    selected,
                    self.pressed == Some(id),
                );
                let row_rect = dip([
                    self.body[0],
                    top,
                    self.body[2],
                    top + self.columns.row_height,
                ]);
                super::selection::draw_row(frame, row_rect, base, bg, palette.content.rgb);
                if name {
                    let name_left = self.column_left(Column::Name)
                        + (self.checkboxes.inset(self.metrics) + indent(depth)) * scale;
                    if let Some(r) = self.checkbox_rect(model, position) {
                        self.checkboxes.draw(
                            frame,
                            dip(r),
                            if model.selection.selected.contains(&id) {
                                crate::views::checkbox::Header::All
                            } else {
                                crate::views::checkbox::Header::None
                            },
                            crate::controls::Visual {
                                hover: self.hover == Some(id),
                                pressed: self.pressed == Some(id),
                                focused: focus && model.selection.focus == Some(id),
                            },
                            true,
                        );
                    }
                    if let (Some(Some(expanded)), Some(glyphs)) =
                        (self.cache.get(&id).map(|r| r.chevron), &self.chevrons)
                    {
                        frame.text_layout(
                            &glyphs[usize::from(expanded)],
                            dip([
                                name_left + 5.0 * scale,
                                top,
                                name_left + TREE_BUTTON * scale,
                                top + self.columns.row_height,
                            ]),
                            if palette.is_high_contrast {
                                row_ink
                            } else {
                                palette.text_secondary.rgb
                            },
                            1.0,
                        );
                    }
                    let px = crate::views::image::small_icon_dip(self.metrics) * scale;
                    let x = (name_left + (TREE_BUTTON + ICON_OFFSET) * scale).round();
                    let y = (top + (self.columns.row_height - px) * 0.5).round();
                    crate::views::image::draw_entry_icon(
                        frame,
                        dip([x, y, x + px, y + px]),
                        crate::views::image::Fit::Fill,
                        model,
                        id,
                        (model.is_expanded(id), row_ink, model.opacity_of(id, entry)),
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
                        model
                            .cloud_state(id)
                            .filter(|_| !self.columns.shows(Column::CloudStatus)),
                        None,
                        model.opacity_of(id, entry),
                    );
                }
                if self.columns.shows(Column::CloudStatus) {
                    if let Some(state) = model.cloud_state(id) {
                        let left = self.column_left(Column::CloudStatus) / scale + CELL_PAD;
                        let middle = (top + self.columns.row_height * 0.5) / scale;
                        crate::views::image::draw_cloud(
                            frame,
                            [left, middle - 6., left + 12., middle + 6.],
                            state,
                            false,
                            model.opacity_of(id, entry),
                        );
                    }
                }
                if let Some(row) = self.cache.get(&id) {
                    for &column in &self.columns.visible {
                        let CellText::Layout(cell) = &row.cells[column.index()] else {
                            continue;
                        };
                        let left = self.column_left(column);
                        let primary = column == Column::Name;
                        let inset = if primary {
                            self.checkboxes.inset(self.metrics) + name_inset(row.depth)
                        } else {
                            CELL_PAD
                        } * scale;
                        frame.text_layout(
                            cell,
                            dip([
                                left + inset,
                                top,
                                left + self.columns.width(column) - CELL_PAD * scale,
                                top + self.columns.row_height,
                            ]),
                            if column == Column::Git {
                                crate::theme::badges::git(model.git_state(id).unwrap_or_default())
                            } else if primary {
                                row_ink
                            } else {
                                if palette.is_high_contrast {
                                    row_ink
                                } else {
                                    palette.text_secondary.rgb
                                }
                            },
                            model.opacity_of(id, entry),
                        );
                    }
                }
                if self.columns.shows(Column::Size)
                    && crate::anim::enabled()
                    && entry.is_dir()
                    && !model.folder_sizes.contains_key(&id)
                    && model.folder_sizes_pending.contains(&id)
                {
                    let left = self.column_left(Column::Size) / scale + CELL_PAD;
                    let right = (self.column_left(Column::Size) + self.columns.width(Column::Size))
                        / scale
                        - CELL_PAD;
                    if right - left >= 12.0 {
                        let mid_y = (top + self.columns.row_height * 0.5) / scale;
                        let color = if palette.is_high_contrast {
                            row_ink
                        } else {
                            palette.text_secondary.rgb
                        };
                        frame.spinner_sized(
                            [right - 6.0, mid_y],
                            4.5,
                            1.15,
                            model.folder_size_phase,
                            oriel_render::Paint {
                                rgb: color,
                                opacity: model.opacity_of(id, entry),
                            },
                        );
                    }
                }
                if focus && model.selection.focus == Some(id) {
                    crate::pane::selection::draw_focus_with(
                        &palette,
                        frame,
                        super::selection::row_rect(row_rect),
                    );
                }
                crate::views::tag_marker::draw(frame, row_rect, model, id);
            }
        }
        model.panel.draw(frame, focus);
        self.draw_tree_error(model, frame);
        frame.unclip();
        self.draw_header(model, frame);
        for bar in self.bars.iter().filter(|_| rows) {
            bar.draw(frame, &palette, scale);
        }
        if focus && model.selection.focus.is_none() {
            let mut r = dip(self.rect);
            r[0] += 2.0;
            r[1] += 2.0;
            r[2] -= 2.0;
            r[3] -= 2.0;
            frame.rounded_outline(r, crate::theme::metrics::ROW_RADIUS, 1., palette.accent.rgb);
        }
    }
}

#[test]
fn cloud_status_change_clears_cached_cells_and_pending_header_work() {
    let mut pane = crate::views::testing::Harness::details(&crate::strings::EN);
    pane.layout([0., 0., 350., 400.], 96);
    pane.set_listing(std::sync::Arc::new(oriel_fs::FolderListing {
        entries: vec![Entry::new("item".encode_utf16().collect(), 0, 0, 0).unwrap()],
        directory_mtime: 0,
        timings: Default::default(),
    }));
    let d = &mut pane.v;
    pane.m.cloud_folder = true;
    let engine = TextEngine::new().unwrap();
    d.prepare(&pane.m, &engine, &|_| "date".into(), ",")
        .unwrap();
    assert!(d.headers.iter().any(|(c, _)| *c == Column::CloudStatus));
    assert!(!d.cache.is_empty());
    d.horizontal_key(true);
    assert!(d.x.position > 0.);
    d.request_autofit(Column::CloudStatus);
    pane.m.cloud_folder = false;
    d.sync(&pane.m);
    assert!(d.headers.is_empty() && d.cache.is_empty());
    assert!(d.autofit.is_none());
    assert!(d.max_x() > 0.);
    assert_eq!((d.x.position, d.x.target), (0., 0.));
    assert!(!d.take_prefs_dirty());
}

#[cfg(test)]
fn folder_model() -> FolderModel {
    let mut model = FolderModel::new(&crate::strings::EN);
    let entry = Entry::new("Projects".encode_utf16().collect(), 16, 0, 0).unwrap();
    model.set_listing(std::sync::Arc::new(oriel_fs::FolderListing {
        entries: vec![entry],
        directory_mtime: 0,
        timings: Default::default(),
    }));
    model
}

#[cfg(test)]
mod column_fit_tests {
    use super::*;

    #[test]
    fn narrow_columns_share_geometry_and_restore_without_saving() {
        let mut pane = crate::views::testing::Harness::details(&crate::strings::EN);
        pane.m = folder_model();
        for frozen in [false, true] {
            if frozen {
                pane.v
                    .prefs
                    .borrow_mut()
                    .prefs
                    .set_width(Column::Name, 320.);
            }
            let prefs = pane.v.prefs.borrow().prefs.clone();
            let generation = pane.v.prefs.borrow().generation;
            let wide = [17., 0., 1450., 400.];
            pane.layout(wide, 120);
            let original = pane.v.columns.clone();
            for width in [800., 700.3, 540., 400.] {
                pane.layout([17., 0., 17. + width, 400.], 120);
                let d = &pane.v;
                assert_eq!(d.max_x(), (488. - width).max(0.));
                let mut left = 17.;
                for &column in &d.columns.visible {
                    assert_eq!(d.column_left(column), left);
                    left += d.columns.width(column);
                    if left < d.body[2] {
                        assert_eq!(d.divider_hit(left, 10.), Some(column));
                    }
                    left += d.columns.gap;
                }
                let cell = d.cell_rect(&pane.m, 0).unwrap();
                assert_eq!(cell[2] - cell[0], d.columns.total);
                assert_eq!(left - d.columns.gap - 17., d.columns.total);
            }
            pane.layout(wide, 120);
            assert_eq!(pane.v.columns, original);
            assert_eq!(pane.v.prefs.borrow().prefs, prefs);
            assert_eq!(pane.v.prefs.borrow().generation, generation);
            assert!(!pane.v.take_prefs_dirty());
        }
    }

    #[test]
    fn either_scrollbar_can_make_the_other_necessary_at_minimum_width() {
        let mut pane = crate::views::testing::Harness::details(&crate::strings::EN);
        pane.m = folder_model();
        let two_rows = 2. * pane.metrics.row;
        pane.layout([0., 0., 388., two_rows], 96);
        assert_eq!((pane.v.max_x(), pane.v.max_y()), (0., 0.));
        pane.layout([0., 0., 387., two_rows], 96);
        assert_eq!((pane.v.max_x(), pane.v.max_y()), (15., 14.));
        pane.layout([0., 0., 388., two_rows - 1.], 96);
        assert_eq!((pane.v.max_x(), pane.v.max_y()), (14., 15.));
    }

    #[test]
    fn cloud_detection_ends_resize_before_laying_out_new_columns() {
        let mut pane = crate::views::testing::Harness::details(&crate::strings::EN);
        pane.layout([0., 0., 700., 400.], 96);
        let d = &mut pane.v;
        let x = d.column_left(Column::Modified) + d.columns.width(Column::Modified);
        assert!(d.header_press(x, 10.).capture);
        d.header_move(x + 12., 10.);
        assert!(d.is_resizing_column());
        assert_eq!(d.max_x(), 12.);
        pane.m.cloud_folder = true;
        d.sync(&pane.m);
        assert!(d.header_drag.is_none());
        let mut prefs = d.prefs.borrow().prefs.clone();
        prefs.cloud_folder = true;
        assert_eq!(d.columns, prefs.layout(700., 96, pane.metrics.row));
        assert_eq!(d.columns.width(Column::CloudStatus), 72.);
        assert_eq!(d.max_x(), 0.);
        assert!(d.take_prefs_dirty());
    }
}

#[cfg(test)]
mod size_loading_tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn one_folder_size_only_shapes_its_cell_and_scroll_only_shapes_new_rows() {
        let mut pane = crate::views::testing::Harness::details(&crate::strings::EN);
        let entries = (0..30)
            .map(|i| {
                let attrs = if i < 2 { 16 } else { 0 };
                Entry::new(format!("item{i}").encode_utf16().collect(), attrs, 40, 0).unwrap()
            })
            .collect();
        pane.set_listing(std::sync::Arc::new(oriel_fs::FolderListing {
            entries,
            directory_mtime: 0,
            timings: Default::default(),
        }));
        pane.layout([0., 0., 850., pane.metrics.row * 6.], 96);
        let engine = TextEngine::new().unwrap();
        let prepare = |v: &mut Details, m: &FolderModel| {
            v.prepare(m, &engine, &|_| "date".into(), ".").unwrap();
        };
        prepare(&mut pane.v, &pane.m);
        assert!(pane.v.visible_range(&pane.m).contains(&2));
        assert!(pane.m.set_folder_sizes_pending(HashSet::from([0, 1])));
        prepare(&mut pane.v, &pane.m);
        pane.m.set_folder_size(0, 2048, "2 KB".into());
        prepare(&mut pane.v, &pane.m);
        assert_eq!(pane.v.layouts_created(), 1);

        // Distinct byte counts can format to the same value.
        pane.m.set_folder_size(0, 2050, "2 KB".into());
        prepare(&mut pane.v, &pane.m);
        assert_eq!(pane.v.layouts_created(), 0);

        // A formatting change at the same byte count still replaces the layout.
        pane.m.set_folder_size(0, 2050, "2,0 KB".into());
        prepare(&mut pane.v, &pane.m);
        assert_eq!(pane.v.layouts_created(), 1);
        assert_eq!(pane.v.cache[&0].folder_size_text.as_deref(), Some("2,0 KB"));

        let range = pane.v.visible_range(&pane.m);
        pane.v.set_scroll(&pane.m, pane.metrics.row);
        assert_eq!(pane.v.visible_range(&pane.m).end, range.end + 1);
        let new_id = pane.m.indices[range.end];
        prepare(&mut pane.v, &pane.m);
        let new_row = &pane.v.cache[&new_id];
        let new_layouts = new_row
            .cells
            .iter()
            .filter(|cell| matches!(cell, CellText::Layout(_)))
            .count();
        assert!(new_layouts > 0);
        assert_eq!(pane.v.layouts_created(), new_layouts);
    }

    #[test]
    fn pending_folder_size_uses_spinner_when_animated_and_text_when_reduced_motion() {
        let _language =
            crate::test_language::ProcessLanguage::set(oriel_core::language::Lang::En, false);
        let prev_anim = crate::anim::enabled();
        let mut pane = crate::views::testing::Harness::details(&crate::strings::EN);
        pane.m = folder_model();
        pane.layout([0., 0., 850., 300.], 96);
        let model = &mut pane.m;
        let engine = TextEngine::new().unwrap();
        let date = |_: u64| String::new();
        let check_cell = |details: &mut Details, model: &FolderModel, expected: &str| {
            let entry = model.entry(0).unwrap();
            let text = cell_text(model, 0, entry, Column::Size, &date, ".");
            assert_eq!(String::from_utf16(&text).unwrap(), expected);
            details.prepare(model, &engine, &date, ".").unwrap();
            let row = &details.cache[&0];
            assert_eq!(row.folder_size_text.as_deref(), Some(expected));
            assert_eq!(
                matches!(row.cells[Column::Size.index()], CellText::Layout(_)),
                !expected.is_empty()
            );
        };

        // Pending + animations enabled -> empty text (spinner is drawn directly).
        crate::anim::set_enabled(true);
        assert!(model.set_folder_sizes_pending(HashSet::from([0])));
        check_cell(&mut pane.v, model, "");

        // Pending + reduced motion -> localized "Calculating..." text.
        crate::anim::set_enabled(false);
        check_cell(&mut pane.v, model, model.strings.preview_hash_calculating());

        // Completed size overrides pending and clears pending state.
        model.set_folder_size(0, 2048, "2 KB".into());
        assert!(!model.folder_sizes_pending.contains(&0));
        check_cell(&mut pane.v, model, "2 KB");

        // Clearing the previous result starts a fresh calculation.
        model.folder_sizes.clear();
        assert!(model.set_folder_sizes_pending(HashSet::from([0])));
        check_cell(&mut pane.v, model, model.strings.preview_hash_calculating());
        assert!(model.finish_folder_size_pending(0));
        assert!(!model.folder_sizes_pending.contains(&0));
        check_cell(&mut pane.v, model, "");

        crate::anim::set_enabled(prev_anim);
    }

    #[test]
    fn remapped_folder_row_observes_a_size_that_arrived_between_frames() {
        use crate::pane::model::SearchRows;
        use oriel_fs::FolderListing;
        use std::sync::Arc;

        let mut pane = crate::views::testing::Harness::details(&crate::strings::EN);
        pane.layout([0., 0., 850., 300.], 96);
        let make_rows = |ids: Vec<u32>| {
            let entries = ids
                .iter()
                .map(|id| {
                    Entry::new(vec![*id as u16], if *id == 65 { 16 } else { 0 }, 0, 0).unwrap()
                })
                .collect();
            let paths = ids
                .iter()
                .map(|id| format!("D:/synthetic/{id}").into())
                .collect();
            let listing = Arc::new(FolderListing {
                entries,
                directory_mtime: 0,
                timings: Default::default(),
            });
            SearchRows::new(1, ids, listing, paths, vec!["D:/synthetic".into(); 2])
        };
        let engine = TextEngine::new().unwrap();
        let rows = make_rows(vec![65, 66]);
        pane.m
            .set_search_rows(rows.clone(), rows.order.clone(), true);
        pane.v
            .prepare(&pane.m, &engine, &|_| String::new(), ".")
            .unwrap();
        assert_eq!(pane.v.cache[&0].folder_size_text.as_deref(), Some(""));
        pane.m.set_folder_size(0, 1024, "1 KB".into());

        let rows = make_rows(vec![66, 65]);
        let remap = pane
            .m
            .set_search_rows(rows.clone(), rows.order.clone(), false)
            .unwrap();
        pane.v.remap_search(&pane.m, &|id| remap.row(id));
        pane.v
            .prepare(&pane.m, &engine, &|_| String::new(), ".")
            .unwrap();
        assert_eq!(pane.v.cache[&1].folder_size_text.as_deref(), Some("1 KB"));
        assert!(pane.v.cache[&0].folder_size_text.is_none());
    }
}
