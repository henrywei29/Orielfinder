//! Sidebar layout and event rules in window DIPs, with no HWND dependencies.

use crate::demo::{ADDRESS_BUTTON_DIP, ADDRESS_ROW_DIP, TAB_ROW_DIP};
use crate::geometry::Rect;
pub use oriel_core::sidebar_arrangement::Section;
use oriel_core::tags::DOT_COLORS;
use oriel_ops::jobs::JobSpec;
use std::path::PathBuf;

pub const DEFAULT_WIDTH: f32 = 200.0;
pub const MIN_WIDTH: f32 = 150.0;
pub const MAX_WIDTH: f32 = 400.0;
pub const SPLITTER: f32 = 6.0;
/// Total width of the icon rail that replaces the collapsed sidebar.
pub const RAIL: f32 = 56.0;
pub(crate) const RAIL_ROW: f32 = 38.0;
pub(crate) const HEADER_ROWS: [f32; 2] = [TAB_ROW_DIP, TAB_ROW_DIP + ADDRESS_ROW_DIP];
/// Dots are smaller than icons, so seven of them in a column should not fill
/// the icon bar.
pub(crate) const RAIL_LABEL_ROW: f32 = 28.0;
pub const DEBOUNCE_MS: u64 = 1000;

pub fn clamp_width(width: f64) -> f32 {
    if width.is_finite() {
        width.clamp(f64::from(MIN_WIDTH), f64::from(MAX_WIDTH)) as f32
    } else {
        DEFAULT_WIDTH
    }
}

pub struct ShellColumns {
    pub sidebar: Rect,
    pub splitter: Rect,
    pub main_left_px: i32,
}

impl ShellColumns {
    pub fn compute(_client_w_px: i32, client_h_px: i32, dpi: u32, sidebar: Option<f32>) -> Self {
        let empty = Rect::new(0, 0, 0, 0);
        let Some(width) = sidebar else {
            return Self {
                sidebar: empty,
                splitter: empty,
                main_left_px: 0,
            };
        };
        // Like layout.rs, fixed columns retain their size even in a narrow client.
        let scale = dpi.max(96) as f32 / 96.0;
        let edge = (width * scale).round() as i32;
        let main_left_px = ((width + SPLITTER) * scale).round() as i32;
        let height = client_h_px.max(0);
        Self {
            sidebar: Rect::new(0, 0, edge, height),
            splitter: Rect::new(edge, 0, main_left_px, height),
            main_left_px,
        }
    }
}

/// What the settings and the current page allow to be shown.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Show {
    pub home: bool,
    pub dots: bool,
    pub bin: bool,
    // Kinds of entries. They are hidden wherever they have been moved to.
    pub favorites: bool,
    pub color_labels: bool,
    pub drives: bool,
    pub cloud: bool,
    pub network: bool,
    // Groups that can be collapsed.
    pub labels_expanded: bool,
    pub drives_expanded: bool,
    pub cloud_expanded: bool,
    pub network_expanded: bool,
}

impl Show {
    pub fn entries_of(&self, section: Section) -> bool {
        match section {
            Section::Favorites => self.favorites,
            Section::Labels => self.color_labels,
            Section::Drives => self.drives,
            Section::Cloud => self.cloud,
            Section::Network => self.network,
        }
    }
    pub fn expanded(&self, section: Section) -> bool {
        match section {
            Section::Favorites => true,
            Section::Labels => self.labels_expanded,
            Section::Drives => self.drives_expanded,
            Section::Cloud => self.cloud_expanded,
            Section::Network => self.network_expanded,
        }
    }
}

