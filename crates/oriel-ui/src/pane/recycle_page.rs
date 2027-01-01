//! Recycle Bin page (04 § 回收站视图, M3.7): pure state — filter then sort (they
//! compose, 91 §04 #14), selection kept by item identity across reloads, columns
//! with draggable dividers, geometry, a visible-row text cache and drawing. DIP
//! throughout; no Win32 (the pane converts physical px and owns the service).
use super::{
    format,
    selection::{row_background, Move, Selection},
};
use crate::{
    strings::Strings,
    theme,
    views::{details::columns::shrink_to_fit, scroll},
};
use oriel_core::view_mode::Metrics;
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
use oriel_shell::{BinItem, BinItemId};
use std::{
    cmp::Ordering,
    collections::{BTreeSet, HashMap},
};

#[cfg(test)]
mod tests;

pub const HEADER_H: f32 = 24.0;
/// Each side of a divider (DIP).
const DIVIDER_HIT: f32 = 3.0;
const CELL_PAD: f32 = 6.0;
// Name fills spare space and gives it up before the other columns shrink.
const SHRINK_ORDER: [Column; 4] = [
    Column::Location,
    Column::Size,
    Column::Type,
    Column::Deleted,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Column {
    Icon,
    Name,
    Location,
    Deleted,
    Size,
    Type,
}
impl Column {
    pub const ALL: [Column; 6] = [
        Column::Icon,
        Column::Name,
        Column::Location,
        Column::Deleted,
        Column::Size,
        Column::Type,
    ];
    pub fn index(self) -> usize {
        self as usize
    }
    /// Default widths (DIP); Name fills the rest.
    pub fn default_width(self) -> f32 {
        match self {
            Column::Icon => 32.0,
            Column::Name => 0.0,
            Column::Location => 200.0,
            Column::Deleted => 200.0,
            Column::Size => 100.0,
            Column::Type => 150.0,
        }
    }
    pub fn min_width(self) -> f32 {
        match self {
            Column::Icon => 32.0,
            Column::Name => 100.0,
            Column::Location | Column::Deleted => 80.0,
            Column::Size | Column::Type => 50.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub column: Column,
    pub ascending: bool,
}
impl Default for Sort {
    /// Newest deletion first (04 § 排序).
    fn default() -> Self {
        Self {
            column: Column::Deleted,
            ascending: false,
        }
    }
}
impl Sort {
    /// Header click: the same column flips, a new column starts ascending.
    pub fn clicked(self, column: Column) -> Self {
        if column == self.column {
            Self {
                column,
                ascending: !self.ascending,
            }
        } else {
            Self {
                column,
                ascending: true,
            }
        }
    }
}

/// The bin's filter rules (04 § 选择、键盘与过滤), case-insensitive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    /// Name ends with this (lower-case, includes the dot).
    Suffix(String),
    /// Name contains this.
    NameContains(String),
    /// Name, original location or type contains this.
    Any(String),
}
impl Filter {
    pub fn parse(text: &str) -> Self {
        let t = text.trim();
        if t.is_empty() {
            return Self::All;
        }
        let lower = t.to_lowercase();
        if let Some(ext) = lower.strip_prefix("ext:") {
            let ext = ext.trim().trim_start_matches('.');
            return if ext.is_empty() {
                Self::All
            } else {
                Self::Suffix(format!(".{ext}"))
            };
        }
        if let Some(ext) = lower
            .strip_prefix("*.")
            .filter(|e| !e.is_empty() && !e.contains('*'))
        {
            return Self::Suffix(format!(".{ext}"));
        }
        if lower.chars().count() > 2 && lower.starts_with('*') && lower.ends_with('*') {
            let inner = lower.trim_matches('*');
            if !inner.is_empty() {
                return Self::NameContains(inner.to_string());
            }
        }
        Self::Any(lower)
    }
    fn matches(&self, k: &Keys) -> bool {
        match self {
            Self::All => true,
            Self::Suffix(s) => k.name.ends_with(s.as_str()),
            Self::NameContains(s) => k.name.contains(s.as_str()),
            Self::Any(s) => {
                k.name.contains(s.as_str())
                    || k.location.contains(s.as_str())
                    || k.kind.contains(s.as_str())
            }
        }
    }
}

/// Lower-cased match / sort keys, computed once per listing.
struct Keys {
    name: String,
    location: String,
    kind: String,
    natural: Box<[u8]>,
}
impl Keys {
    fn new(item: &BinItem) -> Self {
        let wide: Vec<u16> = item.name.encode_utf16().collect();
        Self {
            name: item.name.to_lowercase(),
            location: item.original_folder.to_string_lossy().to_lowercase(),
            kind: item.type_text.to_lowercase(),
            natural: oriel_fs::natural_sort_key(&wide)
                .unwrap_or_else(|_| item.name.to_lowercase().into_bytes().into_boxed_slice()),
        }
    }
}

/// `yyyy-MM-dd HH:mm` (fixed, not locale) from local date-time parts.
pub fn date_text(parts: Option<[u16; 5]>) -> String {
    match parts {
        Some([y, mo, d, h, mi]) => format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}"),
        None => String::new(),
    }
}
/// Size column: folders, unknown and 0 bytes empty; else 1024-based (02 §8.1).
pub fn size_text(item: &BinItem, decimal: &str) -> String {
    match item.size {
        Some(bytes) if bytes > 0 && !item.is_folder => format::short_size(bytes, decimal),
        _ => String::new(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Header(Column),
    /// The divider right of a header cell; dragging resizes `Divider.0`.
    Divider(Column),
    /// View position.
    Row(usize),
    Empty,
}

#[derive(Clone, Debug, PartialEq)]
enum Drag {
    None,
    Scroll {
        horizontal: bool,
        grab: f32,
    },
    Divider {
        column: Column,
        grab: f32,
        start: [f32; 6],
    },
    Marquee {
        /// Content coordinates (y includes the scroll offset).
        anchor: [f32; 2],
        current: [f32; 2],
        base: BTreeSet<u32>,
    },
}

struct RowText {
    cells: [Option<TextLayout>; 6],
}
struct Texts {
    headers: [TextLayout; 6],
    folder: TextLayout,
    file: TextLayout,
    empty_icon: TextLayout,
    empty: TextLayout,
    no_match: TextLayout,
    failed: TextLayout,
}

/// Status-bar numbers (fixes 91 §04 #15: sizes are shown).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub visible: u64,
    pub total: u64,
    pub visible_bytes: u64,
    pub selected: u64,
    pub selected_bytes: u64,
    pub filtered: bool,
}

#[derive(Default)]
struct Layout {
    body: [f32; 4],
    widths: [f32; 6],
    total: f32,
}

pub struct RecyclePage {
    pub(crate) uia_generation: u64,
    pub items: Vec<BinItem>,
    keys: Vec<Keys>,
    /// Item indices after filter then sort.
    pub view: Vec<u32>,
    pub selection: Selection,
    pub sort: Sort,
    filter: Filter,
    pub filter_text: String,
    search_filter: String,
    pub loaded: bool,
    pub failed: bool,
    /// User widths (DIP); Name is computed from the rest.
    widths: [f32; 6],
    shrink_order: [Column; 4],
    layout: Layout,
    bar_width: f32,
    scroll_x: f32,
    /// Content rect (DIP).
    pub rect: [f32; 4],
    pub scroll: f32,
    row_h: f32,
    metrics: Metrics,
    pub hover: Option<u32>,
    drag: Drag,
    /// Local `[y, mo, d, h, mi]` per item, filled by the pane (FILETIME → local).
    pub dates: Vec<Option<[u16; 5]>>,
    decimal: String,
    texts: Option<Texts>,
    texts_sort: Sort,
    rows: HashMap<u32, RowText>,
    /// Column widths the cached row texts were built for.
    rows_widths: [f32; 6],
}
impl Default for RecyclePage {
    fn default() -> Self {
        let metrics = Metrics::new(2.0, 0.0);
        Self {
            uia_generation: 0,
            items: vec![],
            keys: vec![],
            view: vec![],
            selection: Selection::default(),
            sort: Sort::default(),
            filter: Filter::All,
            filter_text: String::new(),
            search_filter: String::new(),
            loaded: false,
            failed: false,
            widths: Column::ALL.map(Column::default_width),
            shrink_order: SHRINK_ORDER,
            layout: Layout::default(),
            bar_width: scroll::bar_thickness(1.0),
            scroll_x: 0.0,
            rect: [0.0; 4],
            scroll: 0.0,
            row_h: metrics.row,
            metrics,
            hover: None,
            drag: Drag::None,
            dates: vec![],
            decimal: ".".into(),
            texts: None,
            texts_sort: Sort::default(),
            rows: HashMap::new(),
            rows_widths: [0.0; 6],
        }
    }
}

impl RecyclePage {
    pub(crate) fn relocalize(&mut self) {
        self.texts = None;
        self.rows.clear();
    }
    /// Fresh state for a bin entry: widths, sort, filter and scroll reset (04: widths
    /// are not persisted); the last listing stays until the new one arrives.
    pub fn reset(&mut self) {
        if crate::window::uia::active() {
            self.uia_generation += 1;
        }
        self.widths = Column::ALL.map(Column::default_width);
        self.shrink_order = SHRINK_ORDER;
        self.scroll_x = 0.0;
        self.sort = Sort::default();
        self.filter = Filter::All;
        self.filter_text.clear();
        self.search_filter.clear();
        self.scroll = 0.0;
        self.hover = None;
        self.drag = Drag::None;
        self.selection = Selection::default();
        self.texts = None;
        self.rows.clear();
        self.refresh_view();
    }
    pub fn set_decimal(&mut self, decimal: &str) {
        if self.decimal != decimal {
            self.decimal = decimal.into();
            self.rows.clear();
        }
    }
    /// A new listing: selection / focus / anchor follow item identity; vanished
    /// items drop out (91 §04 #13 — never name matching).
    pub fn set_items(&mut self, items: Vec<BinItem>, dates: Vec<Option<[u16; 5]>>) {
        let id_of = |i: u32| self.items.get(i as usize).map(|it| it.id.clone());
        let selected: Vec<BinItemId> = self
            .selection
            .selected
            .iter()
            .filter_map(|&i| id_of(i))
            .collect();
        let focus = self.selection.focus.and_then(id_of);
        let anchor = self.selection.anchor.and_then(id_of);
        let index: HashMap<&BinItemId, u32> = items
            .iter()
            .enumerate()
            .map(|(i, it)| (&it.id, i as u32))
            .collect();
        let selection = Selection {
            selected: selected
                .iter()
                .filter_map(|id| index.get(id).copied())
                .collect(),
            focus: focus.as_ref().and_then(|id| index.get(id).copied()),
            anchor: anchor.as_ref().and_then(|id| index.get(id).copied()),
        };
        self.keys = items.iter().map(Keys::new).collect();
        self.dates = dates;
        self.dates.resize(items.len(), None);
        self.items = items;
        self.selection = selection;
        self.loaded = true;
        self.failed = false;
        self.hover = None;
        self.rows.clear();
        self.refresh_view();
    }
    pub fn set_failed(&mut self) {
        self.failed = true;
        self.loaded = true;
    }
    /// Returns true when the filter changed.
    pub fn set_filter(&mut self, text: &str) -> bool {
        let filter = Filter::parse(text);
        self.filter_text = text.into();
        if filter == self.filter {
            return false;
        }
        self.filter = filter;
        self.refresh_view();
        self.scroll = 0.0;
        true
    }
    pub fn filter_active(&self) -> bool {
        self.filter != Filter::All || !self.search_filter.is_empty()
    }
    /// Toolbar search is a literal substring, composed with the inline filter.
    pub fn set_search_filter(&mut self, text: &str) -> bool {
        let text = text.to_lowercase();
        if self.search_filter == text {
            return false;
        }
        self.search_filter = text;
        self.refresh_view();
        self.scroll = 0.0;
        true
    }
    pub fn sort_by(&mut self, column: Column) -> bool {
        if column == Column::Icon {
            return false;
        }
        let previous = std::mem::take(&mut self.view);
        self.sort = self.sort.clicked(column);
        self.refresh_view();
        if previous == self.view {
            return false;
        }
        if self.selection.selected.is_empty() {
            self.selection.focus = self.view.first().copied();
        }
        self.scroll = 0.0;
        self.hover = None;
        true
    }
    /// Filter, then sort; the selection keeps only visible items.
    fn refresh_view(&mut self) {
        if crate::window::uia::active() {
            self.uia_generation += 1;
        }
        let mut view: Vec<u32> = (0..self.items.len() as u32)
            .filter(|&i| self.filter.matches(&self.keys[i as usize]))
            .filter(|&i| {
                self.items[i as usize]
                    .name
                    .to_lowercase()
                    .contains(&self.search_filter)
            })
            .collect();
        let (items, keys, sort) = (&self.items, &self.keys, self.sort);
        view.sort_by(|&a, &b| compare(items, keys, sort, a as usize, b as usize));
        self.view = view;
        self.selection.retain(&self.view);
        self.relayout();
    }
    pub fn selected_ids(&self) -> Vec<BinItemId> {
        self.view
            .iter()
            .filter(|i| self.selection.selected.contains(i))
            .filter_map(|&i| self.items.get(i as usize).map(|it| it.id.clone()))
            .collect()
    }
    pub fn selected_items(&self) -> Vec<&BinItem> {
        self.view
            .iter()
            .filter(|i| self.selection.selected.contains(i))
            .filter_map(|&i| self.items.get(i as usize))
            .collect()
    }
    pub fn status(&self) -> Status {
        let size = |i: &u32| {
            self.items
                .get(*i as usize)
                .filter(|it| !it.is_folder)
                .and_then(|it| it.size)
                .unwrap_or(0)
        };
        Status {
            visible: self.view.len() as u64,
            total: self.items.len() as u64,
            visible_bytes: self.view.iter().map(size).sum(),
            selected: self.selection.selected.len() as u64,
            selected_bytes: self.selection.selected.iter().map(size).sum(),
            filtered: self.filter_active(),
        }
    }

    // ---- geometry -------------------------------------------------------------
    pub fn layout(&mut self, rect: [f32; 4], metrics: Metrics) {
        self.layout_scaled(rect, metrics, 1.0);
    }
    pub(super) fn layout_scaled(&mut self, rect: [f32; 4], metrics: Metrics, scale: f32) {
        if metrics != self.metrics {
            self.metrics = metrics;
            self.row_h = metrics.row;
            self.texts = None;
            self.rows.clear();
        }
        self.rect = rect;
        self.bar_width = scroll::bar_thickness(scale) / scale;
        self.relayout();
    }
    fn fit_columns(&mut self, available: f32) -> ([f32; 6], f32) {
        if matches!(self.drag, Drag::Divider { .. }) {
            let widths = self.layout.widths;
            return (widths, widths.iter().sum());
        }
        let mut widths = self.widths;
        let name = Column::Name.index();
        widths[name] = Column::Name.min_width();
        let total = widths.iter().sum::<f32>();
        if total <= available {
            self.shrink_order = SHRINK_ORDER;
            widths[name] += available - total;
            return (widths, available);
        }
        let minima = self.shrink_order.iter().map(|c| (c.index(), c.min_width()));
        let total = shrink_to_fit(&mut widths, total, available, minima);
        (widths, total)
    }
    fn relayout(&mut self) {
        let [left, top, right, bottom] = self.rect;
        let top = (top + HEADER_H).min(bottom);
        let bar = self.bar_width;
        let body_bottom = |horizontal| (bottom - if horizontal { bar } else { 0.0 }).max(top);
        // Only a divider drag can keep columns wider than their minima when space runs out.
        let minimum = if matches!(self.drag, Drag::Divider { .. }) {
            self.layout.widths.iter().sum::<f32>()
        } else {
            Column::ALL.map(Column::min_width).iter().sum()
        };
        // Either bar can make the other necessary. Reserve the vertical track before fitting.
        let height = body_bottom(minimum > right - left) - top;
        let vertical = self.view.len() as f32 * self.row_h > height;
        let right = (right - if vertical { bar } else { 0.0 }).max(left);
        let width = right - left;
        let (widths, total) = self.fit_columns(width);
        self.layout = Layout {
            body: [left, top, right, body_bottom(total > width)],
            widths,
            total,
        };
        self.clamp_scroll();
    }
    pub fn row_height(&self) -> f32 {
        self.row_h
    }
    pub(crate) fn body(&self) -> [f32; 4] {
        self.layout.body
    }
    fn page_rows(&self) -> usize {
        let b = self.body();
        (((b[3] - b[1]) / self.row_h).floor() as usize).max(1)
    }
    /// Column lefts and widths (DIP, absolute x). Name fills the remainder.
    pub fn columns(&self) -> [(f32, f32); 6] {
        let mut x = self.body()[0] - self.scroll_x;
        self.layout.widths.map(|width| {
            let out = (x, width);
            x += width;
            out
        })
    }
    fn max_x(&self) -> f32 {
        let b = self.body();
        (self.layout.total - (b[2] - b[0])).max(0.0)
    }
    pub fn max_scroll(&self) -> f32 {
        let b = self.body();
        (self.view.len() as f32 * self.row_h - (b[3] - b[1])).max(0.0)
    }
    pub fn clamp_scroll(&mut self) {
        self.scroll_x = self.scroll_x.clamp(0.0, self.max_x());
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }
    fn bars(&self) -> impl Iterator<Item = scroll::Bar> {
        scroll::list_bars(
            self.rect,
            self.body(),
            [self.layout.total, self.view.len() as f32 * self.row_h],
            [self.scroll_x, self.scroll],
            1.0,
        )
    }
    pub fn visible_rows(&self) -> std::ops::Range<usize> {
        let b = self.body();
        scroll::visible_range(self.scroll, b[3] - b[1], self.row_h, self.view.len())
    }
    pub fn row_rect(&self, position: usize) -> [f32; 4] {
        let b = self.body();
        let top = b[1] + position as f32 * self.row_h - self.scroll;
        [b[0], top, b[2], top + self.row_h]
    }
    /// Dividers: right of Name, Location, Date deleted and Size (legacy 4 splitters).
    /// Dragging the one right of Name resizes Location (Name fills).
    fn dividers(&self) -> [(Column, f32); 4] {
        let cols = self.columns();
        [
            Column::Name,
            Column::Location,
            Column::Deleted,
            Column::Size,
        ]
        .map(|c| (c, cols[c.index()].0 + cols[c.index()].1))
    }
    pub fn hit(&self, x: f32, y: f32) -> Hit {
        let b = self.body();
        if x < b[0] || x >= b[2] || y < self.rect[1] || y >= b[3] {
            return Hit::Empty;
        }
        if y < b[1] {
            for (c, edge) in self.dividers() {
                if (x - edge).abs() <= DIVIDER_HIT {
                    return Hit::Divider(c);
                }
            }
            let cols = self.columns();
            return Column::ALL
                .into_iter()
                .find(|c| {
                    let (left, width) = cols[c.index()];
                    x >= left && x < left + width
                })
                .map_or(Hit::Empty, Hit::Header);
        }
        let position = ((y - b[1] + self.scroll) / self.row_h).floor();
        if position >= 0.0 && (position as usize) < self.view.len() {
            Hit::Row(position as usize)
        } else {
            Hit::Empty
        }
    }
    /// True over a divider (the pane shows the resize cursor).
    pub fn over_divider(&self, x: f32, y: f32) -> bool {
        matches!(self.hit(x, y), Hit::Divider(_)) || matches!(self.drag, Drag::Divider { .. })
    }

    // ---- pointer --------------------------------------------------------------
    /// A press; returns true when the pane should capture the pointer (drag).
    pub fn press(&mut self, x: f32, y: f32, ctrl: bool, shift: bool) -> bool {
        for bar in self.bars() {
            let Some(press) = bar.press(x, y) else {
                continue;
            };
            self.hover = None;
            let horizontal = bar.horizontal;
            match press {
                scroll::BarPress::Grab(grab) => {
                    self.drag = Drag::Scroll { horizontal, grab };
                    return true;
                }
                scroll::BarPress::Page(direction) => {
                    let b = self.body();
                    let axis = usize::from(!horizontal);
                    self.scroll_by(horizontal, direction * (b[axis + 2] - b[axis]));
                    return false;
                }
            }
        }
        match self.hit(x, y) {
            Hit::Divider(column) => {
                self.drag = Drag::Divider {
                    column,
                    grab: x,
                    start: self.layout.widths,
                };
                true
            }
            Hit::Header(_) => false,
            Hit::Row(position) => {
                let id = self.view[position];
                self.selection.click(&self.view, id, ctrl, shift);
                false
            }
            Hit::Empty => {
                if !scroll::contains(self.body(), x, y) {
                    return false;
                }
                let base = if ctrl {
                    self.selection.selected.clone().into()
                } else {
                    BTreeSet::new()
                };
                self.selection.empty_click(ctrl);
                let p = [x + self.scroll_x, y + self.scroll];
                self.drag = Drag::Marquee {
                    anchor: p,
                    current: p,
                    base,
                };
                true
            }
        }
    }
    /// Pointer moves (captured or not); returns true when a repaint is needed.
    pub fn pointer(&mut self, x: f32, y: f32) -> bool {
        match &mut self.drag {
            Drag::Scroll { horizontal, grab } => {
                let (horizontal, grab) = (*horizontal, *grab);
                let Some(bar) = self.bars().find(|bar| bar.horizontal == horizontal) else {
                    return false;
                };
                if horizontal {
                    self.scroll_x = bar.drag_offset(x, grab, self.max_x());
                } else {
                    self.scroll = bar.drag_offset(y, grab, self.max_scroll());
                }
                true
            }
            Drag::Divider {
                column,
                grab,
                start,
            } => {
                let (column, grab, start) = (*column, *grab, *start);
                let mut widths = start;
                let delta = x - grab;
                if column == Column::Name {
                    let name = Column::Name.index();
                    let location = Column::Location.index();
                    let delta = delta.clamp(
                        Column::Name.min_width() - start[name],
                        start[location] - Column::Location.min_width(),
                    );
                    widths[name] += delta;
                    widths[location] -= delta;
                } else {
                    widths[column.index()] =
                        (start[column.index()] + delta).max(column.min_width());
                }
                if widths == self.layout.widths {
                    return false;
                }
                self.layout.widths = widths;
                self.relayout();
                true
            }
            Drag::Marquee { current, .. } => {
                *current = [x + self.scroll_x, y + self.scroll];
                self.apply_marquee();
                true
            }
            Drag::None => {
                let hover = match self.hit(x, y) {
                    Hit::Row(p) => self.view.get(p).copied(),
                    _ => None,
                };
                std::mem::replace(&mut self.hover, hover) != hover
            }
        }
    }
    fn apply_marquee(&mut self) {
        let Drag::Marquee {
            anchor,
            current,
            base,
        } = &self.drag
        else {
            return;
        };
        let b = self.body();
        let top = anchor[1].min(current[1]) - b[1];
        let bottom = anchor[1].max(current[1]) - b[1];
        let first = (top / self.row_h).floor().max(0.0) as usize;
        let last = ((bottom / self.row_h).ceil().max(0.0) as usize).min(self.view.len());
        let mut selected = base.clone();
        let right = b[0] + self.layout.total;
        if anchor[0].min(current[0]) < right && anchor[0].max(current[0]) >= b[0] {
            selected.extend(
                self.view
                    .get(first..last.max(first))
                    .unwrap_or(&[])
                    .iter()
                    .copied(),
            );
        }
        let focus = self.view.get(last.saturating_sub(1)).copied();
        self.selection.selected = selected.into();
        if focus.is_some() && last > first {
            self.selection.focus = focus;
        }
    }
    /// The marquee rect on screen (DIP), while dragging.
    pub fn marquee_rect(&self) -> Option<[f32; 4]> {
        let Drag::Marquee {
            anchor, current, ..
        } = &self.drag
        else {
            return None;
        };
        Some([
            anchor[0].min(current[0]) - self.scroll_x,
            anchor[1].min(current[1]) - self.scroll,
            anchor[0].max(current[0]) - self.scroll_x,
            anchor[1].max(current[1]) - self.scroll,
        ])
    }
    pub fn marquee_active(&self) -> bool {
        matches!(self.drag, Drag::Marquee { .. })
    }
    /// Auto-scroll while the marquee pointer is outside the body (`step` DIP).
    pub fn marquee_scroll(&mut self, step: f32) -> bool {
        if !self.marquee_active() || step == 0.0 {
            return false;
        }
        let before = self.scroll;
        self.scroll = (self.scroll + step).clamp(0.0, self.max_scroll());
        let moved = self.scroll - before;
        if let Drag::Marquee { current, .. } = &mut self.drag {
            current[1] += moved;
        }
        self.apply_marquee();
        moved != 0.0
    }
    /// Ends a drag; returns true when it was a divider drag (widths changed).
    pub fn release(&mut self) -> bool {
        let Drag::Divider { column, start, .. } = std::mem::replace(&mut self.drag, Drag::None)
        else {
            return false;
        };
        let target = if column == Column::Name {
            Column::Location
        } else {
            column
        };
        let width = self.layout.widths[target.index()];
        if width != start[target.index()] {
            self.widths[target.index()] = width;
            if let Some(index) = self.shrink_order.iter().position(|&c| c == target) {
                self.shrink_order[index..].rotate_left(1);
            }
        }
        self.relayout();
        true
    }
    pub fn cancel_drag(&mut self) {
        self.release();
    }

    // ---- keyboard / scrolling -----------------------------------------------
    /// Arrow / Home / End / PgUp / PgDn: returns true when handled.
    pub fn move_key(&mut self, vk: u16, ctrl: bool, shift: bool) -> bool {
        let movement = match vk {
            0x26 => Move::Up,
            0x28 => Move::Down,
            0x24 => Move::Home,
            0x23 => Move::End,
            0x21 => Move::PageUp,
            0x22 => Move::PageDown,
            _ => return false,
        };
        let page = self.page_rows();
        self.selection
            .move_focus(&self.view, movement, page, ctrl, shift);
        self.ensure_focus_visible();
        true
    }
    pub fn space(&mut self, ctrl: bool) {
        if self.selection.focus.is_none() {
            if let Some(&first) = self.view.first() {
                self.selection.focus = Some(first);
            }
        }
        self.selection.space(ctrl);
    }
    pub fn select_all(&mut self) {
        self.selection.select_all(&self.view);
    }
    pub fn ensure_focus_visible(&mut self) {
        let Some(position) = self
            .selection
            .focus
            .and_then(|f| self.view.iter().position(|&i| i == f))
        else {
            return;
        };
        let b = self.body();
        self.scroll = scroll::keep_visible(
            self.scroll,
            b[3] - b[1],
            self.row_h,
            position,
            self.view.len(),
        );
    }
    /// Scroll bench step (DIP), clamped.
    pub fn bench_scroll(&mut self, step: f32) {
        self.scroll = (self.scroll + step).clamp(0.0, self.max_scroll());
    }
    pub fn wheel(&mut self, delta: i16, lines: u32) -> bool {
        self.wheel_axis(delta, lines, false)
    }
    pub(super) fn wheel_axis(&mut self, delta: i16, lines: u32, horizontal: bool) -> bool {
        let b = self.body();
        let axis = usize::from(!horizontal);
        let page = b[axis + 2] - b[axis];
        let (offset, maximum) = if horizontal {
            (self.scroll_x, self.max_x())
        } else {
            (self.scroll, self.max_scroll())
        };
        let target = scroll::wheel_target(offset, delta, lines, self.row_h, page, maximum);
        self.scroll_by(horizontal, target - offset)
    }
    pub(crate) fn scroll_by(&mut self, horizontal: bool, step: f32) -> bool {
        let before = (self.scroll_x, self.scroll);
        if horizontal {
            self.scroll_x += step;
        } else {
            self.scroll += step;
        }
        self.clamp_scroll();
        let moved = before != (self.scroll_x, self.scroll);
        if moved {
            self.hover = None;
        }
        moved
    }

    // ---- text / drawing -------------------------------------------------------
    /// Builds header / state texts once and the cells of the visible rows that are
    /// not cached yet (width / zoom / listing changes drop the cache).
    pub fn prepare(&mut self, engine: &TextEngine, strings: &Strings) -> windows::core::Result<()> {
        let zoom = self.metrics.zoom;
        let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let widths = self.layout.widths;
        if self.texts.is_none() || self.texts_sort != self.sort || self.rows_widths != widths {
            let names = strings.bin_headers();
            let headers = Column::ALL.map(|c| {
                let mut label = names[c.index()].to_string();
                if c == self.sort.column {
                    label.push_str(if self.sort.ascending { " ▲" } else { " ▼" });
                }
                engine.layout_sized(
                    &wide(&label),
                    (widths[c.index()] - 2.0 * CELL_PAD).max(1.0),
                    HEADER_H,
                    TextStyle::Header,
                    false,
                    Some(11.0 + zoom),
                )
            });
            let [h0, h1, h2, h3, h4, h5] = headers;
            let glyph = |g: u16, size: f32| {
                engine.layout_sized(
                    &[g],
                    size + 8.0,
                    self.row_h,
                    TextStyle::Icon,
                    false,
                    Some(size),
                )
            };
            let icon = (self.metrics.icon_font - 4.0).max(12.0);
            self.texts = Some(Texts {
                headers: [h0?, h1?, h2?, h3?, h4?, h5?],
                folder: glyph(0xE8B7, icon)?,
                file: glyph(0xE8A5, icon)?,
                empty_icon: engine.layout_sized(
                    &[0xE74D],
                    64.0,
                    64.0,
                    TextStyle::EmptyIcon,
                    false,
                    Some(48.0),
                )?,
                empty: engine.layout_sized(
                    &wide(strings.bin_empty()),
                    400.0,
                    24.0,
                    TextStyle::Message,
                    false,
                    Some(14.0),
                )?,
                no_match: engine.layout_sized(
                    &wide(strings.bin_no_match()),
                    400.0,
                    24.0,
                    TextStyle::Message,
                    false,
                    Some(14.0),
                )?,
                failed: engine.layout_sized(
                    &wide(strings.bin_failed()),
                    400.0,
                    24.0,
                    TextStyle::Message,
                    false,
                    Some(14.0),
                )?,
            });
            self.texts_sort = self.sort;
        }
        if self.rows_widths != widths {
            self.rows.clear();
            self.rows_widths = widths;
        }
        for position in self.visible_rows() {
            let Some(&id) = self.view.get(position) else {
                continue;
            };
            if self.rows.contains_key(&id) {
                continue;
            }
            let Some(item) = self.items.get(id as usize) else {
                continue;
            };
            let date = date_text(self.dates.get(id as usize).copied().flatten());
            let size = size_text(item, &self.decimal);
            let location = item.original_folder.to_string_lossy();
            let cell = |text: &str, c: Column, style: TextStyle, font: f32, trailing: bool| {
                if text.is_empty() {
                    return Ok(None);
                }
                engine
                    .layout_sized(
                        &wide(text),
                        (widths[c.index()] - 2.0 * CELL_PAD).max(1.0),
                        self.row_h,
                        style,
                        trailing,
                        Some(font),
                    )
                    .map(Some)
            };
            let m = self.metrics;
            let cells = [
                None,
                cell(
                    &item.name,
                    Column::Name,
                    TextStyle::Name,
                    m.item_font,
                    false,
                )?,
                cell(
                    &location,
                    Column::Location,
                    TextStyle::Secondary,
                    m.secondary_font,
                    false,
                )?,
                cell(
                    &date,
                    Column::Deleted,
                    TextStyle::Secondary,
                    m.secondary_font,
                    false,
                )?,
                cell(
                    &size,
                    Column::Size,
                    TextStyle::Secondary,
                    m.secondary_font,
                    true,
                )?,
                cell(
                    &item.type_text,
                    Column::Type,
                    TextStyle::Secondary,
                    m.secondary_font,
                    false,
                )?,
            ];
            self.rows.insert(id, RowText { cells });
        }
        // Keep the cache bounded to roughly what can be on screen.
        if self.rows.len() > 512 {
            let visible: std::collections::HashSet<u32> = self
                .visible_rows()
                .filter_map(|p| self.view.get(p).copied())
                .collect();
            self.rows.retain(|id, _| visible.contains(id));
        }
        Ok(())
    }
    /// `focus_cues`: draw the keyboard focus rectangle; `active`: window active.
    pub fn draw(&self, frame: &Frame<'_>, focus_cues: bool, active: bool) {
        let Some(t) = &self.texts else {
            return;
        };
        let r = self.rect;
        let hc = theme::marquee_highlight();
        frame.fill(r, theme::palette().content.rgb);
        frame.clip(r);
        // Header.
        let body = self.body();
        let header = [r[0], r[1], body[2], body[1]];
        frame.clip(header);
        frame.fill(header, theme::palette().content.rgb);
        let cols = self.columns();
        for c in Column::ALL {
            let (left, width) = cols[c.index()];
            frame.text_layout(
                &t.headers[c.index()],
                [
                    left + CELL_PAD,
                    header[1],
                    left + width - CELL_PAD,
                    header[3],
                ],
                crate::theme::palette().text_secondary.rgb,
                1.0,
            );
        }
        for (_, edge) in self.dividers() {
            frame.line(
                [edge - 0.5, header[1] + 4.0],
                [edge - 0.5, header[3] - 4.0],
                theme::palette().border_subtle,
            );
        }
        frame.line(
            [r[0], header[3] - 0.5],
            [r[2], header[3] - 0.5],
            theme::palette().border_subtle,
        );
        frame.unclip();
        frame.clip(body);
        if self.view.is_empty() {
            let text = if self.items.is_empty() {
                if self.failed {
                    Some(&t.failed)
                } else if self.loaded {
                    Some(&t.empty)
                } else {
                    None
                }
            } else {
                Some(&t.no_match)
            };
            if let Some(text) = text {
                let cx = (body[0] + body[2]) * 0.5;
                let cy = (body[1] + body[3]) * 0.5;
                if self.items.is_empty() && self.loaded && !self.failed {
                    frame.text_layout(
                        &t.empty_icon,
                        [cx - 32.0, cy - 64.0, cx + 32.0, cy],
                        crate::theme::palette().text_tertiary.rgb,
                        1.0,
                    );
                }
                frame.text_layout(
                    text,
                    [cx - 200.0, cy + 8.0, cx + 200.0, cy + 32.0],
                    crate::theme::palette().text_secondary.rgb,
                    1.0,
                );
            }
        }
        let zebra = theme::zebra_enabled();
        for position in self.visible_rows() {
            let Some(&id) = self.view.get(position) else {
                continue;
            };
            let row = self.row_rect(position);
            let base = if zebra && position % 2 == 1 {
                theme::palette().zebra.rgb
            } else {
                theme::palette().content.rgb
            };
            let selected = self.selection.selected.contains(&id);
            let bg = match hc {
                Some(highlight) if selected => highlight,
                _ => row_background(base, self.hover == Some(id), selected, active),
            };
            super::selection::draw_row(frame, row, base, bg, theme::palette().content.rgb);
            if focus_cues && self.selection.focus == Some(id) {
                super::selection::draw_focus(frame, super::selection::row_rect(row));
            }
            let Some(item) = self.items.get(id as usize) else {
                continue;
            };
            let (icon_left, icon_w) = cols[Column::Icon.index()];
            let glyph = if item.is_folder { &t.folder } else { &t.file };
            frame.text_layout(
                glyph,
                [icon_left + 6.0, row[1], icon_left + icon_w, row[3]],
                if theme::palette().is_high_contrast {
                    theme::palette()
                        .row_text(selected, self.hover == Some(id))
                        .rgb
                } else if item.is_folder {
                    crate::theme::palette().tab_folder_icon.rgb
                } else {
                    crate::theme::palette().text_secondary.rgb
                },
                1.0,
            );
            if let Some(text) = self.rows.get(&id) {
                for c in &Column::ALL[1..] {
                    if let Some(layout) = &text.cells[c.index()] {
                        let (left, width) = cols[c.index()];
                        let color = if theme::palette().is_high_contrast {
                            theme::palette()
                                .row_text(selected, self.hover == Some(id))
                                .rgb
                        } else if *c == Column::Name {
                            theme::palette().text_primary.rgb
                        } else {
                            crate::theme::palette().text_secondary.rgb
                        };
                        frame.text_layout(
                            layout,
                            [left + CELL_PAD, row[1], left + width - CELL_PAD, row[3]],
                            color,
                            1.0,
                        );
                    }
                }
            }
        }
        if let Some(m) = self.marquee_rect() {
            frame.selection_rect(
                m,
                hc.unwrap_or(crate::theme::palette().accent.rgb),
                hc.is_some(),
            );
        }
        frame.unclip();
        let palette = theme::palette();
        for bar in self.bars() {
            bar.draw(frame, &palette, 1.0);
        }
        frame.unclip();
    }
}

fn compare(items: &[BinItem], keys: &[Keys], sort: Sort, a: usize, b: usize) -> Ordering {
    let (ia, ib) = (&items[a], &items[b]);
    let (ka, kb) = (&keys[a], &keys[b]);
    let primary = match sort.column {
        Column::Name | Column::Icon => ka.natural.cmp(&kb.natural),
        Column::Location => ka.location.cmp(&kb.location),
        Column::Type => ka.kind.cmp(&kb.kind),
        Column::Deleted => ia.deleted.cmp(&ib.deleted),
        Column::Size => size_key(ia).cmp(&size_key(ib)),
    };
    let primary = if sort.ascending {
        primary
    } else {
        primary.reverse()
    };
    // Ties: newest deletion first, then name.
    primary
        .then_with(|| ib.deleted.cmp(&ia.deleted))
        .then_with(|| ka.natural.cmp(&kb.natural))
        .then_with(|| a.cmp(&b))
}
/// None (folders / unknown) < 0 < n.
fn size_key(item: &BinItem) -> Option<u64> {
    if item.is_folder {
        None
    } else {
        item.size
    }
}
