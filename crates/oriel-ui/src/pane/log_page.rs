//! Action Log page for the dedicated tool window.
//! All geometry is DIP; reads and clears go through the window's ActionLog worker.
use crate::{strings::Strings, theme};
use oriel_ops::action_log::{LogEntry, Timestamp};
use oriel_render::{DisplayList, DrawCmd, Frame, TextEngine, TextLayout, TextStyle};
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

/// The page shows the newest 100 entries (the store keeps 1000).
pub const ENTRY_LIMIT: usize = 100;
pub(crate) const TITLE_H: f32 = 40.0;
pub(crate) const SIDEBAR_W: f32 = 200.0;
const ITEM_H: f32 = 32.0;
const ITEM_GAP: f32 = 4.0;
const SIDEBAR_PAD: f32 = 8.0;
const SEPARATOR_MARGIN: f32 = 12.0;
/// List padding (16,8) and entry header padding (16,10) around a 20 DIP line.
const LIST_PAD_X: f32 = 16.0;
const LIST_PAD_Y: f32 = 8.0;
const ENTRY_PAD_X: f32 = 16.0;
pub(crate) const HEADER_H: f32 = 40.0;
const DETAIL_INDENT: f32 = 52.0;
const DETAIL_LINE: f32 = 18.0;
const DETAIL_GAP: f32 = 3.0;
const OPEN_H: f32 = 22.0;
const OPEN_MAX_W: f32 = 350.0;
const DETAIL_BOTTOM: f32 = 10.0;
const MAX_SOURCES: usize = 20;
const EXPAND_W: f32 = 30.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Copy,
    Move,
    Delete,
    Rename,
    Errors,
}
impl Filter {
    pub const ALL: [Filter; 6] = [
        Filter::All,
        Filter::Copy,
        Filter::Move,
        Filter::Delete,
        Filter::Rename,
        Filter::Errors,
    ];
    /// Exact `OperationType` match ("Rename" never includes "BatchRename");
    /// Errors = every failed entry.
    pub fn matches(self, entry: &LogEntry) -> bool {
        match self {
            Filter::All => true,
            Filter::Errors => !entry.success,
            Filter::Copy => entry.operation == "Copy",
            Filter::Move => entry.operation == "Move",
            Filter::Delete => entry.operation == "Delete",
            Filter::Rename => entry.operation == "Rename",
        }
    }
    fn index(self) -> usize {
        Filter::ALL.iter().position(|&f| f == self).unwrap_or(0)
    }
    fn glyph(self) -> u16 {
        match self {
            Filter::All => 0xE71C,
            Filter::Copy => 0xE8C8,
            Filter::Move => 0xE8DE,
            Filter::Delete => 0xE74D,
            Filter::Rename => 0xE8AC,
            Filter::Errors => 0xE783,
        }
    }
}

/// Operation glyph (Segoe Fluent Icons / MDL2), legacy map.
pub fn operation_glyph(operation: &str) -> u16 {
    match operation {
        "Copy" => 0xE8C8,
        "Move" => 0xE8DE,
        "Delete" => 0xE74D,
        "Rename" => 0xE8AC,
        "NewFolder" | "Extract" => 0xE8B7,
        "Undo" => 0xE7A7,
        "Redo" => 0xE7A6,
        "Compress" => 0xE8C5,
        _ => 0xE946,
    }
}

/// Today `HH:mm:ss`, yesterday "Yesterday HH:mm", older `MM/dd HH:mm` (local day).
pub fn time_text(ts: &Timestamp, today: i32, strings: &Strings) -> String {
    let day = ts.day_number();
    if day == today {
        format!("{:02}:{:02}:{:02}", ts.hour, ts.minute, ts.second)
    } else if day == today - 1 {
        strings.log_yesterday(&format!("{:02}:{:02}", ts.hour, ts.minute))
    } else {
        format!(
            "{:02}/{:02} {:02}:{:02}",
            ts.month, ts.day, ts.hour, ts.minute
        )
    }
}

/// "Errors (n)" while failures exist, plain "Errors" at 0 (the legacy label never reset).
pub fn error_label(strings: &Strings, count: usize) -> String {
    let label = strings.log_filters()[5];
    if count > 0 {
        format!("{label} ({count})")
    } else {
        label.to_owned()
    }
}

fn file_name(path: &str) -> &str {
    path.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
}

/// Expanded source list: one source = full path, several = names only; at most 20
/// then "... and n more".
pub fn source_lines(sources: &[String], strings: &Strings) -> Vec<String> {
    if let [only] = sources {
        return vec![only.clone()];
    }
    let mut lines: Vec<String> = sources
        .iter()
        .take(MAX_SOURCES)
        .map(|s| file_name(s).to_owned())
        .collect();
    if sources.len() > MAX_SOURCES {
        lines.push(strings.log_more(sources.len() - MAX_SOURCES));
    }
    lines
}

fn remote(path: &str) -> bool {
    path.contains("://") && !path.to_ascii_lowercase().starts_with("file://")
}