/// One group as the sidebar lists it: a caption and the rows placed under it.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub section: Section,
    pub expanded: bool,
    pub rows: Vec<GroupRow>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroupRow {
    pub hit: SideHit,
    /// A folder listed inside the favorite above it. It always stays with it.
    pub nested: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SideHit {
    Toggle,
    Home,
    TagDot(usize),
    ColorLabelsToggle,
    ColorLabel(usize),
    FavoritesCaption,
    Favorite(usize),
    GroupToggle,
    Drive(usize),
    CloudToggle,
    Cloud(usize),
    NetworkCaption,
    Network(usize),
    Bin,
    Help,
    Log,
    Workspace,
    Settings,
}

impl SideHit {
    /// The caption of a group.
    pub fn header(section: Section) -> Self {
        match section {
            Section::Favorites => Self::FavoritesCaption,
            Section::Labels => Self::ColorLabelsToggle,
            Section::Drives => Self::GroupToggle,
            Section::Cloud => Self::CloudToggle,
            Section::Network => Self::NetworkCaption,
        }
    }
    /// An entry by its index in the list of its own kind, wherever it is shown.
    pub fn entry(kind: Section, index: usize) -> Self {
        match kind {
            Section::Favorites => Self::Favorite(index),
            Section::Labels => Self::ColorLabel(index),
            Section::Drives => Self::Drive(index),
            Section::Cloud => Self::Cloud(index),
            Section::Network => Self::Network(index),
        }
    }
    /// The kind of an entry, or the group of a caption.
    pub fn section(self) -> Option<Section> {
        use SideHit::*;
        Some(match self {
            Favorite(_) | FavoritesCaption => Section::Favorites,
            ColorLabel(_) | ColorLabelsToggle => Section::Labels,
            Drive(_) | GroupToggle => Section::Drives,
            Cloud(_) | CloudToggle => Section::Cloud,
            Network(_) | NetworkCaption => Section::Network,
            _ => return None,
        })
    }
    pub fn index(self) -> Option<usize> {
        use SideHit::*;
        match self {
            Favorite(i) | ColorLabel(i) | Drive(i) | Cloud(i) | Network(i) => Some(i),
            _ => None,
        }
    }
}

/// A caption or an entry in the scrolling part. Vertical positions count from
/// the start of the content.
#[derive(Clone)]
struct Row {
    hit: SideHit,
    group: Section,
    nested: bool,
    top: f32,
    bottom: f32,
}

/// The room a group takes, including the gap above the caption of the labels.
#[derive(Clone)]
struct Block {
    section: Section,
    expanded: bool,
    top: f32,
    bottom: f32,
}

pub struct VisibleRow {
    pub hit: SideHit,
    /// The group that lists the row, which need not be the one it belongs to.
    pub group: Section,
    /// The whole row, even if part of it is scrolled away.
    pub rect: [f32; 4],
}

/// Where a dragged entry would land.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EntrySlot {
    pub section: Section,
    /// The entry above the new place, or `None` at the start of the group.
    pub after: Option<SideHit>,
    /// Height of the insertion line.
    pub line: f32,
}

/// Painting, clicks, drop positions, keyboard and accessibility all read the
/// same `rows`, so they can never disagree about what is where.
#[derive(Clone)]
pub struct SidebarLayout {
    header_rows: [f32; 2],
    /// The icon bar or the panel with the names beside the same icons.
    rail: bool,
    row_scale: f32,
    pub viewport: [f32; 4],
    pub header_line: Option<f32>,
    pub group_line: Option<f32>,
    pub bottom_line: f32,
    pub scroll: f32,
    pub max_scroll: f32,
    rows: Vec<Row>,
    blocks: Vec<Block>,
    /// Lines between the groups of the rail, which has no captions.
    rail_lines: Vec<f32>,
    show: Show,
}

const ENTRY_HEIGHT: f32 = 26.;
const HEADER_HEIGHT: f32 = 24.;

// The splitter shares the sidebar background. Align the outside edges of
// the dots with the row icons, 12 DIPs from the visible edges.
fn dot_position(width: f32, count: usize, index: usize) -> Option<(f32, f32)> {
    if index >= count {
        return None;
    }
    let panel = width + SPLITTER;
    if count == 1 {
        return Some((panel / 2., panel));
    }
    let inset = 12. + 6.;
    let step = (panel - 2. * inset) / (count - 1) as f32;
    Some((inset + step * index as f32, step))
}

