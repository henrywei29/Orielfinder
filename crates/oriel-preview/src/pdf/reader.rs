use super::{fit_page, Rotation, TextChar, MAX_SIDE};
use std::{collections::VecDeque, ops::Range};

const GAP: f32 = 12.;
pub const MIN_ZOOM: f32 = 0.001;
pub const MAX_ZOOM: f32 = 4.;
pub const BUTTON_STEP: f32 = 1.25;
pub const WHEEL_STEP: f32 = 1.1;
pub const THUMB_LIMIT: usize = 12;

pub struct Layout {
    sizes: Vec<[f32; 2]>,
    tops: Vec<f32>,
    widest: f32,
    viewport: [f32; 2],
    offset: [f32; 2],
    zoom: f32,
    fit: bool,
}

impl Layout {
    pub fn new(sizes: Vec<[f32; 2]>, viewport: [f32; 2]) -> Self {
        let widest = sizes.iter().map(|s| s[0]).fold(0., f32::max);
        let mut layout = Self {
            sizes,
            tops: Vec::new(),
            widest,
            viewport,
            offset: [0.; 2],
            zoom: 1.,
            fit: true,
        };
        layout.fit_width();
        layout
    }

    pub fn sizes(&self) -> &[[f32; 2]] {
        &self.sizes
    }
    pub fn zoom(&self) -> f32 {
        self.zoom
    }
    pub fn centre(&self) -> [f32; 2] {
        self.viewport.map(|v| v / 2.)
    }

    fn fit_zoom(&self) -> f32 {
        (self.viewport[0] - GAP) / self.widest.max(f32::MIN_POSITIVE)
    }

    pub fn resize(&mut self, viewport: [f32; 2]) {
        if self.viewport != viewport {
            let top = self.offset[1] == 0.;
            let mut old_centre = self.centre();
            self.viewport = viewport;
            if self.fit {
                let mut centre = self.centre();
                if top {
                    old_centre[1] = 0.;
                    centre[1] = 0.;
                }
                self.rezoom(self.fit_zoom(), old_centre, centre);
            } else {
                self.pan([0.; 2]);
            }
        }
    }

    pub fn fit_width(&mut self) {
        self.fit = true;
        self.rezoom(self.fit_zoom(), self.centre(), self.centre());
    }

    pub fn set_zoom(&mut self, zoom: f32, anchor: [f32; 2]) {
        self.fit = false;
        self.rezoom(zoom, anchor, anchor);
    }

    fn rezoom(&mut self, zoom: f32, old_anchor: [f32; 2], new_anchor: [f32; 2]) {
        if !zoom.is_finite() {
            return;
        }
        let page = self.index_at_height(old_anchor[1] + self.offset[1]);
        let point = (!self.tops.is_empty()).then(|| self.page_point(page, old_anchor));
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.tops.clear();
        let mut top = GAP / 2.;
        for size in &self.sizes {
            self.tops.push(top);
            top += size[1] * self.zoom + GAP;
        }
        if let Some(point) = point {
            let [x, y, ..] = self.rect(page);
            self.offset[0] += x + point[0] * self.zoom - new_anchor[0];
            self.offset[1] += y + point[1] * self.zoom - new_anchor[1];
        }
        self.pan([0.; 2]);
    }

    fn canvas_width(&self) -> f32 {
        (self.widest * self.zoom + GAP).max(self.viewport[0])
    }

    pub fn rect(&self, page: usize) -> [f32; 4] {
        let [w, h] = self.sizes[page].map(|v| v * self.zoom);
        let x = (self.canvas_width() - w) / 2. - self.offset[0];
        let y = self.tops[page] - self.offset[1];
        [x, y, x + w, y + h]
    }

    pub fn page_point(&self, page: usize, [x, y]: [f32; 2]) -> [f32; 2] {
        let [left, top, ..] = self.rect(page);
        [(x - left) / self.zoom, (y - top) / self.zoom]
    }

    fn index_at_height(&self, y: f32) -> usize {
        self.tops.partition_point(|top| *top <= y).saturating_sub(1)
    }

    pub fn page_at(&self, [x, y]: [f32; 2]) -> Option<usize> {
        if self.sizes.is_empty() {
            return None;
        }
        let page = self.index_at_height(y + self.offset[1]);
        let [l, t, r, b] = self.rect(page);
        (x >= l && x < r && y >= t && y < b).then_some(page)
    }

    pub fn nearest_page(&self, y: f32) -> Option<usize> {
        (!self.sizes.is_empty()).then(|| self.index_at_height(y + self.offset[1] + GAP / 2.))
    }

    pub fn visible(&self) -> Range<usize> {
        let start = self.tops.partition_point(|&top| top <= self.offset[1]);
        let mut first = start.saturating_sub(1);
        if first < self.sizes.len()
            && self.tops[first] + self.sizes[first][1] * self.zoom <= self.offset[1]
        {
            first += 1;
        }
        first
            ..self
                .tops
                .partition_point(|&top| top < self.offset[1] + self.viewport[1])
                .max(first)
    }

    pub fn prefetch(&self) -> Range<usize> {
        let range = self.visible();
        range.start.saturating_sub(1)..(range.end + 1).min(self.sizes.len())
    }