/// "Open folder" target: the destination of Copy / Move, else the first source's
/// parent; remote paths have none.
pub fn open_target(entry: &LogEntry) -> Option<PathBuf> {
    if matches!(entry.operation.as_str(), "Copy" | "Move") {
        if let Some(d) = entry.destination.as_deref().filter(|d| !remote(d)) {
            return Some(PathBuf::from(d));
        }
    }
    let first = entry.sources.first().filter(|s| !remote(s))?;
    Path::new(first)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

fn has_paths(entry: &LogEntry) -> bool {
    !entry.sources.is_empty() || entry.destination.is_some()
}

/// Expanded detail block height for an entry (pure; matches `draw_details`).
pub fn details_height(entry: &LogEntry, strings: &Strings) -> f32 {
    let destination =
        matches!(entry.operation.as_str(), "Copy" | "Move") && entry.destination.is_some();
    let lines = source_lines(&entry.sources, strings).len() + usize::from(destination);
    let open = if open_target(entry).is_some() {
        OPEN_H
    } else {
        0.0
    };
    lines as f32 * (DETAIL_LINE + DETAIL_GAP) + open + DETAIL_BOTTOM
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Back,
    Clear,
    Filter(Filter),
    /// Expand button of the n-th visible row.
    Expand(usize),
    /// "Open folder" link of the n-th visible (expanded) row.
    OpenFolder(usize),
    Entry(usize),
}

/// Keyboard focus inside the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Filters,
    Entry(usize),
}

/// What a key did; the pane applies side effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyResult {
    /// Not for the page (the keymap may run it).
    Pass,
    /// Consumed (possibly a repaint).
    Handled,
    Close,
    /// The filter changed.
    Filtered,
}

/// One visible (filtered) entry: geometry relative to the list origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub entry: usize,
    pub top: f32,
    pub height: f32,
    pub error_h: f32,
}

struct RowTexts {
    width: f32,
    glyph: TextLayout,
    description: TextLayout,
    time: TextLayout,
    error: Option<TextLayout>,
}
struct DetailTexts {
    width: f32,
    destination: Option<TextLayout>,
    sources: Vec<TextLayout>,
    open: Option<TextLayout>,
}
struct Texts {
    back: TextLayout,
    title_glyph: TextLayout,
    title: TextLayout,
    clear: TextLayout,
    filter_glyphs: Vec<TextLayout>,
    filter_labels: Vec<TextLayout>,
    errors: usize,
    expand: [TextLayout; 2],
    status: [TextLayout; 2],
    open_glyph: TextLayout,
    empty_glyph: TextLayout,
    empty: TextLayout,
    failed: TextLayout,
}

#[derive(Default)]
pub(crate) struct LogPage {
    pub(crate) selection: super::selection::Selection,
    pub(crate) uia_generation: u64,
    pub open: bool,
    pub filter: Filter,
    entries: Vec<LogEntry>,
    expanded: Vec<bool>,
    pub loaded: bool,
    pub failed: bool,
    /// Page rect (DIP): the pane's content area plus the status bar.
    pub rect: [f32; 4],
    pub scroll: f32,
    pub hover: Option<Hit>,
    pub focus: Option<Focus>,
    pub today: i32,
    pub rows: Vec<Row>,
    texts: Option<Texts>,
    row_texts: Vec<Option<RowTexts>>,
    detail_texts: Vec<Option<DetailTexts>>,
    clear_w: f32,
}