impl SidebarLayout {
    pub fn compute_scaled(
        width: f32,
        height: f32,
        scroll: f32,
        show: Show,
        groups: &[Group],
        row_scale: f32,
    ) -> Self {
        let row_scale = row_scale.max(1.);
        // Keep the pin accessible even when the Home shortcut is disabled.
        let mut layout = Self::compute(
            width,
            height / row_scale,
            scroll / row_scale,
            Show {
                home: true,
                dots: show.home && show.dots,
                ..show
            },
            groups,
        );
        layout.show.home = show.home;
        layout.scale_y(row_scale);
        layout.row_scale = row_scale;
        layout
    }
    fn scale_y(&mut self, factor: f32) {
        self.viewport[1] *= factor;
        self.viewport[3] *= factor;
        self.header_line = self.header_line.map(|v| v * factor);
        self.group_line = self.group_line.map(|v| v * factor);
        self.bottom_line *= factor;
        self.scroll *= factor;
        self.max_scroll *= factor;
        for row in &mut self.rows {
            row.top *= factor;
            row.bottom *= factor;
        }
        for block in &mut self.blocks {
            block.top *= factor;
            block.bottom *= factor;
        }
    }
    pub fn compute(width: f32, height: f32, scroll: f32, show: Show, groups: &[Group]) -> Self {
        let mut rows = Vec::new();
        let mut blocks = Vec::new();
        let mut content = 0.;
        for group in groups {
            let top = content;
            let caption = GroupRow {
                hit: SideHit::header(group.section),
                nested: false,
            };
            if group.section == Section::Labels {
                content += 1.;
            }
            let entries = group.rows.iter().filter(|_| group.expanded);
            for row in std::iter::once(&caption).chain(entries) {
                let height = if row.hit.index().is_some() {
                    ENTRY_HEIGHT
                } else {
                    HEADER_HEIGHT
                };
                rows.push(Row {
                    hit: row.hit,
                    group: group.section,
                    nested: row.nested,
                    top: content,
                    bottom: content + height,
                });
                content += height;
            }
            blocks.push(Block {
                section: group.section,
                expanded: group.expanded,
                top,
                bottom: content,
            });
        }
        let bin_height = if show.bin { 36. } else { 0. };
        let separator = if show.bin && content > 0. { 25. } else { 0. };
        let top: f32 = if show.home && show.dots {
            73.
        } else if show.home {
            49.0
        } else {
            0.0
        };
        let bottom_line = (height - 33.0).max(0.0);
        let bottom = bottom_line.max(top);
        let max_scroll = (content + separator + bin_height - (bottom - top)).max(0.);
        let scroll = scroll.clamp(0.0, max_scroll);
        Self {
            header_rows: HEADER_ROWS,
            rail: false,
            row_scale: 1.,
            viewport: [0.0, top, width, bottom],
            header_line: show.home.then_some(top - 1.),
            group_line: (separator > 0.).then_some(top - scroll + content + 12.),
            bottom_line,
            scroll,
            max_scroll,
            rows,
            blocks,
            rail_lines: Vec::new(),
            show,
        }
    }

    /// The collapsed sidebar: the narrow icon bar (`RAIL`) or the slid-out panel
    /// showing names beside the same fixed icons. Entries of collapsed groups are
    /// listed too, because there are no captions to expand them with.
    pub fn rail(
        width: f32,
        height: f32,
        scroll: f32,
        show: Show,
        groups: &[Group],
        row_scale: f32,
    ) -> Self {
        Self::rail_for_rows(width, height, scroll, show, groups, row_scale, HEADER_ROWS)
    }

