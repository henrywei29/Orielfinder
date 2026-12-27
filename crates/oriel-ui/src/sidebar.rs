//! Sidebar layout and event rules in window DIPs, with no HWND dependencies.

use crate::geometry::Rect;
use oriel_ops::jobs::JobSpec;
use std::path::PathBuf;

pub const DEFAULT_WIDTH: f32 = 200.0;
pub const MIN_WIDTH: f32 = 150.0;
pub const MAX_WIDTH: f32 = 400.0;
pub const SPLITTER: f32 = 6.0;
/// Total width of the icon rail that replaces the collapsed sidebar.
pub const RAIL: f32 = 56.0;
pub(crate) const RAIL_ROW: f32 = 38.0;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Favorites,
    Labels,
    Drives,
    Cloud,
    Network,
}

impl Section {
    pub const ALL: [Self; 5] = [
        Self::Favorites,
        Self::Labels,
        Self::Drives,
        Self::Cloud,
        Self::Network,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Favorites => "favorites",
            Self::Labels => "labels",
            Self::Drives => "drives",
            Self::Cloud => "cloud",
            Self::Network => "network",
        }
    }
    pub fn header(self) -> SideHit {
        match self {
            Self::Favorites => SideHit::FavoritesCaption,
            Self::Labels => SideHit::ColorLabelsToggle,
            Self::Drives => SideHit::GroupToggle,
            Self::Cloud => SideHit::CloudToggle,
            Self::Network => SideHit::NetworkCaption,
        }
    }
    pub fn item(self, i: usize) -> SideHit {
        match self {
            Self::Favorites => SideHit::Favorite(i),
            Self::Labels => SideHit::ColorLabel(i),
            Self::Drives => SideHit::Drive(i),
            Self::Cloud => SideHit::Cloud(i),
            Self::Network => SideHit::Network(i),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Show {
    pub sections: [Section; 5],
    pub labels: [u8; 7],
    pub dots: bool,
    pub color_labels: bool,
    pub labels_expanded: bool,
    pub home: bool,
    pub favorites: Option<usize>,
    pub drives: bool,
    pub cloud: Option<usize>,
    pub cloud_expanded: bool,
    pub network: Option<usize>,
    pub network_expanded: bool,
    pub bin: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// Icon rows of the rail, as offsets from the start of the scrollable content.
#[derive(Clone)]
struct Rail {
    rows: Vec<(SideHit, f32)>,
    lines: Vec<f32>,
}

#[derive(Clone)]
pub struct SidebarLayout {
    rail: Option<Rail>,
    row_scale: f32,
    pub viewport: [f32; 4],
    pub header_line: Option<f32>,
    pub group_line: Option<f32>,
    pub bottom_line: f32,
    pub scroll: f32,
    pub max_scroll: f32,
    // Unscaled offsets relative to the start of the scrollable content.
    blocks: [Option<(f32, usize)>; 5],
    show: Show,
}

impl SidebarLayout {
    pub fn compute_scaled(
        width: f32,
        height: f32,
        scroll: f32,
        expanded: bool,
        show: Show,
        drive_count: usize,
        row_scale: f32,
    ) -> Self {
        let row_scale = row_scale.max(1.);
        // Keep the pin accessible even when the Home shortcut is disabled.
        let mut layout = Self::compute(
            width,
            height / row_scale,
            scroll / row_scale,
            expanded,
            Show {
                home: true,
                dots: show.home && show.dots,
                ..show
            },
            drive_count,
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
    }
    pub fn compute(
        width: f32,
        height: f32,
        scroll: f32,
        expanded: bool,
        mut show: Show,
        drive_count: usize,
    ) -> Self {
        show.cloud = show.cloud.filter(|&n| n > 0);
        show.network = show.network.filter(|&n| n > 0);
        let mut blocks = [None; 5];
        let mut content = 0.;
        for section in show.sections {
            let rows = match section {
                Section::Favorites => show.favorites,
                Section::Labels => {
                    show.color_labels
                        .then_some(if show.labels_expanded { 7 } else { 0 })
                }
                Section::Drives => show
                    .drives
                    .then_some(if expanded { drive_count } else { 0 }),
                Section::Cloud => show.cloud.map(|n| if show.cloud_expanded { n } else { 0 }),
                Section::Network => show
                    .network
                    .map(|n| if show.network_expanded { n } else { 0 }),
            };
            if let Some(count) = rows {
                blocks[section as usize] = Some((content, count));
                content += Self::header_height(section) + 26. * count as f32;
            }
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
            rail: None,
            row_scale: 1.,
            viewport: [0.0, top, width, bottom],
            header_line: show.home.then_some(top - 1.),
            group_line: (separator > 0.).then_some(top - scroll + content + 12.),
            bottom_line,
            scroll,
            max_scroll,
            blocks,
            show,
        }
    }

    /// The collapsed sidebar: the narrow icon bar (`RAIL`) or the slid-out panel
    /// showing names beside the same fixed icons. Collapsed groups are listed too,
    /// because there are no captions to expand them with.
    pub fn rail(
        width: f32,
        height: f32,
        scroll: f32,
        show: Show,
        favorites: &[usize],
        drive_count: usize,
        row_scale: f32,
    ) -> Self {
        let width = width.max(RAIL);
        let scale = row_scale.max(1.);
        let pitch = RAIL_ROW * scale;
        let (mut rows, mut lines, mut content) = (Vec::new(), Vec::new(), 0.);
        for section in show.sections {
            let items: Vec<usize> = match section {
                Section::Favorites if show.favorites.is_some() => favorites.to_vec(),
                Section::Drives if show.drives => (0..drive_count).collect(),
                Section::Cloud => (0..show.cloud.unwrap_or(0)).collect(),
                _ => Vec::new(),
            };
            if !items.is_empty() && content > 0. {
                lines.push(content + 5.);
                content += 10.;
            }
            for index in items {
                rows.push((section.item(index), content));
                content += pitch;
            }
        }
        let top = 49. * scale;
        let bottom_line = (height - pitch - 9.).max(0.);
        let group_line = show.bin.then_some(bottom_line - pitch - 10.);
        let bottom = group_line.unwrap_or(bottom_line).max(top);
        let max_scroll = (content - (bottom - top)).max(0.);
        Self {
            rail: Some(Rail { rows, lines }),
            row_scale: scale,
            viewport: [0., top, width, bottom],
            header_line: Some(top - 1.),
            group_line,
            bottom_line,
            scroll: scroll.clamp(0., max_scroll),
            max_scroll,
            blocks: [None; 5],
            show,
        }
    }
    /// Icon rows inside the scrolling part of the rail; empty for the full sidebar.
    pub fn rail_rows(&self) -> impl Iterator<Item = SideHit> + '_ {
        self.rail.iter().flat_map(|r| r.rows.iter().map(|r| r.0))
    }
    pub fn rail_lines(&self) -> impl Iterator<Item = f32> + '_ {
        let top = self.viewport[1] - self.scroll;
        self.rail
            .iter()
            .flat_map(move |r| r.lines.iter().map(move |y| top + y))
    }
    fn rail_rect(&self, rail: &Rail, item: SideHit) -> Option<[f32; 4]> {
        let cell = |y: f32| [8., y, self.viewport[2] - 8., y + RAIL_ROW * self.row_scale];
        Some(match item {
            SideHit::Toggle => [14., 12. * self.row_scale, 42., 40. * self.row_scale],
            SideHit::Bin => cell(self.group_line? + 5.),
            SideHit::Settings => cell(self.bottom_line + 5.),
            _ => {
                let row = rail.rows.iter().find(|r| r.0 == item)?;
                cell(self.viewport[1] - self.scroll + row.1)
            }
        })
    }

    pub fn rect(&self, item: SideHit) -> Option<[f32; 4]> {
        use SideHit::*;
        if let Some(rail) = &self.rail {
            return self.rail_rect(rail, item);
        }
        let scale = self.row_scale;
        let top = self.viewport[1] - self.scroll;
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
            TagDot(i) if self.show.home && self.show.dots && i < 8 => {
                let w = self.viewport[2] / 8.;
                Some([w * i as f32, 42. * scale, w * (i + 1) as f32, 68. * scale])
            }
            h if h.section().is_some() => {
                let section = h.section()?;
                let (offset, count) = self.blocks[section as usize]?;
                let first = offset + Self::header_height(section);
                if let Some(i) = h.index() {
                    let pos = if section == Section::Labels {
                        self.show
                            .labels
                            .iter()
                            .position(|&label| label as usize == i)?
                    } else {
                        i
                    };
                    (pos < count).then(|| self.content_row(first + 26. * pos as f32, 26.))
                } else {
                    Some(self.content_row(first - 24., 24.))
                }
            }
            Bin if self.show.bin => {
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
        let mut rect = self.rect(item)?;
        if self.rail.is_some() {
            if item.section().is_some() {
                rect[1] = rect[1].max(self.viewport[1]);
                rect[3] = rect[3].min(self.viewport[3]);
            }
        } else if matches!(
            item,
            SideHit::FavoritesCaption
                | SideHit::ColorLabel(_)
                | SideHit::ColorLabelsToggle
                | SideHit::Favorite(_)
                | SideHit::GroupToggle
                | SideHit::Drive(_)
                | SideHit::CloudToggle
                | SideHit::Cloud(_)
                | SideHit::NetworkCaption
                | SideHit::Network(_)
                | SideHit::Bin
        ) {
            rect[1] = rect[1].max(self.viewport[1]);
            rect[3] = rect[3].min(self.viewport[3]);
        } else if matches!(item, SideHit::Toggle | SideHit::Home | SideHit::TagDot(_)) {
            rect[3] = rect[3].min(self.bottom_line);
        }
        (rect[3] > rect[1]).then_some(rect)
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<SideHit> {
        use SideHit::*;
        let contains = |&h: &SideHit| {
            self.visible_rect(h)
                .is_some_and(|[l, t, r, b]| x >= l && x < r && y >= t && y < b)
        };
        if self.rail.is_some() {
            return [Toggle, Bin, Settings]
                .into_iter()
                .chain(self.rail_rows())
                .find(contains);
        }
        if self.in_viewport([x, y]) {
            for s in self.visible_sections() {
                let (offset, count) = self.blocks[s as usize]?;
                let first = self.content_y(offset + Self::header_height(s));
                if y < first {
                    return Some(s.header()).filter(contains);
                }
                let i = ((y - first) / (26. * self.row_scale)).floor() as usize;
                if i < count {
                    let index = if s == Section::Labels {
                        self.show.labels[i] as usize
                    } else {
                        i
                    };
                    return Some(s.item(index)).filter(contains);
                }
            }
            return Some(Bin).filter(contains);
        }
        [
            Toggle,
            Home,
            TagDot((x / (self.viewport[2] / 8.)).floor() as usize),
            Help,
            Log,
            Workspace,
            Settings,
        ]
        .into_iter()
        .find(contains)
    }

    // Project shared edges once, so fractional scroll and font scaling never
    // make adjacent rows overlap through independent rounding.
    fn content_y(&self, offset: f32) -> f32 {
        self.viewport[1] - self.scroll + offset * self.row_scale
    }
    fn content_row(&self, offset: f32, height: f32) -> [f32; 4] {
        [
            4.,
            self.content_y(offset),
            self.viewport[2] - 4.,
            self.content_y(offset + height),
        ]
    }
    fn header_height(s: Section) -> f32 {
        if s == Section::Labels {
            25.
        } else {
            24.
        }
    }

    pub fn visible_sections(&self) -> impl Iterator<Item = Section> + '_ {
        self.show
            .sections
            .into_iter()
            .filter(|s| self.blocks[*s as usize].is_some())
    }
    pub fn block(&self, s: Section) -> Option<[f32; 4]> {
        let (offset, count) = self.blocks[s as usize]?;
        Some(self.content_row(offset, Self::header_height(s) + 26. * count as f32))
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
    pub fn section_slot(&self, source: Section, y: f32) -> Option<(usize, f32)> {
        if !(self.viewport[1]..self.viewport[3]).contains(&y) {
            return None;
        }
        let from = self.visible_sections().position(|s| s == source)?;
        let mut slot = 0;
        let mut line = self.viewport[1] - self.scroll;
        for s in self.visible_sections() {
            let [_, top, _, bottom] = self.block(s)?;
            if y < (top + bottom) * 0.5 {
                break;
            }
            slot += 1;
            line = bottom;
        }
        (slot != from && slot != from + 1).then_some((slot, line))
    }
    pub fn item_slot(&self, s: Section, count: usize, from: usize, y: f32) -> Option<(usize, f32)> {
        let [_, top, _, bottom] = self.block(s)?;
        let pitch = 26. * self.row_scale;
        if !(self.viewport[1]..self.viewport[3]).contains(&y)
            || from >= count
            || self.blocks[s as usize]?.1 != count
            || y < top
            || y > bottom + pitch * 0.5
        {
            return None;
        }
        let first = self.rect(s.header())?[3];
        let slot = (((y - first) / pitch).round() as usize).min(count);
        (slot != from && slot != from + 1).then_some((slot, first + slot as f32 * pitch))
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
