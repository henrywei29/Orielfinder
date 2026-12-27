//! Home data, geometry, keyboard navigation and cached drawing; no Win32.
use crate::{strings::Strings, theme, views::scroll::contains};
use oriel_core::{settings::RecentItem, view_mode::Metrics};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
use oriel_shell::home::{DriveInfo, DriveKind, FavoritesSource, HomeData, HomeEvent};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionKind {
    Devices,
    Cloud,
    Network,
    Favorites,
    Recent,
}

fn recent_name(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    text.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(&text)
        .to_owned()
}
pub struct Section {
    pub kind: SectionKind,
    pub rect: [f32; 4],
}
pub struct Card {
    pub rect: [f32; 4],
    pub path: PathBuf,
    section: SectionKind,
    drive: Option<DriveInfo>,
    name: String,
    file: bool,
    date: String,
}
impl Card {
    pub(crate) fn name(&self) -> &str {
        &self.name
    }
    pub fn section(&self) -> SectionKind {
        self.section
    }
    pub(crate) fn is_dir(&self) -> bool {
        !self.file
    }
    pub(crate) fn help(&self) -> String {
        if self.date.is_empty() {
            return self.path.to_string_lossy().into_owned();
        }
        format!("{}  {}", self.date, self.path.display())
    }
    pub fn drive(&self) -> Option<&DriveInfo> {
        self.drive.as_ref()
    }
    /// False if the user did not choose an icon for this folder or drive.
    fn draw_chosen_icon(&self, frame: &Frame<'_>, rect: [f32; 4], ink: u32) -> bool {
        use crate::window::folder_icons;
        !self.file && folder_icons::draw(frame, &self.path, rect, ink, 1.).is_some()
    }
}
struct CardText {
    name: TextLayout,
    size: Option<TextLayout>,
    icon: TextLayout,
    icon_color: u32,
    parent: Option<TextLayout>,
}
fn recent_columns(width: f32, m: Metrics) -> [f32; 3] {
    let available = (width - m.icon_font - 24.).max(1.);
    let date = 13. * m.secondary_font;
    let name_min = 12. * m.item_font;
    if available < name_min + date {
        return [available, 0., 0.];
    }
    let rest = available - date;
    if rest < 2. * name_min {
        return [rest, date, 0.];
    }
    [rest * 0.5, date, rest * 0.5]
}
struct Texts {
    sections: Vec<TextLayout>,
    cards: Vec<CardText>,
    /// Glyph of the drive cards' "show disk usage" button.
    disk: Option<TextLayout>,
}
pub struct HomePage {
    pub(crate) uia_generation: u64,
    pub(crate) selection: super::selection::Selection,
    pub data: HomeData,
    pub generation: u64,
    pub rect: [f32; 4],
    pub scroll: f32,
    pub cards: Vec<Card>,
    pub sections: Vec<Section>,
    pub focus: Option<usize>,
    pub hover: Hover,
    favorites: crate::window::favorites::View,
    pub(super) recent: Vec<RecentItem>,
    show_extensions: bool,
    pub(super) revision: u64,
    pub(crate) recent_generation: Option<u64>,
    content_bottom: f32,
    dpi: u32,
    metrics: Metrics,
    geometry_dirty: bool,
    texts: Option<Texts>,
}
impl Default for HomePage {
    fn default() -> Self {
        Self {
            uia_generation: 0,
            selection: Default::default(),
            data: HomeData {
                drives: crate::window::network::drives(),
                cloud: vec![],
                favorites: vec![],
                favorites_source: FavoritesSource::KnownFolders,
            },
            generation: 0,
            rect: [0.; 4],
            scroll: 0.,
            cards: vec![],
            sections: vec![],
            focus: None,
            hover: Hover::default(),
            favorites: Default::default(),
            recent: Vec::new(),
            show_extensions: true,
            revision: 0,
            recent_generation: None,
            content_bottom: 0.,
            dpi: 0,
            metrics: Metrics::new(0., 0.),
            geometry_dirty: true,
            texts: None,
        }
    }
}
pub fn drive_name(d: &DriveInfo, strings: &Strings) -> String {
    if d.letter == '\0' {
        return d.label.clone();
    }
    if d.kind == DriveKind::Network {
        if let Some(unc) = d.unc.as_deref().filter(|s| !s.is_empty()) {
            let share = unc
                .trim_end_matches('\\')
                .rsplit('\\')
                .next()
                .unwrap_or(unc);
            return format!("{share} ({unc}) ({}:)", d.letter);
        }
    }
    let label = if d.label.trim().is_empty() {
        strings.drive_kind(d.kind)
    } else {
        &d.label
    };
    format!("{label} ({}:)", d.letter)
}
fn format_size(n: u64) -> String {
    let mut value = n as f64;
    let units = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut unit = 0;
    while value >= 1024. && unit + 1 < units.len() {
        value /= 1024.;
        unit += 1;
    }
    format!("{value:.1} {}", units[unit])
}
pub fn size_text(d: &DriveInfo, strings: &Strings) -> Option<String> {
    Some(strings.home_size(&format_size(d.free?), &format_size(d.total?)))
}
pub(crate) fn drive_glyph(kind: DriveKind) -> u16 {
    match kind {
        DriveKind::Removable => 0xe88e,
        DriveKind::CdRom => 0xe958,
        DriveKind::Network => 0xe8ce,
        _ => 0xeda2,
    }
}
pub fn usage(d: &DriveInfo, section: SectionKind) -> Option<f32> {
    (section == SectionKind::Devices && d.kind != DriveKind::Network)
        .then(|| d.usage_percent())
        .flatten()
}
pub struct CardColors {
    pub border: u32,
    pub focus: u32,
    pub shadow: bool,
}
pub fn card_colors(highlight: Option<u32>, hovered: bool) -> CardColors {
    CardColors {
        border: highlight.map_or(
            crate::theme::palette()
                .border_subtle
                .blend_over(crate::theme::palette().content.rgb),
            |h| {
                if hovered {
                    h
                } else {
                    theme::palette().text_primary.rgb
                }
            },
        ),
        focus: highlight.unwrap_or(theme::palette().accent.rgb),
        shadow: highlight.is_none(),
    }
}
fn scrolled(r: [f32; 4], scroll: f32) -> [f32; 4] {
    [r[0], r[1] - scroll, r[2], r[3] - scroll]
}
impl HomePage {
    pub(super) fn icon_dip(&self) -> f32 {
        self.metrics.icon_font
    }
    pub(crate) fn relocalize(&mut self) {
        self.texts = None;
    }
    pub(crate) fn set_network(&mut self, network: Vec<DriveInfo>) {
        let mut drives: Vec<_> = self
            .data
            .drives
            .iter()
            .filter(|d| d.kind != DriveKind::Network)
            .cloned()
            .collect();
        drives.extend(network);
        if self.data.drives != drives {
            self.data.drives = drives;
            self.geometry_dirty = true;
            self.texts = None;
        }
    }
    pub(crate) fn set_cloud(&mut self, cloud: Vec<DriveInfo>) {
        if self.data.cloud != cloud {
            self.data.cloud = cloud;
            self.geometry_dirty = true;
            self.texts = None;
        }
    }
    pub(crate) fn sync_recent(&mut self, store: &oriel_core::settings::SettingsStore) -> bool {
        let generation = store.recent_items_generation();
        if self.recent_generation == Some(generation) {
            return false;
        }
        self.recent_generation = Some(generation);
        self.set_recent(store.recent_items().local().to_vec())
    }
    pub(super) fn show_extensions(&mut self, show: bool) -> bool {
        if self.show_extensions == show {
            return false;
        }
        self.show_extensions = show;
        if !self.recent.iter().any(|i| !i.is_dir) {
            return false;
        }
        self.geometry_dirty = true;
        true
    }
    pub(super) fn set_recent(&mut self, items: Vec<RecentItem>) -> bool {
        if self.recent == items {
            return false;
        }
        self.recent = items;
        self.revision = self.revision.wrapping_add(1);
        self.geometry_dirty = true;
        self.hover.clear();
        self.texts = None;
        true
    }
    pub(crate) fn recent_heading(&self) -> Option<[f32; 4]> {
        self.sections
            .last()
            .filter(|s| s.kind == SectionKind::Recent)
            .map(|s| scrolled(s.rect, self.scroll))
    }
    pub(crate) fn hit_recent_heading(&self, x: f32, y: f32) -> bool {
        contains(self.rect, x, y) && self.recent_heading().is_some_and(|r| contains(r, x, y))
    }
    pub(crate) fn sync_favorites(&mut self, next: crate::window::favorites::View) -> bool {
        let layout_changed = !std::sync::Arc::ptr_eq(&next.items, &self.favorites.items)
            || !std::sync::Arc::ptr_eq(&next.known, &self.favorites.known);
        let changed = layout_changed || !std::sync::Arc::ptr_eq(&next.icons, &self.favorites.icons);
        if layout_changed {
            self.data.favorites = next.items.as_ref().clone();
            self.geometry_dirty = true;
            self.texts = None;
        }
        self.favorites = next;
        changed
    }
    pub(crate) fn favorite_style<'a>(&self, card: &'a Card, strings: &Strings) -> (&'a str, u32) {
        let kind = crate::window::favorites::kind(&self.favorites.known, &card.path);
        (
            strings.favorite_name(kind, &card.name),
            crate::theme::badges::favorite(kind),
        )
    }
    pub(crate) fn snapshot_paint_ms(&self) -> Option<u128> {
        if self.favorites.snapshot_pending()
            && self.texts.is_some()
            && self.cards.iter().enumerate().any(|(i, c)| {
                let r = self.screen_rect(i);
                c.section == SectionKind::Favorites && r[1] < self.rect[3] && r[3] > self.rect[1]
            })
        {
            self.favorites.first_snapshot_paint_ms()
        } else {
            None
        }
    }
    #[cfg(not(feature = "release"))]
    pub(crate) fn has_favorite_icon(&self, card: &Card) -> bool {
        self.favorites
            .icons
            .get(&card.path)
            .is_some_and(Option::is_some)
    }
    pub fn apply(&mut self, event: HomeEvent) -> bool {
        if event.generation() != self.generation {
            return false;
        }
        match event {
            HomeEvent::Drives { drives, cloud, .. } => {
                if self.data.drives == drives && self.data.cloud == cloud {
                    return false;
                }
                self.data.drives = drives;
                self.data.cloud = cloud;
            }
            HomeEvent::Favorites {
                favorites, source, ..
            } => {
                self.data.favorites = favorites;
                self.data.favorites_source = source;
            }
        }
        self.geometry_dirty = true;
        self.texts = None;
        true
    }
    /// Input rectangle is physical pixels. All page geometry is stored in DIP.
    pub fn layout(&mut self, rect: [f32; 4], dpi: u32, metrics: Metrics) {
        let scale = dpi.max(96) as f32 / 96.;
        let rect = rect.map(|v| v / scale);
        if !self.geometry_dirty && self.rect == rect && self.dpi == dpi && self.metrics == metrics {
            return;
        }
        let text_changed = self.geometry_dirty
            || self.dpi != dpi
            || self.metrics.zoom != metrics.zoom
            || (self.rect[2] - self.rect[0]) != (rect[2] - rect[0]);
        let focus = self.focus.and_then(|i| {
            let card = self.cards.get(i)?;
            let ordinal = self.cards[..i]
                .iter()
                .rev()
                .take_while(|c| c.section == card.section)
                .count();
            Some((card.section, card.path.clone(), ordinal))
        });
        self.rect = rect;
        self.dpi = dpi;
        self.metrics = metrics;
        if crate::window::uia::active() {
            self.uia_generation += 1;
            self.selection = Default::default();
        }
        self.cards.clear();
        self.sections.clear();
        self.hover.clear();
        let mut y = rect[1] + 24.;
        let gap = 8. + metrics.spacing;
        for kind in [
            SectionKind::Devices,
            SectionKind::Cloud,
            SectionKind::Network,
            SectionKind::Favorites,
            SectionKind::Recent,
        ] {
            let entries: Vec<(PathBuf, String, Option<DriveInfo>)> = match kind {
                SectionKind::Recent => self
                    .recent
                    .iter()
                    .map(|item| (item.path.clone(), recent_name(&item.path), None))
                    .collect(),
                SectionKind::Favorites => self
                    .data
                    .favorites
                    .iter()
                    .map(|f| (f.path.clone(), f.name.clone(), None))
                    .collect(),
                _ => {
                    let drives = if kind == SectionKind::Cloud {
                        &self.data.cloud
                    } else {
                        &self.data.drives
                    };
                    drives
                        .iter()
                        .filter(|d| {
                            kind == SectionKind::Cloud
                                || (d.kind == DriveKind::Network) == (kind == SectionKind::Network)
                        })
                        .map(|d| (d.root.clone(), String::new(), Some(d.clone())))
                        .collect()
                }
            };
            if entries.is_empty()
                && matches!(
                    kind,
                    SectionKind::Cloud | SectionKind::Network | SectionKind::Recent
                )
            {
                continue;
            }
            self.sections.push(Section {
                kind,
                rect: [
                    rect[0] + 32.,
                    y,
                    (rect[2] - 32.).max(rect[0] + 33.),
                    y + 20. + metrics.zoom,
                ],
            });
            y += 32. + metrics.zoom;
            let left = rect[0] + 32.;
            let right = rect[2] - 32.;
            if kind == SectionKind::Recent {
                for ((path, mut name, _), item) in entries.into_iter().zip(&self.recent) {
                    if !item.is_dir && !self.show_extensions {
                        if let Some(dot) = name.rfind('.').filter(|&d| d > 0) {
                            name.truncate(dot);
                        }
                    }
                    let date = if item.time == 0 {
                        String::new()
                    } else {
                        crate::window::platform::date(
                            item.time
                                .saturating_add(11_644_473_600_000)
                                .saturating_mul(10_000),
                        )
                    };
                    self.cards.push(Card {
                        rect: [left, y, right.max(left + 1.), y + metrics.row],
                        path,
                        section: kind,
                        drive: None,
                        name,
                        file: !item.is_dir,
                        date,
                    });
                    y += metrics.row;
                }
                y += 24.;
                continue;
            }
            let mut x = left;
            let width = if kind == SectionKind::Favorites {
                120.
            } else {
                220.
            };
            let populated = !entries.is_empty();
            for (path, name, drive) in entries {
                if x > left && x + width > right {
                    x = left;
                    y += 80. + gap;
                }
                self.cards.push(Card {
                    rect: [x, y, x + width, y + 80.],
                    path,
                    section: kind,
                    drive,
                    name,
                    file: false,
                    date: String::new(),
                });
                x += width + gap;
            }
            if populated {
                y += 80. + gap;
            }
            y += 24.;
        }
        self.content_bottom = y;
        self.geometry_dirty = false;
        if text_changed {
            self.texts = None;
        }
        self.focus = focus.and_then(|(kind, path, ordinal)| {
            let key = oriel_core::favorites::path_key(&path);
            self.cards
                .iter()
                .position(|c| {
                    c.section == kind
                        && (c.path == path || oriel_core::favorites::path_key(&c.path) == key)
                })
                .or_else(|| {
                    if kind != SectionKind::Recent || self.recent.is_empty() {
                        return None;
                    }
                    Some(self.cards.len() - self.recent.len() + ordinal.min(self.recent.len() - 1))
                })
        });
        self.clamp_scroll();
    }
    pub fn max_scroll(&self) -> f32 {
        (self.content_bottom - self.rect[3]).max(0.)
    }
    pub fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.clamp(0., self.max_scroll());
    }
    pub fn screen_rect(&self, index: usize) -> [f32; 4] {
        scrolled(self.cards[index].rect, self.scroll)
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        if !contains(self.rect, x, y) {
            return None;
        }
        self.cards
            .iter()
            .position(|c| contains(c.rect, x, y + self.scroll))
    }
    /// The "show disk usage" button of a local drive card (screen DIPs).
    pub(crate) fn disk_rect(&self, index: usize) -> Option<[f32; 4]> {
        let card = self.cards.get(index)?;
        let drive = card.drive.as_ref()?;
        if card.section != SectionKind::Devices
            || !matches!(drive.kind, DriveKind::Fixed | DriveKind::Removable)
            || !super::disk_view::local(&card.path)
        {
            return None;
        }
        let [_, t, r, _] = self.screen_rect(index);
        Some([r - 34., t + 6., r - 8., t + 32.])
    }
    pub(crate) fn hit_disk(&self, x: f32, y: f32) -> Option<usize> {
        self.hit(x, y)
            .filter(|&i| self.disk_rect(i).is_some_and(|r| contains(r, x, y)))
    }
    pub fn wheel(&mut self, delta: i16, lines: u32) -> bool {
        let before = self.scroll;
        let distance = if lines == u32::MAX {
            self.rect[3] - self.rect[1]
        } else {
            lines as f32 * 16.
        };
        self.scroll -= f32::from(delta) / 120. * distance;
        self.clamp_scroll();
        if before != self.scroll {
            self.hover.clear();
        }
        before != self.scroll
    }
    pub(crate) fn ensure_focus(&mut self) {
        let Some(c) = self.focus.and_then(|i| self.cards.get(i)) else {
            return;
        };
        let before = self.scroll;
        if c.rect[1] - self.scroll < self.rect[1] {
            self.scroll = c.rect[1] - self.rect[1];
        }
        if c.rect[3] - self.scroll > self.rect[3] {
            self.scroll = c.rect[3] - self.rect[3];
        }
        self.clamp_scroll();
        if self.scroll != before {
            self.hover.clear();
        }
    }
    pub fn key(&mut self, vk: u16) -> Option<PathBuf> {
        if self.cards.is_empty() {
            return None;
        }
        if matches!(vk, 13 | 32) {
            return self
                .focus
                .and_then(|i| self.cards.get(i))
                .map(|c| c.path.clone());
        }
        let n = self.cards.len();
        let current = self.focus.unwrap_or(0).min(n - 1);
        let next = if self.focus.is_none() && matches!(vk, 0x25..=0x28) {
            0
        } else {
            match vk {
                0x24 => 0,
                0x23 => n - 1,
                0x25 => current.saturating_sub(1),
                0x27 => (current + 1).min(n - 1),
                0x26 | 0x28 => {
                    let r = self.cards[current].rect;
                    let down = vk == 0x28;
                    let row = self
                        .cards
                        .iter()
                        .filter(|c| {
                            if down {
                                c.rect[1] > r[1]
                            } else {
                                c.rect[1] < r[1]
                            }
                        })
                        .map(|c| c.rect[1])
                        .min_by(|a, b| if down { a.total_cmp(b) } else { b.total_cmp(a) });
                    row.and_then(|y| {
                        self.cards
                            .iter()
                            .enumerate()
                            .filter(|(_, c)| c.rect[1] == y)
                            .min_by(|(_, a), (_, b)| {
                                ((a.rect[0] + a.rect[2]) - (r[0] + r[2]))
                                    .abs()
                                    .total_cmp(&((b.rect[0] + b.rect[2]) - (r[0] + r[2])).abs())
                            })
                            .map(|(i, _)| i)
                    })
                    .unwrap_or(current)
                }
                0x21 | 0x22 => {
                    let step =
                        (self.rect[3] - self.rect[1]).max(1.) * if vk == 0x22 { 1. } else { -1. };
                    let r = self.cards[current].rect;
                    let target = r[1] + step;
                    self.scroll += step;
                    self.clamp_scroll();
                    self.cards
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| {
                            let dist = |c: &Card| {
                                (c.rect[1] - target).abs() * 10000.
                                    + ((c.rect[0] + c.rect[2]) - (r[0] + r[2])).abs()
                            };
                            dist(a).total_cmp(&dist(b))
                        })
                        .map_or(current, |(i, _)| i)
                }
                _ => return None,
            }
        };
        self.focus = Some(next);
        self.ensure_focus();
        if vk == 0x24 {
            self.scroll = 0.;
        }
        if vk == 0x23 {
            self.scroll = self.max_scroll();
        }
        None
    }
    pub fn prepare(&mut self, engine: &TextEngine, strings: &Strings) -> windows::core::Result<()> {
        if self.texts.is_some() {
            return Ok(());
        }
        let make = |s: &str, w: f32, h: f32, style, size| {
            engine.layout_sized(
                &s.encode_utf16().collect::<Vec<_>>(),
                w,
                h,
                style,
                false,
                Some(size),
            )
        };
        let mut sections = Vec::new();
        for s in &self.sections {
            sections.push(make(
                strings.home_sections()[s.kind as usize],
                s.rect[2] - s.rect[0],
                20. + self.metrics.zoom,
                TextStyle::Header,
                16. + self.metrics.zoom,
            )?);
        }
        let mut cards = Vec::new();
        for c in &self.cards {
            if c.section == SectionKind::Recent {
                let m = self.metrics;
                let [name, date, parent] = recent_columns(c.rect[2] - c.rect[0], m);
                let secondary = |s: &str, width: f32| {
                    (width > 0. && !s.is_empty())
                        .then(|| {
                            make(
                                s,
                                (width - 12.).max(1.),
                                m.row,
                                TextStyle::Secondary,
                                m.secondary_font,
                            )
                        })
                        .transpose()
                };
                cards.push(CardText {
                    name: make(&c.name, name, m.row, TextStyle::Name, m.item_font)?,
                    icon: make(
                        if c.file { "\u{e8a5}" } else { "\u{e8b7}" },
                        m.icon_font,
                        m.row,
                        TextStyle::Icon,
                        m.icon_font,
                    )?,
                    icon_color: if c.file {
                        theme::palette().text_secondary.rgb
                    } else {
                        theme::badges::favorite(None)
                    },
                    size: secondary(&c.date, date)?,
                    parent: secondary(
                        &c.path.parent().unwrap_or(&c.path).to_string_lossy(),
                        parent,
                    )?,
                });
                continue;
            }
            let (label, glyph, width, size, icon_color) = if let Some(d) = &c.drive {
                let color = if c.section == SectionKind::Network {
                    crate::theme::palette().text_secondary.rgb
                } else {
                    theme::palette().accent.rgb
                };
                (
                    drive_name(d, strings),
                    if c.section == SectionKind::Cloud {
                        // Segoe Fluent / MDL2 "Cloud" (0xEB9C has no glyph in these fonts).
                        0xe753
                    } else {
                        drive_glyph(d.kind)
                    },
                    148.,
                    28.,
                    color,
                )
            } else {
                let (name, color) = self.favorite_style(c, strings);
                (name.into(), 0xe8b7, 96., 24., color)
            };
            let name = if c.drive.is_some() {
                make(
                    &label,
                    width,
                    20.,
                    TextStyle::Header,
                    12. + self.metrics.zoom,
                )?
            } else {
                engine.layout_wrapped(
                    &label.encode_utf16().collect::<Vec<_>>(),
                    width,
                    24.,
                    12. + self.metrics.zoom,
                    1,
                    true,
                )?
            };
            let size_text = c.drive.as_ref().and_then(|d| size_text(d, strings));
            cards.push(CardText {
                name,
                icon_color,
                parent: None,
                size: size_text
                    .map(|s| {
                        make(
                            &s,
                            width,
                            20.,
                            TextStyle::Secondary,
                            11. + self.metrics.zoom,
                        )
                    })
                    .transpose()?,
                icon: engine.layout_sized(
                    &[glyph],
                    size,
                    size,
                    TextStyle::Icon,
                    false,
                    Some(size),
                )?,
            });
        }
        let disk = (0..self.cards.len())
            .any(|i| self.disk_rect(i).is_some())
            .then(|| make("\u{eb05}", 26., 26., TextStyle::Icon, 14.))
            .transpose()?;
        self.texts = Some(Texts {
            sections,
            cards,
            disk,
        });
        Ok(())
    }
    pub(super) fn recent_hover(&self) -> Option<&Card> {
        self.cards
            .get(self.hover.hovered?)
            .filter(|c| c.section == SectionKind::Recent && self.hover.pressed.is_none())
    }
    pub(super) fn draw_recent_tip(&self, frame: &Frame<'_>, client: [f32; 2]) {
        if let (Some(r), Some(text)) = (
            self.hover.disk.and_then(|i| self.disk_rect(i)),
            &self.hover.path_tip,
        ) {
            crate::window::tooltip::draw(frame, text, r, client, false);
            return;
        }
        if let (Some(card), Some(text)) = (self.recent_hover(), &self.hover.path_tip) {
            crate::window::tooltip::draw(
                frame,
                text,
                scrolled(card.rect, self.scroll),
                client,
                false,
            );
        }
    }
    pub fn draw(&self, frame: &Frame<'_>, cues: bool, icons: &super::icons::IconStore) {
        let Some(texts) = &self.texts else {
            return;
        };
        frame.clip(self.rect);
        for (s, t) in self.sections.iter().zip(&texts.sections) {
            frame.text_layout(
                t,
                scrolled(s.rect, self.scroll),
                theme::palette().text_primary.rgb,
                1.,
            );
        }
        let shadows = self.hover.shadow_order();
        for i in 0..self.cards.len() {
            if !shadows.iter().any(|(c, _)| *c == i) {
                self.draw_card(frame, texts, i, cues, icons);
            }
        }
        // Shadowed cards on top: fading-out ones first, the hovered card last.
        let shadow_on = card_colors(theme::marquee_highlight(), true).shadow;
        for &(i, value) in shadows.iter().filter(|(i, _)| *i < self.cards.len()) {
            if shadow_on && self.cards[i].section != SectionKind::Recent {
                frame.rounded_shadow(
                    self.screen_rect(i),
                    10.,
                    18.,
                    value * theme::palette().home_card_shadow_opacity,
                );
            }
            self.draw_card(frame, texts, i, cues, icons);
        }
        if self.max_scroll() > 0. {
            let r = self.rect;
            let height = r[3] - r[1];
            let thumb = (height * height / (height + self.max_scroll()))
                .max(20.)
                .min(height);
            let y = r[1] + (height - thumb) * self.scroll / self.max_scroll();
            frame.rounded_fill(
                [r[2] - 5., y, r[2] - 2., y + thumb],
                1.5,
                crate::theme::palette().scrollbar_thumb.rgb,
            );
        }
        frame.unclip();
    }
    fn draw_card(
        &self,
        frame: &Frame<'_>,
        texts: &Texts,
        i: usize,
        cues: bool,
        icons: &super::icons::IconStore,
    ) {
        let c = &self.cards[i];
        let t = &texts.cards[i];
        let r = self.screen_rect(i);
        if r[3] < self.rect[1] - 18. || r[1] > self.rect[3] + 18. {
            return;
        }
        if c.section == SectionKind::Recent {
            use super::selection;
            let palette = theme::palette();
            let hover = self.hover.hovered == Some(i);
            let base = palette.content.rgb;
            let bg = selection::row_background_pressed_with(
                &palette,
                base,
                hover,
                false,
                self.hover.pressed == Some(i),
            );
            selection::draw_row(frame, r, base, bg, base);
            let m = self.metrics;
            let [name, date, _] = recent_columns(r[2] - r[0], m);
            let x = r[0] + 8.;
            let y = r[1] + (m.row - m.icon_font) * 0.5;
            let icon = [x, y, x + m.icon_font, y + m.icon_font];
            let bitmap = if c.file {
                icons.shelf_icon(&c.path, false)
            } else {
                self.favorites.icons.get(&c.path).and_then(Option::as_ref)
            };
            if !c.draw_chosen_icon(frame, icon, t.icon_color)
                && !bitmap
                    .is_some_and(|b| frame.bitmap(icon, b.width, b.height, b.stride, &b.pixels, 1.))
                && (c.file
                    || !crate::window::appearance_assets::file_icon(
                        frame,
                        &[],
                        true,
                        false,
                        icon,
                        t.icon_color,
                        1.,
                    ))
            {
                frame.text_layout(&t.icon, [x, r[1], x + m.icon_font, r[3]], t.icon_color, 1.);
            }
            let start = x + m.icon_font + 8.;
            let ink = selection::row_text_with(&palette, false, hover);
            frame.text_layout(&t.name, [start, r[1], start + name, r[3]], ink, 1.);
            let muted = if palette.is_high_contrast {
                ink
            } else {
                palette.text_secondary.rgb
            };
            if let Some(time) = &t.size {
                frame.text_layout(
                    time,
                    [start + name + 6., r[1], start + name + date - 6., r[3]],
                    muted,
                    1.,
                );
            }
            if let Some(parent) = &t.parent {
                frame.text_layout(
                    parent,
                    [start + name + date + 6., r[1], r[2] - 8., r[3]],
                    muted,
                    1.,
                );
            }
            if cues && self.focus == Some(i) {
                selection::draw_focus_with(&palette, frame, selection::row_rect(r));
            }
            return;
        }
        let colors = card_colors(theme::marquee_highlight(), self.hover.hovered == Some(i));
        frame.rounded_fill(r, 10., theme::palette().content.rgb);
        frame.rounded_outline(r, 10., 1. / frame.dpi_scale(), colors.border);
        if cues && self.focus == Some(i) {
            frame.rounded_outline(
                [r[0] - 2., r[1] - 2., r[2] + 2., r[3] + 2.],
                10.,
                theme::palette().focus_stroke_width,
                colors.focus,
            );
        }
        let (x, y) = (r[0], r[1]);
        if let Some(d) = &c.drive {
            let icon = [x + 16., y + 26., x + 44., y + 54.];
            if !c.draw_chosen_icon(frame, icon, t.icon_color)
                && !crate::window::appearance_assets::structural_icon(
                    frame,
                    |g| match d.kind {
                        DriveKind::Removable => g.removable,
                        DriveKind::CdRom => g.cd_rom,
                        DriveKind::Network => g.network,
                        _ => {
                            if c.section == SectionKind::Cloud {
                                g.cloud
                            } else {
                                g.drive
                            }
                        }
                    },
                    28. + self.metrics.zoom,
                    icon,
                    t.icon_color,
                    1.,
                )
            {
                frame.text_layout(&t.icon, icon, t.icon_color, 1.);
            }
            frame.text_layout(
                &t.name,
                [x + 56., y + 12., r[2] - 16., y + 32.],
                theme::palette().text_primary.rgb,
                1.,
            );
            if let (Some(button), Some(glyph)) = (self.disk_rect(i), &texts.disk) {
                let hot = self.hover.disk == Some(i);
                if hot {
                    frame.rounded_fill(button, 5., theme::palette().bg_active);
                }
                let ink = if hot {
                    theme::palette().text_primary.rgb
                } else {
                    theme::palette().text_secondary.rgb
                };
                frame.text_layout(glyph, button, ink, 1.);
            }
            if let Some(percent) = usage(d, c.section) {
                frame.rounded_fill(
                    [x + 56., y + 36., r[2] - 16., y + 40.],
                    2.,
                    crate::theme::palette().bg_layer3.rgb,
                );
                frame.rounded_fill(
                    [
                        x + 56.,
                        y + 36.,
                        x + 56. + 148. * percent.clamp(0., 100.) / 100.,
                        y + 40.,
                    ],
                    2.,
                    theme::palette().accent,
                );
            }
            if let Some(size) = &t.size {
                frame.text_layout(
                    size,
                    [x + 56., y + 44., r[2] - 16., y + 64.],
                    crate::theme::palette().text_secondary.rgb,
                    1.,
                );
            }
        } else {
            let rect = [x + 48., y + 12., x + 72., y + 36.];
            let bitmap = self.favorites.icons.get(&c.path).and_then(Option::as_ref);
            let drawn = c.draw_chosen_icon(frame, rect, t.icon_color)
                || bitmap.is_some_and(|b| {
                    frame.bitmap(rect, b.width, b.height, b.stride, &b.pixels, 1.)
                });
            if !drawn
                && !crate::window::appearance_assets::file_icon(
                    frame,
                    &[],
                    true,
                    false,
                    rect,
                    t.icon_color,
                    1.,
                )
            {
                frame.text_layout(&t.icon, rect, t.icon_color, 1.);
            }
            frame.text_layout(
                &t.name,
                [x + 12., y + 42., r[2] - 12., y + 66.],
                theme::palette().text_primary.rgb,
                1.,
            );
        }
    }
}
/// A11 card hover shadows (M9.13): every card has its own shadow opacity, so
/// the card being left fades out while the new one fades in, and several
/// cards can carry a (fading) shadow at once. 150 ms cubic ease-out.
#[derive(Default)]
pub struct Hover {
    pub hovered: Option<usize>,
    pub pressed: Option<usize>,
    pub(super) path_tip: Option<TextLayout>,
    pub(super) tip_pending: bool,
    /// The drive card whose "disk usage" button is under the pointer / pressed.
    pub(super) disk: Option<usize>,
    pub(super) disk_pressed: Option<usize>,
    /// Cards with a visible or fading shadow, opacity 0..=1 (pressed 0.55).
    shadows: Vec<(usize, crate::anim::Scalar)>,
    /// Time of the last `tick`: what `draw` shows.
    now: f64,
}
const SHADOW_MS: f32 = 150.;
const PRESSED: f32 = 0.55;
impl Hover {
    /// Unfinished shadow state: the clock must deliver (at least) the frame
    /// that writes the end state.
    pub fn animating(&self) -> bool {
        self.shadows.iter().any(|(_, s)| !s.settled())
    }
    /// Any shadow on screen.
    pub fn has_shadow(&self) -> bool {
        !self.shadows.is_empty()
    }
    /// Shadow opacity of card `i` as drawn (at the last tick).
    pub fn shadow_of(&self, i: usize) -> f32 {
        self.shadows
            .iter()
            .find(|(c, _)| *c == i)
            .map_or(0., |(_, s)| s.value(self.now))
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    fn toward(&mut self, card: usize, value: f32, now: f64) {
        let animate = crate::anim::enabled();
        let index = match self.shadows.iter().position(|(c, _)| *c == card) {
            Some(index) => index,
            None if value > 0. => {
                self.shadows.push((card, crate::anim::Scalar::at(0.)));
                self.shadows.len() - 1
            }
            None => return,
        };
        self.shadows[index].1.set(
            value,
            now,
            SHADOW_MS,
            crate::anim::Easing::CubicOut,
            animate,
        );
        self.prune();
    }
    /// Cancel (animations off): every shadow jumps to its end state at once.
    pub fn finish(&mut self) {
        for (_, s) in &mut self.shadows {
            s.finish();
        }
        self.prune();
    }
    fn prune(&mut self) {
        self.shadows
            .retain(|(_, s)| !(s.settled() && s.target() <= 0.));
    }
    /// Cards that carry a shadow, in paint order: fading-out ones (weakest
    /// first), then the hovered card on top.
    fn shadow_order(&self) -> Vec<(usize, f32)> {
        let mut order: Vec<_> = self
            .shadows
            .iter()
            .map(|(c, s)| (*c, s.value(self.now)))
            .collect();
        order.sort_by(|a, b| {
            (Some(a.0) == self.hovered)
                .cmp(&(Some(b.0) == self.hovered))
                .then(a.1.total_cmp(&b.1))
        });
        order
    }
    pub fn point(&mut self, card: Option<usize>, now: f64) -> bool {
        if self.hovered == card {
            return false;
        }
        self.path_tip = None;
        self.tip_pending = false;
        self.tick(now);
        if let Some(old) = self.hovered {
            self.toward(old, 0., now);
        }
        self.hovered = card;
        if let Some(i) = card {
            let value = if self.pressed == card { PRESSED } else { 1. };
            self.toward(i, value, now);
        }
        true
    }
    pub(super) fn point_disk(&mut self, card: Option<usize>) -> bool {
        let changed = self.disk != card;
        if changed {
            self.disk = card;
            self.path_tip = None;
            self.tip_pending = false;
        }
        changed
    }
    pub fn press(&mut self, card: Option<usize>, now: f64) {
        self.tick(now);
        let Some(i) = card else {
            self.clear();
            return;
        };
        self.point(card, now);
        self.pressed = card;
        self.toward(i, PRESSED, now);
    }
    pub fn release(&mut self, card: Option<usize>, now: f64) -> Option<usize> {
        self.tick(now);
        let open = self.pressed.filter(|i| Some(*i) == card);
        self.pressed = None;
        self.point(card, now);
        if let Some(i) = card {
            self.toward(i, 1., now);
        }
        open
    }
    /// Advances to `now`, writing finished shadows' end state; true while
    /// frames are still needed.
    pub fn tick(&mut self, now: f64) -> bool {
        self.now = now;
        for (_, s) in &mut self.shadows {
            s.tick(now);
        }
        self.prune();
        self.animating()
    }
}
#[cfg(test)]
mod tests;