    pub(crate) fn rail_for_rows(
        width: f32,
        height: f32,
        scroll: f32,
        show: Show,
        groups: &[Group],
        row_scale: f32,
        header_rows: [f32; 2],
    ) -> Self {
        let width = width.max(RAIL);
        let scale = row_scale.max(1.);
        let pitch = RAIL_ROW * scale;
        // Nested folders look the same as their parents without a name.
        let has_icon = |row: &&GroupRow| {
            use SideHit::*;
            !row.nested && matches!(row.hit, Favorite(_) | ColorLabel(_) | Drive(_) | Cloud(_))
        };
        let (mut rows, mut rail_lines, mut content) = (Vec::new(), Vec::new(), 0.);
        for group in groups {
            let mut entries = group.rows.iter().filter(has_icon).peekable();
            if entries.peek().is_some() && content > 0. {
                rail_lines.push(content + 5.);
                content += 10.;
            }
            for row in entries {
                let row_height = match row.hit {
                    SideHit::ColorLabel(_) => RAIL_LABEL_ROW * scale,
                    _ => pitch,
                };
                rows.push(Row {
                    hit: row.hit,
                    group: group.section,
                    nested: false,
                    top: content,
                    bottom: content + row_height,
                });
                content += row_height;
            }
        }
        let line = if show.home {
            header_rows[1]
        } else {
            header_rows[0]
        };
        let top = line + 1.;
        let bottom_line = (height - pitch - 9.).max(0.);
        let group_line = show.bin.then_some(bottom_line - pitch - 10.);
        let bottom = group_line.unwrap_or(bottom_line).max(top);
        let max_scroll = (content - (bottom - top)).max(0.);
        Self {
            header_rows,
            rail: true,
            row_scale: scale,
            viewport: [0., top, width, bottom],
            header_line: Some(line),
            group_line,
            bottom_line,
            scroll: scroll.clamp(0., max_scroll),
            max_scroll,
            rows,
            blocks: Vec::new(),
            rail_lines,
            show,
        }
    }

