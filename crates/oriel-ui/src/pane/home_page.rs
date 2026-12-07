//! Home data, geometry, keyboard navigation and cached drawing; no Win32.
use crate::{strings::Strings, theme, views::scroll::contains};
use oriel_core::view_mode::Metrics;
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
use oriel_shell::home::{DriveInfo, DriveKind, FavoritesSource, HomeData, HomeEvent};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionKind {
    Devices,
    Cloud,
    Network,
    Favorites,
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
}
impl Card {
    pub fn section(&self) -> SectionKind {
        self.section
    }
    /// The drive of a device / cloud / network card (None for favorites).
    pub fn drive(&self) -> Option<&DriveInfo> {
        self.drive.as_ref()
    }
}
struct CardText {
    name: TextLayout,
    size: Option<TextLayout>,
    icon: TextLayout,
    icon_color: u32,
}
struct Texts {
    sections: Vec<TextLayout>,
    cards: Vec<CardText>,
}
pub struct HomePage {
    pub data: HomeData,
    pub generation: u64,
    pub rect: [f32; 4],
    pub scroll: f32,
    pub cards: Vec<Card>,
    pub sections: Vec<Section>,
    pub focus: Option<usize>,
    pub hover: Hover,
    favorites: crate::window::favorites::View,
    content_bottom: f32,
    dpi: u32,
    metrics: Metrics,
    geometry_dirty: bool,
    texts: Option<Texts>,
}
impl Default for HomePage {
    fn default() -> Self {
        Self {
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
        let focus_path = self
            .focus
            .and_then(|i| self.cards.get(i))
            .map(|c| c.path.clone());
        self.rect = rect;
        self.dpi = dpi;
        self.metrics = metrics;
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
        ] {
            let entries: Vec<(PathBuf, String, Option<DriveInfo>)> = match kind {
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
            if entries.is_empty() && matches!(kind, SectionKind::Cloud | SectionKind::Network) {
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
        self.focus = focus_path.and_then(|p| self.cards.iter().position(|c| c.path == p));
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
    fn ensure_focus(&mut self) {
        let Some(c) = self.focus.and_then(|i| self.cards.get(i)) else {
            return;
        };
        if c.rect[1] - self.scroll < self.rect[1] {
            self.scroll = c.rect[1] - self.rect[1];
        }
        if c.rect[3] - self.scroll > self.rect[3] {
            self.scroll = c.rect[3] - self.rect[3];
        }
        self.clamp_scroll();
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
        self.texts = Some(Texts { sections, cards });
        Ok(())
    }
    pub fn draw(&self, frame: &Frame<'_>, cues: bool) {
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
        let shadow = self.hover.shadow;
        for i in 0..self.cards.len() {
            if Some(i) != shadow {
                self.draw_card(frame, texts, i, cues);
            }
        }
        if let Some(i) = shadow.filter(|&i| i < self.cards.len()) {
            if card_colors(theme::marquee_highlight(), true).shadow {
                frame.rounded_shadow(
                    self.screen_rect(i),
                    10.,
                    18.,
                    self.hover.value * theme::palette().home_card_shadow_opacity,
                );
            }
            self.draw_card(frame, texts, i, cues);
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
    fn draw_card(&self, frame: &Frame<'_>, texts: &Texts, i: usize, cues: bool) {
        let c = &self.cards[i];
        let t = &texts.cards[i];
        let r = self.screen_rect(i);
        if r[3] < self.rect[1] - 18. || r[1] > self.rect[3] + 18. {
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
            if !crate::window::appearance_assets::structural_icon(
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
                [x + 16., y + 26., x + 44., y + 54.],
                t.icon_color,
                1.,
            ) {
                frame.text_layout(
                    &t.icon,
                    [x + 16., y + 26., x + 44., y + 54.],
                    t.icon_color,
                    1.,
                );
            }
            frame.text_layout(
                &t.name,
                [x + 56., y + 12., r[2] - 16., y + 32.],
                theme::palette().text_primary.rgb,
                1.,
            );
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
            let drawn = self
                .favorites
                .icons
                .get(&c.path)
                .and_then(Option::as_ref)
                .is_some_and(|b| frame.bitmap(rect, b.width, b.height, b.stride, &b.pixels, 1.));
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
#[derive(Default)]
pub struct Hover {
    pub hovered: Option<usize>,
    pub shadow: Option<usize>,
    pub pressed: Option<usize>,
    pub value: f32,
    from: f32,
    target: f32,
    start: f64,
}
impl Hover {
    pub fn animating(&self) -> bool {
        (self.value - self.target).abs() > f32::EPSILON
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    fn toward(&mut self, value: f32, now: f64) {
        self.from = self.value;
        self.target = value;
        self.start = now;
    }
    pub fn point(&mut self, card: Option<usize>, now: f64) -> bool {
        if self.hovered == card {
            return false;
        }
        self.tick(now);
        self.hovered = card;
        if let Some(i) = card {
            self.shadow = Some(i);
            self.value = 0.;
        }
        self.toward(
            if card.is_some() {
                if self.pressed == card {
                    0.55
                } else {
                    1.
                }
            } else {
                0.
            },
            now,
        );
        true
    }
    pub fn press(&mut self, card: Option<usize>, now: f64) {
        self.tick(now);
        if card.is_none() {
            self.clear();
            return;
        }
        self.point(card, now);
        self.pressed = card;
        self.toward(0.55, now);
    }
    pub fn release(&mut self, card: Option<usize>, now: f64) -> Option<usize> {
        self.tick(now);
        let open = self.pressed.filter(|i| Some(*i) == card);
        self.pressed = None;
        self.point(card, now);
        self.toward(if card.is_some() { 1. } else { 0. }, now);
        open
    }
    pub fn tick(&mut self, now: f64) -> bool {
        let before = self.value;
        let t = ((now - self.start) / 150.).clamp(0., 1.) as f32;
        self.value = self.from + (self.target - self.from) * (1. - (1. - t).powi(3));
        if t >= 1. {
            self.value = self.target;
            if self.target == 0. {
                self.shadow = None;
            }
        }
        before != self.value
    }
}
#[cfg(test)]
mod tests;