impl LogPage {
    pub(crate) fn relocalize(&mut self) {
        self.texts = None;
        self.row_texts.iter_mut().for_each(|text| *text = None);
        self.detail_texts.iter_mut().for_each(|text| *text = None);
    }
    pub fn show(&mut self, today: i32) {
        *self = Self {
            open: true,
            today,
            rect: self.rect,
            ..Default::default()
        };
    }
    pub fn close(&mut self) {
        let rect = self.rect;
        *self = Self {
            rect,
            ..Default::default()
        };
    }
    /// A read result (newest first); expansion is reset with new data.
    pub fn set_entries(&mut self, mut entries: Vec<LogEntry>, today: i32) {
        self.selection = Default::default();
        if crate::window::uia::active() {
            self.uia_generation += 1;
        }
        entries.truncate(ENTRY_LIMIT);
        self.expanded = vec![false; entries.len()];
        self.row_texts = (0..entries.len()).map(|_| None).collect();
        self.detail_texts = (0..entries.len()).map(|_| None).collect();
        self.entries = entries;
        self.loaded = true;
        self.failed = false;
        self.today = today;
        self.texts = None;
        self.arrange();
        self.clamp_scroll();
        if let Some(Focus::Entry(i)) = self.focus {
            if i >= self.rows.len() {
                self.focus = (!self.rows.is_empty()).then_some(Focus::Entry(self.rows.len() - 1));
            }
        }
    }
    pub fn entries(&self) -> &[LogEntry] {
        &self.entries
    }
    pub fn error_count(&self) -> usize {
        self.entries.iter().filter(|e| !e.success).count()
    }
    pub fn set_filter(&mut self, filter: Filter) -> bool {
        if self.filter == filter {
            return false;
        }
        self.filter = filter;
        if crate::window::uia::active() {
            self.uia_generation += 1;
        }
        self.scroll = 0.0;
        self.arrange();
        if matches!(self.focus, Some(Focus::Entry(_))) {
            self.focus = (!self.rows.is_empty()).then_some(Focus::Entry(0));
        }
        true
    }
    /// Toggles the expansion of the n-th visible row (only entries with paths).
    pub fn toggle(&mut self, row: usize) -> bool {
        let Some(entry) = self.rows.get(row).map(|r| r.entry) else {
            return false;
        };
        if !self.entries.get(entry).is_some_and(has_paths) {
            return false;
        }
        if let Some(e) = self.expanded.get_mut(entry) {
            *e = !*e;
        }
        self.arrange();
        self.clamp_scroll();
        true
    }
    pub fn is_expanded(&self, entry: usize) -> bool {
        self.expanded.get(entry).copied().unwrap_or(false)
    }
    /// Recomputes the visible rows (filter, error lines, expansion).
    pub fn arrange(&mut self) {
        let strings = crate::pane::browse::strings();
        let mut top = 0.0;
        self.rows.clear();
        for (i, entry) in self.entries.iter().enumerate() {
            if !self.filter.matches(entry) {
                continue;
            }
            let error_h = match self.row_texts.get(i).and_then(Option::as_ref) {
                Some(t) => t.error.as_ref().map_or(0.0, |e| e.height() + 4.0),
                None if !entry.success && entry.error.is_some() => 20.0,
                None => 0.0,
            };
            let details = if self.is_expanded(i) {
                details_height(entry, strings)
            } else {
                0.0
            };
            let height = HEADER_H + error_h + details;
            self.rows.push(Row {
                entry: i,
                top,
                height,
                error_h,
            });
            top += height;
        }
    }
    // ---- geometry (DIP) ----
    pub fn title_rect(&self) -> [f32; 4] {
        let r = self.rect;
        [r[0], r[1], r[2], r[1] + TITLE_H]
    }
    pub fn back_rect(&self) -> [f32; 4] {
        let r = self.rect;
        [r[0] + 6.0, r[1] + 6.0, r[0] + 34.0, r[1] + TITLE_H - 6.0]
    }
    pub fn clear_rect(&self) -> [f32; 4] {
        let r = self.rect;
        let w = self.clear_w.max(28.0) + 16.0;
        [
            r[2] - 12.0 - w,
            r[1] + 8.0,
            r[2] - 12.0,
            r[1] + TITLE_H - 8.0,
        ]
    }
    pub fn sidebar_rect(&self) -> [f32; 4] {
        let r = self.rect;
        [r[0], r[1] + TITLE_H, (r[0] + SIDEBAR_W).min(r[2]), r[3]]
    }
    pub fn filter_rect(&self, filter: Filter) -> [f32; 4] {
        let s = self.sidebar_rect();
        let i = filter.index();
        let mut top = s[1] + SIDEBAR_PAD + i as f32 * (ITEM_H + ITEM_GAP);
        if filter == Filter::Errors {
            // The separator block (12 + 1 + 12) replaces one item gap.
            top += 2.0 * SEPARATOR_MARGIN + 1.0 - ITEM_GAP;
        }
        [s[0] + SIDEBAR_PAD, top, s[2] - SIDEBAR_PAD, top + ITEM_H]
    }
    fn separator_y(&self) -> f32 {
        self.filter_rect(Filter::Rename)[3] + SEPARATOR_MARGIN
    }
    pub fn list_rect(&self) -> [f32; 4] {
        let r = self.rect;
        [(r[0] + SIDEBAR_W).min(r[2]), r[1] + TITLE_H, r[2], r[3]]
    }
    /// Width available to an entry's content (header columns / details).
    pub fn entry_width(&self) -> f32 {
        let l = self.list_rect();
        (l[2] - l[0] - 2.0 * (LIST_PAD_X + ENTRY_PAD_X)).max(1.0)
    }
    fn content_height(&self) -> f32 {
        self.rows.last().map_or(0.0, |r| r.top + r.height) + 2.0 * LIST_PAD_Y
    }
    pub fn max_scroll(&self) -> f32 {
        let l = self.list_rect();
        (self.content_height() - (l[3] - l[1])).max(0.0)
    }
    pub fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }
    /// Entry block rect (DIP) of the n-th visible row.
    pub fn row_rect(&self, row: usize) -> Option<[f32; 4]> {
        let r = self.rows.get(row)?;
        let l = self.list_rect();
        let top = l[1] + LIST_PAD_Y + r.top - self.scroll;
        Some([l[0] + LIST_PAD_X, top, l[2] - LIST_PAD_X, top + r.height])
    }
    fn expand_rect(&self, row: usize) -> Option<[f32; 4]> {
        let r = self.row_rect(row)?;
        let entry = self.entries.get(self.rows[row].entry)?;
        has_paths(entry).then_some([
            r[2] - ENTRY_PAD_X - EXPAND_W,
            r[1] + 6.0,
            r[2] - ENTRY_PAD_X,
            r[1] + HEADER_H - 6.0,
        ])
    }
    fn open_rect(&self, row: usize) -> Option<[f32; 4]> {
        let meta = self.rows.get(row)?;
        let entry = self.entries.get(meta.entry)?;
        if !self.is_expanded(meta.entry) || open_target(entry).is_none() {
            return None;
        }
        let r = self.row_rect(row)?;
        let bottom = r[3] - DETAIL_BOTTOM;
        Some([
            r[0] + DETAIL_INDENT,
            bottom - OPEN_H,
            (r[0] + DETAIL_INDENT + OPEN_MAX_W + 24.0).min(r[2] - ENTRY_PAD_X),
            bottom,
        ])
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let inside = |r: [f32; 4]| x >= r[0] && x < r[2] && y >= r[1] && y < r[3];
        if !inside(self.rect) {
            return None;
        }
        if inside(self.back_rect()) {
            return Some(Hit::Back);
        }
        if inside(self.clear_rect()) {
            return Some(Hit::Clear);
        }
        if inside(self.title_rect()) {
            return None;
        }
        if inside(self.sidebar_rect()) {
            return Filter::ALL
                .into_iter()
                .find(|&f| inside(self.filter_rect(f)))
                .map(Hit::Filter);
        }
        if !inside(self.list_rect()) {
            return None;
        }
        let row = (0..self.rows.len()).find(|&i| self.row_rect(i).is_some_and(inside))?;
        if self.expand_rect(row).is_some_and(inside) {
            return Some(Hit::Expand(row));
        }
        if self.open_rect(row).is_some_and(inside) {
            return Some(Hit::OpenFolder(row));
        }
        Some(Hit::Entry(row))
    }
    pub fn wheel(&mut self, delta: i16, lines: u32) -> bool {
        let step = f32::from(delta) / 120.0 * lines.max(1) as f32 * 20.0;
        let before = self.scroll;
        self.scroll = (self.scroll - step).clamp(0.0, self.max_scroll());
        self.scroll != before
    }
    fn ensure_visible(&mut self, row: usize) {
        let (Some(r), l) = (self.rows.get(row).copied(), self.list_rect()) else {
            return;
        };
        let view = l[3] - l[1] - 2.0 * LIST_PAD_Y;
        if r.top < self.scroll {
            self.scroll = r.top;
        } else if r.top + r.height > self.scroll + view {
            self.scroll = (r.top + r.height - view).min(r.top);
        }
        self.clamp_scroll();
    }
    /// Page keys (plain chords; the pane routes Alt / Ctrl chords to the keymap).
    pub fn key(&mut self, vk: u16) -> KeyResult {
        let page = (self.list_rect()[3] - self.list_rect()[1] - 2.0 * LIST_PAD_Y).max(20.0);
        let last = self.rows.len().checked_sub(1);
        match (vk, self.focus) {
            (0x1B | 0x08, _) => return KeyResult::Close,
            // Left / Right move between the filter list and the entries.
            (0x25, _) => self.focus = Some(Focus::Filters),
            (0x27, _) => {
                self.focus = last.map(|_| Focus::Entry(self.first_visible()));
            }
            (0x26 | 0x28, Some(Focus::Filters)) => {
                let i = self.filter.index() as i32 + if vk == 0x26 { -1 } else { 1 };
                let f = Filter::ALL[i.clamp(0, 5) as usize];
                return if self.set_filter(f) {
                    KeyResult::Filtered
                } else {
                    KeyResult::Handled
                };
            }
            (0x26 | 0x28, focus) => {
                let Some(last) = last else {
                    return KeyResult::Handled;
                };
                let next = match focus {
                    Some(Focus::Entry(i)) if vk == 0x26 => i.saturating_sub(1),
                    Some(Focus::Entry(i)) => (i + 1).min(last),
                    _ => self.first_visible(),
                };
                self.focus = Some(Focus::Entry(next));
                self.ensure_visible(next);
            }
            (0x21 | 0x22, _) => {
                let delta = if vk == 0x21 { -page } else { page };
                self.scroll = (self.scroll + delta).clamp(0.0, self.max_scroll());
                if let (Some(Focus::Entry(_)), Some(_)) = (self.focus, last) {
                    self.focus = Some(Focus::Entry(self.first_visible()));
                }
            }
            (0x24 | 0x23, _) => {
                self.scroll = if vk == 0x24 { 0.0 } else { self.max_scroll() };
                if let Some(last) = last {
                    let row = if vk == 0x24 { 0 } else { last };
                    self.focus = Some(Focus::Entry(row));
                    self.ensure_visible(row);
                }
            }
            (0x0D | 0x20, Some(Focus::Entry(i))) => {
                self.toggle(i);
                self.ensure_visible(i);
            }
            (0x0D | 0x20, _) => {}
            _ => return KeyResult::Pass,
        }
        KeyResult::Handled
    }
    fn first_visible(&self) -> usize {
        self.rows
            .iter()
            .position(|r| r.top + r.height > self.scroll)
            .unwrap_or(0)
    }
    // ---- text layouts ----
    pub fn prepare(&mut self, engine: &TextEngine, strings: &Strings) -> windows::core::Result<()> {
        if !self.open {
            return Ok(());
        }
        let errors = self.error_count();
        if self.texts.as_ref().is_none_or(|t| t.errors != errors) {
            self.texts = Some(Self::static_texts(engine, strings, errors)?);
        }
        if let Some(t) = &self.texts {
            self.clear_w = t.clear.width();
        }
        let width = self.entry_width();
        let mut heights_changed = false;
        let visible = self.visible_rows();
        for row in visible {
            let entry_index = self.rows[row].entry;
            let Some(entry) = self.entries.get(entry_index) else {
                continue;
            };
            if self.row_texts[entry_index]
                .as_ref()
                .is_none_or(|t| t.width != width)
            {
                let texts = Self::row_texts(engine, strings, entry, width, self.today)?;
                let error_h = texts.error.as_ref().map_or(0.0, |e| e.height() + 4.0);
                heights_changed |= (error_h - self.rows[row].error_h).abs() > 0.01;
                self.row_texts[entry_index] = Some(texts);
            }
            if self.is_expanded(entry_index)
                && self.detail_texts[entry_index]
                    .as_ref()
                    .is_none_or(|t| t.width != width)
            {
                self.detail_texts[entry_index] =
                    Some(Self::detail_texts(engine, strings, entry, width)?);
            }
        }
        if heights_changed {
            self.arrange();
            self.clamp_scroll();
        }
        Ok(())
    }
    /// Rows intersecting the list viewport (plus one screen of margin).
    fn visible_rows(&self) -> Vec<usize> {
        let l = self.list_rect();
        let view = l[3] - l[1];
        let (from, to) = (self.scroll - view, self.scroll + 2.0 * view);
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.top + r.height >= from && r.top <= to)
            .map(|(i, _)| i)
            .collect()
    }
    fn static_texts(
        engine: &TextEngine,
        strings: &Strings,
        errors: usize,
    ) -> windows::core::Result<Texts> {
        let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        // Each glyph box has the height of the strip it is drawn in (centred).
        let glyph = |c: u16, size: f32, height: f32| {
            engine.layout_sized(
                &[c],
                size * 2.0,
                height,
                TextStyle::Icon,
                false,
                Some(crate::window::appearance_assets::chrome_font(size)),
            )
        };
        let labels = strings.log_filters();
        let mut filter_labels = Vec::with_capacity(6);
        for (i, label) in labels.iter().enumerate() {
            let text = if i == 5 {
                error_label(strings, errors)
            } else {
                (*label).to_owned()
            };
            filter_labels.push(engine.layout_sized(
                &wide(&text),
                SIDEBAR_W - 2.0 * SIDEBAR_PAD - 48.0,
                ITEM_H,
                TextStyle::Name,
                false,
                Some(crate::window::appearance_assets::chrome_font(13.0)),
            )?);
        }
        Ok(Texts {
            back: glyph(0xE72B, 14.0, TITLE_H - 12.0)?,
            title_glyph: glyph(0xE81C, 14.0, TITLE_H)?,
            title: engine.layout_sized(
                &wide(strings.log_title()),
                400.0,
                TITLE_H,
                TextStyle::Header,
                false,
                Some(crate::window::appearance_assets::chrome_font(13.0)),
            )?,
            clear: engine.layout_sized(
                &wide(strings.log_clear()),
                160.0,
                TITLE_H - 16.0,
                TextStyle::Status,
                false,
                Some(crate::window::appearance_assets::chrome_font(11.0)),
            )?,
            filter_glyphs: Filter::ALL
                .iter()
                .map(|f| glyph(f.glyph(), 16.0, ITEM_H))
                .collect::<windows::core::Result<_>>()?,
            filter_labels,
            errors,
            expand: [
                glyph(0xE70D, 11.0, HEADER_H)?,
                glyph(0xE70E, 11.0, HEADER_H)?,
            ],
            status: [
                glyph(0xE73E, 13.0, HEADER_H)?,
                glyph(0xE711, 13.0, HEADER_H)?,
            ],
            open_glyph: glyph(0xE838, 12.0, OPEN_H)?,
            empty_glyph: glyph(0xE81C, 48.0, 54.0)?,
            empty: engine.layout_sized(
                &wide(strings.log_empty()),
                600.0,
                24.0,
                TextStyle::Name,
                false,
                Some(crate::window::appearance_assets::chrome_font(14.0)),
            )?,
            failed: engine.layout_sized(
                &wide(strings.log_failed()),
                600.0,
                24.0,
                TextStyle::Name,
                false,
                Some(crate::window::appearance_assets::chrome_font(14.0)),
            )?,
        })
    }
    fn row_texts(
        engine: &TextEngine,
        strings: &Strings,
        entry: &LogEntry,
        width: f32,
        today: i32,
    ) -> windows::core::Result<RowTexts> {
        let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let time = engine.layout_sized(
            &wide(&time_text(&entry.timestamp, today, strings)),
            160.0,
            HEADER_H,
            TextStyle::Secondary,
            false,
            Some(crate::window::appearance_assets::chrome_font(12.0)),
        )?;
        let fixed = 18.0 + 12.0 + 12.0 + time.width() + 12.0 + 13.0 + 12.0 + EXPAND_W;
        let description = engine.layout_sized(
            &wide(&entry.description),
            (width - fixed).max(20.0),
            HEADER_H,
            TextStyle::Header,
            false,
            Some(crate::window::appearance_assets::chrome_font(13.0)),
        )?;
        let error = match (&entry.error, entry.success) {
            (Some(message), false) if !message.is_empty() => Some(engine.layout_wrapped(
                &wide(message),
                (width - 30.0).max(20.0),
                32.0,
                12.0,
                2,
                false,
            )?),
            _ => None,
        };
        Ok(RowTexts {
            width,
            glyph: engine.layout_sized(
                &[operation_glyph(&entry.operation)],
                24.0,
                HEADER_H,
                TextStyle::Icon,
                false,
                Some(crate::window::appearance_assets::chrome_font(18.0)),
            )?,
            description,
            time,
            error,
        })
    }
    fn detail_texts(
        engine: &TextEngine,
        strings: &Strings,
        entry: &LogEntry,
        width: f32,
    ) -> windows::core::Result<DetailTexts> {
        let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let w = (width - DETAIL_INDENT).max(20.0);
        let line = |s: &str, style: TextStyle| {
            engine.layout_sized(
                &wide(s),
                w,
                DETAIL_LINE,
                style,
                false,
                Some(crate::window::appearance_assets::chrome_font(12.0)),
            )
        };
        let destination = match (entry.operation.as_str(), &entry.destination) {
            ("Copy" | "Move", Some(d)) => Some(line(&format!("→ {d}"), TextStyle::Header)?),
            _ => None,
        };
        let sources = source_lines(&entry.sources, strings)
            .iter()
            .map(|s| line(s, TextStyle::Secondary))
            .collect::<windows::core::Result<_>>()?;
        let open = match open_target(entry) {
            Some(p) => Some(engine.layout_sized(
                &wide(&p.to_string_lossy()),
                OPEN_MAX_W,
                OPEN_H,
                TextStyle::Secondary,
                false,
                Some(crate::window::appearance_assets::chrome_font(12.0)),
            )?),
            None => None,
        };
        Ok(DetailTexts {
            width,
            destination,
            sources,
            open,
        })
    }
    // ---- drawing (DIP) ----
    pub fn draw(&self, frame: &Frame<'_>, keyboard: bool) {
        if !self.open {
            return;
        }
        let Some(t) = &self.texts else {
            frame.fill(self.rect, theme::palette().content.rgb);
            return;
        };
        let hc = theme::marquee_highlight();
        frame.fill(self.rect, theme::palette().content.rgb);
        // Title bar.
        let title = self.title_rect();
        frame.fill(
            title,
            if hc.is_some() {
                theme::palette().content.rgb
            } else {
                theme::palette().chrome.rgb
            },
        );
        frame.line(
            [title[0], title[3] - 0.5],
            [title[2], title[3] - 0.5],
            theme::palette().border_subtle,
        );
        let back = self.back_rect();
        if self.hover == Some(Hit::Back) {
            rounded(
                frame,
                back,
                4.0,
                theme::palette()
                    .bg_hover
                    .blend_over(crate::theme::palette().content.rgb),
            );
        }
        frame.text_layout(
            &t.back,
            centred(back, &t.back),
            theme::palette().text_primary.rgb,
            1.0,
        );
        let gx = back[2] + 10.0;
        frame.text_layout(
            &t.title_glyph,
            [gx, title[1], gx + 20.0, title[3]],
            theme::palette().accent.rgb,
            1.0,
        );
        frame.text_layout(
            &t.title,
            [gx + 26.0, title[1], title[2] - 120.0, title[3]],
            theme::palette().text_primary.rgb,
            1.0,
        );
        let clear = self.clear_rect();
        if self.hover == Some(Hit::Clear) {
            rounded(
                frame,
                clear,
                4.0,
                theme::palette()
                    .bg_hover
                    .blend_over(crate::theme::palette().content.rgb),
            );
        }
        frame.text_layout(
            &t.clear,
            centred(clear, &t.clear),
            crate::theme::palette().text_secondary.rgb,
            1.0,
        );
        // Filter list.
        let side = self.sidebar_rect();
        frame.fill(
            side,
            if hc.is_some() {
                theme::palette().content.rgb
            } else {
                theme::palette().chrome.rgb
            },
        );
        frame.line(
            [side[2] - 0.5, side[1]],
            [side[2] - 0.5, side[3]],
            theme::palette().border_subtle,
        );
        for (i, f) in Filter::ALL.into_iter().enumerate() {
            let r = self.filter_rect(f);
            let selected = self.filter == f;
            let mut text = theme::palette().text_primary.rgb;
            if selected {
                rounded(
                    frame,
                    r,
                    theme::metrics::ROW_RADIUS,
                    hc.unwrap_or(
                        theme::palette()
                            .bg_active
                            .blend_over(crate::theme::palette().content.rgb),
                    ),
                );
                if hc.is_some() {
                    text = theme::palette().content.rgb;
                }
            } else if self.hover == Some(Hit::Filter(f)) && hc.is_none() {
                rounded(
                    frame,
                    r,
                    theme::metrics::ROW_RADIUS,
                    theme::palette()
                        .bg_hover
                        .blend_over(crate::theme::palette().content.rgb),
                );
            }
            if keyboard && self.focus == Some(Focus::Filters) && selected {
                frame.rounded_outline(
                    r,
                    theme::metrics::ROW_RADIUS,
                    theme::palette().focus_stroke_width,
                    theme::palette().focus_visual,
                );
            }
            let glyph_color = if f == Filter::Errors {
                crate::theme::palette().danger_toast.rgb
            } else {
                crate::theme::palette().text_secondary.rgb
            };
            frame.text_layout(
                &t.filter_glyphs[i],
                [r[0] + 10.0, r[1], r[0] + 26.0, r[3]],
                if selected && hc.is_some() {
                    text
                } else {
                    glyph_color
                },
                1.0,
            );
            frame.text_layout(
                &t.filter_labels[i],
                [r[0] + 38.0, r[1], r[2] - 6.0, r[3]],
                text,
                1.0,
            );
        }
        let y = self.separator_y();
        frame.line(
            [side[0] + SIDEBAR_PAD + SEPARATOR_MARGIN, y],
            [side[2] - SIDEBAR_PAD - SEPARATOR_MARGIN, y],
            theme::palette().border_subtle,
        );
        // Entries.
        let list = self.list_rect();
        frame.clip(list);
        if self.loaded && self.rows.is_empty() {
            let message = if self.failed { &t.failed } else { &t.empty };
            let cx = (list[0] + list[2]) * 0.5;
            let cy = (list[1] + list[3]) * 0.5;
            let g = &t.empty_glyph;
            frame.text_layout(
                g,
                [cx - 48.0, cy - 60.0, cx + 48.0, cy - 6.0],
                crate::theme::palette().text_tertiary.rgb,
                1.0,
            );
            frame.text_layout(
                message,
                [
                    cx - message.width() * 0.5,
                    cy + 6.0,
                    cx + message.width() * 0.5 + 1.0,
                    cy + 30.0,
                ],
                crate::theme::palette().text_tertiary.rgb,
                1.0,
            );
        }
        for row in self.visible_rows() {
            self.draw_row(frame, t, row, keyboard);
        }
        // Scroll indicator (wheel / keys scroll; no drag in this step).
        let max = self.max_scroll();
        if max > 0.0 {
            let h = list[3] - list[1];
            let thumb = (h * h / (h + max)).max(24.0);
            let top = list[1] + (h - thumb) * (self.scroll / max);
            rounded(
                frame,
                [list[2] - 6.0, top + 2.0, list[2] - 2.0, top + thumb - 2.0],
                2.0,
                theme::palette()
                    .border_subtle
                    .blend_over(crate::theme::palette().content.rgb),
            );
        }
        frame.unclip();
    }
    fn draw_row(&self, frame: &Frame<'_>, t: &Texts, row: usize, keyboard: bool) {
        let (Some(meta), Some(r)) = (self.rows.get(row), self.row_rect(row)) else {
            return;
        };
        let Some(entry) = self.entries.get(meta.entry) else {
            return;
        };
        let Some(texts) = self.row_texts.get(meta.entry).and_then(Option::as_ref) else {
            return;
        };
        let hovered = matches!(self.hover, Some(Hit::Entry(i) | Hit::Expand(i) | Hit::OpenFolder(i)) if i == row);
        if hovered && theme::marquee_highlight().is_none() {
            rounded(
                frame,
                super::selection::row_rect(r),
                theme::metrics::ROW_RADIUS,
                crate::theme::palette()
                    .bg_hover
                    .blend_over(crate::theme::palette().content.rgb),
            );
        }
        if keyboard && self.focus == Some(Focus::Entry(row)) {
            frame.rounded_outline(
                super::selection::row_rect(r),
                theme::metrics::ROW_RADIUS,
                theme::palette().focus_stroke_width,
                theme::palette().focus_visual,
            );
        }
        let x = r[0] + ENTRY_PAD_X;
        let header = [r[1], r[1] + HEADER_H];
        frame.text_layout(
            &texts.glyph,
            [x, header[0], x + 24.0, header[1]],
            crate::theme::palette().text_secondary.rgb,
            1.0,
        );
        let right = r[2] - ENTRY_PAD_X;
        let expand = [right - EXPAND_W, header[0], right, header[1]];
        let status = [
            expand[0] - 12.0 - 13.0,
            header[0],
            expand[0] - 12.0 + 4.0,
            header[1],
        ];
        let time_left = status[0] - 12.0 - texts.time.width();
        frame.text_layout(
            &texts.time,
            [time_left, header[0], status[0] - 12.0 + 1.0, header[1]],
            crate::theme::palette().text_tertiary.rgb,
            1.0,
        );
        let (glyph, color) = if entry.success {
            (&t.status[0], crate::theme::badges::SUCCESS)
        } else {
            (&t.status[1], crate::theme::palette().danger_toast.rgb)
        };
        frame.text_layout(glyph, status, color, 1.0);
        let desc_left = x + 18.0 + 12.0;
        frame.text_layout(
            &texts.description,
            [
                desc_left,
                header[0],
                (time_left - 12.0).max(desc_left),
                header[1],
            ],
            theme::palette().text_primary.rgb,
            1.0,
        );
        if has_paths(entry) {
            if self.hover == Some(Hit::Expand(row)) {
                rounded(
                    frame,
                    [expand[0], header[0] + 6.0, expand[2], header[1] - 6.0],
                    4.0,
                    theme::palette()
                        .bg_hover
                        .blend_over(crate::theme::palette().content.rgb),
                );
            }
            let g = &t.expand[usize::from(self.is_expanded(meta.entry))];
            frame.text_layout(
                g,
                centred(expand, g),
                crate::theme::palette().text_tertiary.rgb,
                1.0,
            );
        }
        if let Some(error) = &texts.error {
            let top = header[1] - 6.0;
            frame.text_layout(
                error,
                [desc_left, top, right, top + error.height()],
                crate::theme::palette().danger_toast.rgb,
                1.0,
            );
        }
        if self.is_expanded(meta.entry) {
            if let Some(d) = self.detail_texts.get(meta.entry).and_then(Option::as_ref) {
                self.draw_details(frame, t, d, row, r[1] + HEADER_H + meta.error_h);
            }
        }
    }
    fn draw_details(&self, frame: &Frame<'_>, t: &Texts, d: &DetailTexts, row: usize, top: f32) {
        let Some(r) = self.row_rect(row) else {
            return;
        };
        let x = r[0] + DETAIL_INDENT;
        let mut y = top;
        let mut line = |layout: &TextLayout, color: u32| {
            frame.text_layout(
                layout,
                [x, y, r[2] - ENTRY_PAD_X, y + DETAIL_LINE],
                color,
                1.0,
            );
            y += DETAIL_LINE + DETAIL_GAP;
        };
        if let Some(dest) = &d.destination {
            line(dest, theme::palette().accent.rgb);
        }
        for source in &d.sources {
            line(source, crate::theme::palette().text_secondary.rgb);
        }
        if let (Some(open), Some(rect)) = (&d.open, self.open_rect(row)) {
            if self.hover == Some(Hit::OpenFolder(row)) {
                rounded(
                    frame,
                    rect,
                    4.0,
                    theme::palette()
                        .bg_hover
                        .blend_over(crate::theme::palette().content.rgb),
                );
            }
            frame.text_layout(
                &t.open_glyph,
                [rect[0] + 2.0, rect[1], rect[0] + 20.0, rect[3]],
                theme::palette().accent.rgb,
                1.0,
            );
            frame.text_layout(
                open,
                [rect[0] + 24.0, rect[1], rect[2], rect[3]],
                theme::palette().accent.rgb,
                1.0,
            );
        }
    }
    /// Target of the n-th visible row's "Open folder" link.
    pub fn open_target_of(&self, row: usize) -> Option<PathBuf> {
        open_target(self.entries.get(self.rows.get(row)?.entry)?)
    }
    /// Pointer hover; returns true when a repaint is needed.
    pub fn set_hover(&mut self, x: f32, y: f32) -> bool {
        let hit = self.hit(x, y);
        std::mem::replace(&mut self.hover, hit) != hit
    }
    /// Optimistic Clear (the store clears on its worker, then a re-read confirms).
    pub fn clear_entries(&mut self, today: i32) {
        if crate::window::uia::active() {
            self.uia_generation += 1;
        }
        self.set_entries(Vec::new(), today);
        self.focus = None;
        self.scroll = 0.0;
    }
    pub fn set_failed(&mut self) {
        self.loaded = true;
        self.failed = true;
        self.entries.clear();
        self.arrange();
    }
}

fn rounded(frame: &Frame<'_>, rect: [f32; 4], radius: f32, color: u32) {
    frame.display_list(&DisplayList(vec![DrawCmd::FillRoundedRect {
        rect,
        radius,
        color: color.into(),
    }]));
}
fn centred(r: [f32; 4], layout: &TextLayout) -> [f32; 4] {
    let cx = (r[0] + r[2]) * 0.5;
    let w = layout.width().max(1.0);
    [cx - w * 0.5, r[1], cx + w * 0.5 + 1.0, r[3]]
}

pub(crate) fn today() -> i32 {
    Timestamp::now().day_number()
}