    pub fn current(&self) -> usize {
        self.visible()
            .map(|page| {
                let [l, t, r, b] = self.rect(page);
                let area = (r.min(self.viewport[0]) - l.max(0.)).max(0.)
                    * (b.min(self.viewport[1]) - t.max(0.)).max(0.);
                (page, area)
            })
            .reduce(|a, b| if a.1 >= b.1 { a } else { b })
            .map_or_else(|| self.index_at_height(self.offset[1]), |(page, _)| page)
    }

    /// Scrolls the least distance that shows the whole page (PR-14: the thumbnail of the
    /// current page must not stay half outside the sidebar). Returns whether it moved.
    pub fn reveal(&mut self, page: usize) -> bool {
        let (Some(&top), Some(size)) = (self.tops.get(page), self.sizes.get(page)) else {
            return false;
        };
        let bottom = top + size[1] * self.zoom;
        let before = self.offset[1];
        if top - GAP / 2. < self.offset[1] {
            self.offset[1] = top - GAP / 2.;
        } else if bottom + GAP / 2. > self.offset[1] + self.viewport[1] {
            self.offset[1] = bottom + GAP / 2. - self.viewport[1];
        }
        self.pan([0.; 2]);
        self.offset[1] != before
    }

    pub fn jump(&mut self, page: usize) {
        if let Some(top) = self.tops.get(page) {
            self.offset[1] = top - GAP / 2.;
            self.pan([0.; 2]);
        }
    }

    pub fn pan(&mut self, [dx, dy]: [f32; 2]) {
        let height = self
            .tops
            .last()
            .zip(self.sizes.last())
            .map_or(0., |(top, size)| top + size[1] * self.zoom + GAP / 2.);
        self.offset[0] = (self.offset[0] + dx).clamp(0., self.canvas_width() - self.viewport[0]);
        self.offset[1] = (self.offset[1] + dy).clamp(0., (height - self.viewport[1]).max(0.));
    }
}

pub fn render_bound(size: [f32; 2], zoom: f32, dpr: f32) -> [u32; 2] {
    let width = (size[0] * zoom * dpr).floor().clamp(1., MAX_SIDE as f32) as u32;
    let bucket = if width >= 64 { width / 64 * 64 } else { width };
    fit_page(size, [bucket, MAX_SIDE], Rotation::R0).unwrap_or([1; 2])
}

pub fn percent(zoom: f32) -> String {
    if zoom < 0.1 {
        format!("{:.1}%", zoom * 100.)
    } else {
        format!("{:.0}%", zoom * 100.)
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Caret {
    pub page: usize,
    pub index: usize,
}

#[derive(Clone, Copy)]
pub struct Selection {
    pub start: Caret,
    pub end: Caret,
}

impl Selection {
    pub fn new(a: Caret, b: Caret) -> Self {
        Self {
            start: a.min(b),
            end: a.max(b),
        }
    }

    pub fn on_page(self, page: usize, count: usize) -> Range<usize> {
        if page < self.start.page || page > self.end.page {
            return 0..0;
        }
        let start = if page == self.start.page {
            self.start.index.min(count)
        } else {
            0
        };
        let end = if page == self.end.page {
            self.end.index.min(count)
        } else {
            count
        };
        start..end
    }
}

pub fn caret(chars: &[TextChar], [x, y]: [f32; 2]) -> Option<usize> {
    let distance = |p: f32, a: f32, b: f32| (a - p).max(p - b).max(0.);
    chars
        .iter()
        .enumerate()
        .filter_map(|(index, ch)| {
            let [l, t, r, b] = ch.bounds?;
            Some((index, distance(y, t, b), distance(x, l, r), (l + r) / 2.))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)))
        .map(|(index, _, _, mid)| index + usize::from(x >= mid))
}

pub fn copy_chars(chars: &[TextChar]) -> String {
    let mut out = String::new();
    let mut previous: Option<[f32; 4]> = None;
    for ch in chars {
        let Some(c) = ch.unicode else {
            continue;
        };
        if matches!(c, '\r' | '\n') {
            // No leading / doubled newlines (masked or empty lines leave only separators).
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            previous = None;
            continue;
        }
        if let Some(bounds) = ch.bounds {
            if let Some(old) = previous {
                let [_, t, _, b] = bounds;
                let overlap = b.min(old[3]) - t.max(old[1]);
                if overlap <= 0. || overlap < 0.3 * (b - t).min(old[3] - old[1]) {
                    out.push('\n');
                }
            }
            previous = Some(bounds);
        }
        out.push(c);
    }
    if out.ends_with('\n') {
        out.pop();
    }
    out
}

pub fn near_first(range: Range<usize>, current: usize) -> Vec<usize> {
    let mut pages: Vec<_> = range.collect();
    pages.sort_by_key(|page| page.abs_diff(current));
    pages
}

#[derive(Default)]
pub struct ThumbnailLru(VecDeque<usize>);

impl ThumbnailLru {
    pub fn touch(&mut self, page: usize) -> Option<usize> {
        self.0.retain(|&old| old != page);
        self.0.push_back(page);
        (self.0.len() > THUMB_LIMIT)
            .then(|| self.0.pop_front())
            .flatten()
    }
}