    /// Captions and entries from top to bottom, including those scrolled away.
    pub fn rows(&self) -> impl Iterator<Item = SideHit> + '_ {
        self.rows.iter().map(|row| row.hit)
    }
    /// The rows in sight. Use this instead of asking for every row by name: an
    /// open favorite can hold thousands of folders.
    pub fn visible_rows(&self) -> impl Iterator<Item = VisibleRow> + '_ {
        let [_, top, _, bottom] = self.viewport;
        let first = self
            .rows
            .partition_point(|row| self.content_y(row.bottom) <= top);
        self.rows[first..]
            .iter()
            .take_while(move |row| self.content_y(row.top) < bottom)
            .map(|row| VisibleRow {
                hit: row.hit,
                group: row.group,
                rect: self.row_rect(row),
            })
    }
    pub fn rail_lines(&self) -> impl Iterator<Item = f32> + '_ {
        self.rail_lines.iter().map(|&y| self.content_y(y))
    }

    // Rows share their edges, so fractional scrolling and font scaling never
    // make neighbors overlap through independent rounding.
    fn content_y(&self, offset: f32) -> f32 {
        self.viewport[1] - self.scroll + offset
    }
    fn row_rect(&self, row: &Row) -> [f32; 4] {
        self.content_rect(row.top, row.bottom)
    }
    fn content_rect(&self, top: f32, bottom: f32) -> [f32; 4] {
        let margin = if self.rail { 8. } else { 4. };
        [
            margin,
            self.content_y(top),
            self.viewport[2] - margin,
            self.content_y(bottom),
        ]
    }

    pub fn rect(&self, item: SideHit) -> Option<[f32; 4]> {
        if item.section().is_some() {
            let row = self.rows.iter().find(|row| row.hit == item)?;
            return Some(self.row_rect(row));
        }
        if self.rail {
            self.rail_button(item)
        } else {
            self.button(item)
        }
    }
    fn rail_button(&self, item: SideHit) -> Option<[f32; 4]> {
        let [tabs, address] = self.header_rows;
        let button = |y: f32| {
            let l = (RAIL - ADDRESS_BUTTON_DIP) / 2.;
            let t = y - ADDRESS_BUTTON_DIP / 2.;
            [l, t, l + ADDRESS_BUTTON_DIP, t + ADDRESS_BUTTON_DIP]
        };
        let cell = |y: f32| [8., y, self.viewport[2] - 8., y + RAIL_ROW * self.row_scale];
        match item {
            SideHit::Toggle => Some(button(tabs / 2.)),
            SideHit::Home if self.show.home => Some(button((tabs + address) / 2.)),
            SideHit::Bin => Some(cell(self.group_line? + 5.)),
            SideHit::Settings => Some(cell(self.bottom_line + 5.)),
            _ => None,
        }
    }
    fn button(&self, item: SideHit) -> Option<[f32; 4]> {
        use SideHit::*;
        let scale = self.row_scale;
        let row = |y, h| [4., y, self.viewport[2] - 4., y + h * scale];
        let button = |x| {
            [
                x,
                self.bottom_line + 5. * scale,
                x + 28.,
                self.bottom_line + 29. * scale,
            ]
        };
        match item {
            Toggle => {
                let [_, t, r, b] = row(12. * scale, 28.);
                Some([r - 28., t, r, b])
            }
            Home if self.show.home => {
                let [l, t, r, b] = row(12. * scale, 28.);
                Some([l, t, r - 32., b])
            }
            TagDot(i) if self.show.home && self.show.dots => {
                let (x, step) = dot_position(self.viewport[2], DOT_COLORS.len(), i)?;
                let half = (step / 2.).min(12.);
                Some([x - half, 42. * scale, x + half, 68. * scale])
            }
            Bin if self.show.bin => {
                let top = self.content_y(0.);
                Some(row(self.group_line.map_or(top, |y| y + 13.0 * scale), 36.0))
            }
            Help => Some(button(8.0)),
            Log => Some(button(40.0)),
            Workspace => Some(button(72.0)),
            Settings => Some(button(self.viewport[2] - 36.0)),
            _ => None,
        }
    }

    pub fn visible_rect(&self, item: SideHit) -> Option<[f32; 4]> {
        let rect = self.rect(item)?;
        let scrolls = item.section().is_some() || (item == SideHit::Bin && !self.rail);
        if scrolls {
            return self.clip_to_viewport(rect);
        }
        let [l, t, r, mut b] = rect;
        if !self.rail && matches!(item, SideHit::Toggle | SideHit::Home | SideHit::TagDot(_)) {
            b = b.min(self.bottom_line);
        }
        (b > t).then_some([l, t, r, b])
    }
    /// The part of a scrolling row that is in sight.
    pub fn clip_to_viewport(&self, [l, t, r, b]: [f32; 4]) -> Option<[f32; 4]> {
        let (t, b) = (t.max(self.viewport[1]), b.min(self.viewport[3]));
        (b > t).then_some([l, t, r, b])
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<SideHit> {
        use SideHit::*;
        let contains = |&h: &SideHit| {
            self.visible_rect(h)
                .is_some_and(|[l, t, r, b]| x >= l && x < r && y >= t && y < b)
        };
        if self.in_viewport([x, y]) {
            let row = self
                .rows
                .partition_point(|row| self.content_y(row.bottom) <= y);
            if let Some(row) = self.rows.get(row) {
                let [l, t, r, _] = self.row_rect(row);
                return (x >= l && x < r && y >= t).then_some(row.hit);
            }
            let on_bin = !self.rail && contains(&Bin);
            return on_bin.then_some(Bin);
        }
        if self.rail {
            return [Toggle, Home, Bin, Settings].into_iter().find(contains);
        }
        [Toggle, Home, Help, Log, Workspace, Settings]
            .into_iter()
            .chain((0..DOT_COLORS.len()).map(TagDot))
            .find(contains)
    }

    pub fn visible_sections(&self) -> impl Iterator<Item = Section> + '_ {
        self.blocks.iter().map(|block| block.section)
    }
    /// The caption of a group together with its rows.
    pub fn group_rect(&self, section: Section) -> Option<[f32; 4]> {
        let block = self.blocks.iter().find(|block| block.section == section)?;
        Some(self.content_rect(block.top, block.bottom))
    }
    pub fn in_viewport(&self, [x, y]: [f32; 2]) -> bool {
        let [l, t, r, b] = self.viewport;
        x >= l && x < r && y >= t && y < b
    }
    pub fn insertion_line_y(&self, line: f32) -> f32 {
        let [_, top, _, bottom] = self.viewport;
        if bottom - top < 2. || line <= top - 1. || line >= bottom + 1. {
            return line;
        }
        line.clamp(top + 1., bottom - 1.)
    }
    /// Where a dragged group would land: its new neighbor below (`None` at the
    /// end) and the height of the insertion line.
    pub fn section_slot(&self, source: Section, y: f32) -> Option<(Option<Section>, f32)> {
        if !(self.viewport[1]..self.viewport[3]).contains(&y) {
            return None;
        }
        let from = self.visible_sections().position(|s| s == source)?;
        let slot = self
            .blocks
            .partition_point(|block| self.content_y((block.top + block.bottom) * 0.5) <= y);
        if slot == from || slot == from + 1 {
            return None;
        }
        let line = slot.checked_sub(1).map_or(0., |i| self.blocks[i].bottom);
        let before = self.blocks.get(slot).map(|block| block.section);
        Some((before, self.content_y(line)))
    }
    /// Where a dragged entry would land. The pointer picks the gap above or below
    /// the row it is on, whichever is nearer.
    pub fn entry_slot(&self, source: SideHit, y: f32) -> Option<EntrySlot> {
        let [_, top, _, bottom] = self.viewport;
        let end = self.content_y(self.rows.last()?.bottom) + ENTRY_HEIGHT * self.row_scale * 0.5;
        if self.rail || !(top..bottom).contains(&y) || y > end {
            return None;
        }
        let mut below = self
            .rows
            .partition_point(|row| self.content_y((row.top + row.bottom) * 0.5) <= y);
        // Folders listed inside a favorite are not a place for other entries.
        while self.rows.get(below).is_some_and(|row| row.nested) {
            below += 1;
        }
        let above = self.rows[..below].last()?;
        let block = self.blocks.iter().find(|b| b.section == above.group)?;
        if !block.expanded {
            // The entry would disappear in the collapsed group.
            return None;
        }
        let after = self.entry_above(below);
        let source_row = self.rows.iter().position(|row| row.hit == source)?;
        let stays = self.rows[source_row].group == above.group
            && (after == Some(source) || after == self.entry_above(source_row));
        (!stays).then_some(EntrySlot {
            section: above.group,
            after,
            line: self.content_y(above.bottom),
        })
    }
    /// The entry above row `index`, or `None` when that is a caption.
    fn entry_above(&self, index: usize) -> Option<SideHit> {
        let above = self.rows[..index].iter().rfind(|row| !row.nested)?;
        above.hit.index().is_some().then_some(above.hit)
    }
}

pub fn keep_scroll(old_scroll: f32, new_layout: &SidebarLayout) -> f32 {
    old_scroll.clamp(0.0, new_layout.max_scroll)
}

#[derive(Default)]
pub struct Debounce(Option<u64>);

impl Debounce {
    pub fn signal(&mut self, now: u64) -> u64 {
        let due = now.saturating_add(DEBOUNCE_MS);
        self.0 = Some(due);
        due
    }

    pub fn fire(&mut self, now: u64) -> bool {
        self.0.is_some_and(|due| now >= due) && self.fire_timer()
    }

    /// The window timer is itself the clock and can arrive a tick before Instant is due.
    pub fn fire_timer(&mut self) -> bool {
        self.0.take().is_some()
    }
}

pub struct DriveMask(u32);

impl DriveMask {
    pub fn new(mask: u32) -> Self {
        Self(mask)
    }

    pub fn changed(&mut self, mask: u32) -> bool {
        std::mem::replace(&mut self.0, mask) != mask
    }
}

pub fn badge_text(items: Option<u64>) -> Option<String> {
    items
        .filter(|&count| count > 0)
        .map(|count| count.to_string())
}

pub fn bin_glyph(_items: Option<u64>) -> u16 {
    0xE74D
}

pub fn bin_full(items: Option<u64>) -> bool {
    items.is_some_and(|count| count > 0)
}

pub fn bin_drop_spec(paths: Vec<PathBuf>) -> Option<JobSpec> {
    (!paths.is_empty()).then_some(JobSpec::Delete {
        paths,
        recycle: true,
    })
}

#[cfg(test)]
mod tests;
