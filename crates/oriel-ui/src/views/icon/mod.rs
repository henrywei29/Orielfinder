//! Four icon templates over the pane's shared model; only vertical scrolling.
mod geometry;
use crate::{
    pane::{
        model::FolderModel,
        selection::{self, Move},
        state::Page,
    },
    views::{
        scroll::{self, Axis, Bar},
        Item, Metrics, PointerDown, View, ViewMode,
    },
};
pub use geometry::IconGeometry;
use oriel_render::{Frame, TextEngine, TextLayout};
use std::{collections::HashMap, ops::Range};

/// Inputs of the cached grouped layout: (model revisions, count, rect, dpi, metrics, mode).
type LayoutKey = ([u64; 2], usize, [f32; 4], u32, Metrics, ViewMode);
struct Cached {
    position: usize,
    name: TextLayout,
}
pub struct Icon {
    grouped: crate::views::grouped::Layout,
    headers: crate::views::grouped::Headers,
    layout_key: Option<LayoutKey>,
    checkboxes: crate::views::checkbox::Checkboxes,
    mode: ViewMode,
    pub y: Axis,
    pub geometry: IconGeometry,
    rect: [f32; 4],
    body: [f32; 4],
    dpi: u32,
    metrics: Metrics,
    hover: Option<usize>,
    pressed: Option<usize>,
    drag: Option<f32>,
    bar: Option<Bar>,
    cache: HashMap<u32, Cached>,
    seen: [u64; 2],
    layouts_created: usize,
}
impl Icon {
    pub(super) fn touchpad(&mut self, model: &FolderModel, step: f32) -> bool {
        self.catch_up(model);
        let before = self.y.position;
        self.y.jump(self.y.position - step, self.max_y());
        if self.y.position == before {
            return false;
        }
        self.hover = None;
        self.update_bar();
        true
    }

    pub(crate) fn invalidate_text(&mut self) {
        self.headers.clear();
        self.cache.clear();
    }
    pub fn new(mode: ViewMode) -> Self {
        Self {
            grouped: Default::default(),
            headers: Default::default(),
            layout_key: None,
            checkboxes: Default::default(),
            mode,
            y: Axis::default(),
            geometry: IconGeometry::new(0, 0.0, mode, Metrics::default(), 96),
            rect: [0.0; 4],
            body: [0.0; 4],
            dpi: 96,
            metrics: Metrics::default(),
            hover: None,
            pressed: None,
            drag: None,
            bar: None,
            cache: HashMap::new(),
            seen: [0; 2],
            layouts_created: 0,
        }
    }
    pub fn set_mode(&mut self, mode: ViewMode) {
        if mode.is_icon() && self.mode != mode {
            self.mode = mode;
            self.cache.clear();
            self.hover = None;
        }
    }
    fn scale(&self) -> f32 {
        self.dpi.max(96) as f32 / 96.0
    }
    fn height(&self) -> f32 {
        (self.body[3] - self.body[1]).max(0.0)
    }
    fn max_y(&self) -> f32 {
        (self.extent() - self.height()).max(0.0)
    }
    fn extent(&self) -> f32 {
        if self.grouped.enabled() {
            self.grouped.extent
        } else {
            self.geometry.extent()
        }
    }
    fn catch_up(&mut self, m: &FolderModel) {
        let seen = [m.listing_generation, m.text_generation];
        if seen[0] != self.seen[0] {
            self.y.jump(0.0, 0.0);
            self.hover = None;
            self.drag = None;
        }
        if seen != self.seen {
            self.cache.clear();
            self.hover = None;
            self.seen = seen;
        }
        self.relayout(m);
    }
    fn relayout(&mut self, m: &FolderModel) {
        let key = (
            [m.listing_generation, m.text_generation],
            m.indices.len(),
            self.rect,
            self.dpi,
            self.metrics,
            self.mode,
        );
        if self.layout_key == Some(key) {
            return;
        }
        self.layout_key = Some(key);
        self.headers.clear();
        let width = (self.rect[2] - self.rect[0]).max(0.0);
        let height = (self.rect[3] - self.rect[1]).max(0.0);
        let bar = 14.0 * self.scale();
        let mut g = IconGeometry::new(m.indices.len(), width, self.mode, self.metrics, self.dpi);
        let header = 24. * self.scale();
        let config = |g: IconGeometry| crate::views::grouped::Config {
            flow: crate::views::grouped::Flow::Icons {
                columns: g.columns,
                cell: g.cell,
                margin: g.margin,
                padding: g.padding,
            },
            width,
            header,
        };
        self.grouped.update(&m.groups, m.text_generation, config(g));
        let scrolling = if self.grouped.enabled() {
            self.grouped.extent
        } else {
            g.extent()
        } > height;
        if scrolling {
            g = IconGeometry::new(
                m.indices.len(),
                (width - bar).max(0.0),
                self.mode,
                self.metrics,
                self.dpi,
            );
            self.grouped.update(&m.groups, m.text_generation, config(g));
        }
        self.geometry = g;
        self.body = [
            self.rect[0],
            self.rect[1],
            (self.rect[2] - if scrolling { bar } else { 0.0 }).max(self.rect[0]),
            self.rect[3],
        ];
        self.y.clamp(self.max_y());
        self.update_bar();
    }
    fn update_bar(&mut self) {
        self.bar = (self.max_y() > 0.0).then(|| {
            Bar::new(
                [self.body[2], self.body[1], self.rect[2], self.body[3]],
                false,
                self.height(),
                self.extent(),
                self.y.position,
                24.0 * self.scale(),
            )
        });
    }
    fn position_at(&self, x: f32, y: f32) -> Option<usize> {
        if self.grouped.enabled() {
            return self
                .in_body(x, y)
                .then(|| {
                    self.grouped
                        .hit(x - self.body[0], y - self.body[1] + self.y.position)
                })
                .flatten();
        }
        self.in_body(x, y)
            .then(|| {
                self.geometry
                    .hit(x - self.body[0], y - self.body[1] + self.y.position)
            })
            .flatten()
    }
    fn item_rect(&self, p: usize) -> [f32; 4] {
        let r = if self.grouped.enabled() {
            self.grouped.cells[p].rect
        } else {
            self.geometry.rect(p)
        };
        [
            r[0] + self.body[0],
            r[1] + self.body[1] - self.y.position,
            r[2] + self.body[0],
            r[3] + self.body[1] - self.y.position,
        ]
    }
    /// Template rects in DIP, relative to the cell.
    fn template(&self) -> ([f32; 4], [f32; 4]) {
        let s = self.scale();
        let [w, h] = self.geometry.cell.map(|v| v / s);
        let a = self.geometry.area / s;
        match self.mode {
            ViewMode::IconSmall => (
                [6.0, (h - a) * 0.5, 6.0 + a, (h + a) * 0.5],
                [12.0 + a, 0.0, w - 4.0, h],
            ),
            ViewMode::IconMedium => ([0.0, 4.0, a, 4.0 + a], [a + 10.0, 0.0, w, h]),
            ViewMode::IconLarge => (
                [(w - a) * 0.5, 4.0, (w + a) * 0.5, 4.0 + a],
                [4.0, a + 8.0, w - 4.0, h],
            ),
            _ => (
                [(w - a) * 0.5, 6.0, (w + a) * 0.5, 6.0 + a],
                [8.0, a + 12.0, w - 8.0, h],
            ),
        }
    }
}
impl View for Icon {
    fn group_header_at(&self, x: f32, y: f32) -> Option<usize> {
        self.in_body(x, y)
            .then(|| {
                self.grouped
                    .header_at(x - self.body[0], y - self.body[1] + self.y.position)
            })
            .flatten()
    }
    fn set_checkboxes(&mut self, enabled: bool) {
        self.checkboxes.set(enabled);
        self.release();
    }
    fn checkboxes_enabled(&self) -> bool {
        self.checkboxes.enabled
    }
    fn checkbox_rect(&self, m: &FolderModel, p: usize) -> Option<[f32; 4]> {
        if p >= m.indices.len() {
            return None;
        }
        self.checkboxes
            .rect(self.item_rect(p), self.scale(), self.metrics, true)
    }
    fn rename_box(&self, m: &FolderModel, id: u32) -> Option<crate::views::RenameBox> {
        let p = m.position(id)?;
        let r = self.item_rect(p);
        let (_, t) = self.template();
        let s = self.scale();
        let large = matches!(self.mode, ViewMode::IconLarge | ViewMode::IconExtraLarge);
        let font = if self.mode == ViewMode::IconExtraLarge {
            self.metrics.item_font_xl()
        } else {
            self.metrics.item_font
        };
        let mut rect = crate::views::marquee::translated(t, [r[0], r[1]], s);
        if !large {
            let h = (font + 6.0) * s;
            rect[1] += ((rect[3] - rect[1] - h) * 0.5).max(0.0);
            rect[3] = rect[1] + h;
        }
        crate::views::RenameBox::clipped(
            rect,
            self.body,
            font,
            if self.mode == ViewMode::IconExtraLarge {
                8.0 * s
            } else {
                4.0 * s
            },
            large,
        )
    }
    fn marquee_enabled(&self) -> bool {
        true
    }
    fn scroll_offset(&self) -> [f32; 2] {
        [0.0, self.y.position]
    }
    fn cell_rect(&self, m: &FolderModel, p: usize) -> Option<[f32; 4]> {
        (p < m.indices.len()).then(|| {
            if self.grouped.enabled() {
                self.grouped.cells[p].rect
            } else {
                self.geometry.rect(p)
            }
        })
    }
    fn marquee_cells(&self, _m: &FolderModel, r: [f32; 4]) -> crate::views::marquee::Cells {
        if self.grouped.enabled() {
            self.grouped.intersected(r)
        } else {
            self.geometry.intersected(r)
        }
    }
    fn content_hit(&self, m: &FolderModel, x: f32, y: f32) -> bool {
        let Some(p) = self.position_at(x, y) else {
            return false;
        };
        let id = m.indices[p];
        let r = self.item_rect(p);
        let s = self.scale();
        let (icon, text) = self.template();
        if scroll::contains(
            crate::views::marquee::translated(icon, [r[0], r[1]], s),
            x,
            y,
        ) {
            return true;
        }
        let Some(c) = self.cache.get(&id) else {
            return false;
        };
        let horizontal = matches!(self.mode, ViewMode::IconSmall | ViewMode::IconMedium);
        let inset = if horizontal {
            ((text[3] - text[1] - c.name.height()) * 0.5).max(0.0)
        } else {
            0.0
        };
        let bounds = crate::views::marquee::translated(
            c.name.bounds(),
            [r[0] + text[0] * s, r[1] + (text[1] + inset) * s],
            s,
        );
        scroll::contains(bounds, x, y)
    }
    fn layout(&mut self, m: &FolderModel, rect: [f32; 4], dpi: u32, metrics: Metrics) {
        if dpi != self.dpi || metrics != self.metrics {
            self.cache.clear();
        }
        self.rect = rect;
        self.dpi = dpi;
        self.metrics = metrics;
        self.catch_up(m);
    }
    fn refresh(&mut self, m: &FolderModel) {
        self.catch_up(m);
    }
    fn remap_search(&mut self, model: &FolderModel, remap: &dyn Fn(u32) -> Option<u32>) {
        if self.seen[1] + 1 == model.text_generation {
            self.cache = std::mem::take(&mut self.cache)
                .into_iter()
                .filter_map(|(id, mut row)| {
                    let next = remap(id)?;
                    row.position = model.position(next)?;
                    Some((next, row))
                })
                .collect();
            self.hover = None;
            self.seen[1] = model.text_generation;
        }
        self.refresh(model);
    }
    fn body(&self) -> [f32; 4] {
        self.body
    }
    fn visible_range(&self, _: &FolderModel) -> Range<usize> {
        if self.grouped.enabled() {
            self.grouped.visible(self.y.position, self.height())
        } else {
            self.geometry.visible(self.y.position, self.height())
        }
    }
    fn wheel(&mut self, m: &FolderModel, delta: i16, horizontal: bool, lines: u32, now: f64) {
        self.catch_up(m);
        if horizontal {
            return;
        }
        let target = scroll::wheel_target(
            self.y.target,
            delta,
            lines,
            self.geometry.pitch(),
            self.height(),
            self.max_y(),
        );
        self.y.wheel(target, delta, now, self.max_y());
        self.update_bar();
    }
    fn animating(&self) -> bool {
        (self.y.position - self.y.target).abs() > 0.05
    }
    fn tick(&mut self, now: f64) -> bool {
        let active = self.y.tick(now);
        self.update_bar();
        active
    }
    fn bench_scroll(&mut self, m: &FolderModel, step_dip: f32) {
        self.catch_up(m);
        self.y
            .jump(self.y.position + step_dip * self.scale(), self.max_y());
        self.update_bar();
    }
    fn scroll(&self) -> f32 {
        self.y.position / self.scale()
    }
    fn set_scroll(&mut self, m: &FolderModel, dip: f32) {
        self.catch_up(m);
        self.y.jump(dip * self.scale(), self.max_y());
        self.update_bar();
    }
    fn shift_scroll(&mut self, m: &FolderModel, delta: f32) {
        self.catch_up(m);
        self.y.shift(delta * self.scale(), self.max_y());
        self.update_bar();
    }
    fn ensure_focus_visible(&mut self, m: &FolderModel) {
        self.catch_up(m);
        if let Some(p) = m.focus_position() {
            if self.grouped.enabled() {
                self.y.jump(
                    self.grouped.keep_visible(self.y.position, self.height(), p),
                    self.max_y(),
                );
                self.update_bar();
                return;
            }
            self.y.jump(
                self.geometry
                    .keep_visible(self.y.position, self.height(), p),
                self.max_y(),
            );
            self.update_bar();
        }
    }
    fn key_move(&mut self, m: &mut FolderModel, movement: Move, ctrl: bool, shift: bool) -> bool {
        self.catch_up(m);
        m.typeahead.clear();
        let target = if self.grouped.enabled() {
            self.grouped
                .target(m.focus_position(), movement, self.height())
        } else {
            self.geometry
                .target(m.focus_position(), movement, self.height())
        };
        if let Some(p) = target {
            m.selection.move_to(&m.indices, p, ctrl, shift);
            self.ensure_focus_visible(m);
        } else {
            m.selection = Default::default();
        }
        true
    }
    fn in_body(&self, x: f32, y: f32) -> bool {
        scroll::contains(self.body, x, y)
    }
    fn item_at(&self, m: &FolderModel, x: f32, y: f32) -> Option<Item> {
        self.position_at(x, y)
            .and_then(|p| m.indices.get(p).copied())
            .map(Item::Entry)
    }
    fn select_pointer(
        &mut self,
        m: &mut FolderModel,
        x: f32,
        y: f32,
        ctrl: bool,
        shift: bool,
    ) -> Option<Item> {
        self.catch_up(m);
        m.typeahead.clear();
        let item = self.item_at(m, x, y);
        if let Some(Item::Entry(id)) = item {
            m.selection.click(&m.indices, id, ctrl, shift);
        } else if self.in_body(x, y) {
            m.selection.empty_click(ctrl);
        }
        item
    }
    fn pointer_move(&mut self, m: &mut FolderModel, x: f32, y: f32) -> bool {
        self.catch_up(m);
        let s = self.scale();
        let hover = m.panel.hit_retry(x / s, y / s);
        let changed = std::mem::replace(&mut m.panel.hovered, hover) != hover;
        if m.panel.page(m.display_count()) != Page::Rows {
            return changed;
        }
        if let (Some(grab), Some(bar)) = (self.drag, self.bar) {
            self.y
                .jump(bar.drag_offset(y, grab, self.max_y()), self.max_y());
            self.update_bar();
            return true;
        }
        let hover = self.position_at(x, y);
        changed | (std::mem::replace(&mut self.hover, hover) != hover)
    }
    fn pointer_down(&mut self, m: &mut FolderModel, x: f32, y: f32) -> PointerDown {
        self.catch_up(m);
        self.pressed = self.position_at(x, y);
        let s = self.scale();
        if m.panel.page(m.display_count()) != Page::Rows {
            m.panel.pressed = m.panel.hit_retry(x / s, y / s);
            return PointerDown {
                capture: m.panel.pressed,
                sort: None,
            };
        }
        if let Some(bar) = self.bar.filter(|b| scroll::contains(b.track, x, y)) {
            if scroll::contains(bar.thumb, x, y) {
                self.drag = Some(y - bar.thumb[1]);
                return PointerDown {
                    capture: true,
                    sort: None,
                };
            }
            let direction = if y < bar.thumb[1] { -1.0 } else { 1.0 };
            self.y
                .jump(self.y.position + direction * self.height(), self.max_y());
            self.update_bar();
        }
        PointerDown::default()
    }
    fn release(&mut self) {
        self.pressed = None;
        self.drag = None;
    }
    fn clear_hover(&mut self) -> bool {
        self.hover.take().is_some() | self.pressed.take().is_some()
    }
    fn prepare(
        &mut self,
        m: &FolderModel,
        engine: &TextEngine,
        _date: &dyn Fn(u64) -> String,
        _separator: &str,
    ) -> windows::core::Result<()> {
        self.catch_up(m);
        self.layouts_created = 0;
        self.layouts_created += self.headers.prepare(
            &self.grouped,
            m,
            engine,
            self.y.position,
            self.height(),
            self.scale(),
        )?;
        self.layouts_created += self.checkboxes.prepare(engine, self.metrics, self.dpi)?;
        let range = self.visible_range(m);
        let keep = range.start.saturating_sub(400)..range.end.saturating_add(400);
        self.cache.retain(|_, c| keep.contains(&c.position));
        let (_, r) = self.template();
        let font = if self.mode == ViewMode::IconExtraLarge {
            self.metrics.item_font_xl()
        } else {
            self.metrics.item_font
        };
        for p in range {
            let id = m.indices[p];
            if self.cache.contains_key(&id) {
                continue;
            }
            let Some(e) = m.entry(id) else {
                continue;
            };
            let name = engine.layout_wrapped(
                e.display_name(m.show_file_extensions()),
                r[2] - r[0],
                r[3] - r[1],
                font,
                self.geometry.lines,
                self.mode == ViewMode::IconLarge || self.mode == ViewMode::IconExtraLarge,
            )?;
            self.cache.insert(id, Cached { position: p, name });
            self.layouts_created += 1;
        }
        Ok(())
    }
    fn layouts_created(&self) -> usize {
        self.layouts_created
    }
    fn draw(&self, m: &FolderModel, frame: &Frame<'_>, focus: bool, _active: bool) {
        self.draw_with_drop_target(m, frame, focus, _active, None);
    }
    fn draw_with_drop_target(
        &self,
        m: &FolderModel,
        frame: &Frame<'_>,
        focus: bool,
        _active: bool,
        target: Option<(Option<usize>, u32)>,
    ) {
        let palette = crate::theme::palette();
        let s = self.scale();
        let dip = |r: [f32; 4]| r.map(|v| v / s);
        let (icon, text) = self.template();
        let horizontal = matches!(self.mode, ViewMode::IconSmall | ViewMode::IconMedium);
        let fit = if horizontal {
            crate::views::image::Fit::Fill
        } else {
            crate::views::image::Fit::Fit
        };
        frame.fill(dip(self.rect), palette.content.rgb);
        frame.clip(dip(self.body));
        if m.panel.page(m.display_count()) == Page::Rows {
            self.headers
                .draw(&self.grouped, frame, self.body, self.y.position, s);
            for p in self.visible_range(m) {
                let id = m.indices[p];
                let Some(e) = m.entry(id) else {
                    continue;
                };
                let r = dip(self.item_rect(p));
                let selected = m.selection.selected.contains(&id)
                    || palette.is_high_contrast && target.is_some_and(|(_, row)| row == id);
                let bg = selection::row_background_pressed_with(
                    &palette,
                    palette.content.rgb,
                    self.hover == Some(p),
                    selected,
                    self.pressed == Some(p),
                );
                if bg != palette.content.rgb {
                    frame.rounded_fill(
                        selection::row_rect(r),
                        crate::theme::metrics::ROW_RADIUS,
                        bg,
                    );
                }
                let translate = |a: [f32; 4]| [r[0] + a[0], r[1] + a[1], r[0] + a[2], r[1] + a[3]];
                let image = translate(icon);
                let bitmap = crate::views::image::draw_entry_icon(
                    frame,
                    image,
                    fit,
                    m,
                    id,
                    (
                        false,
                        selection::row_text_with(&palette, selected, self.hover == Some(p)),
                        m.opacity_of(id, e),
                    ),
                );
                crate::views::image::draw_icon_badges(
                    frame,
                    image,
                    if horizontal { None } else { bitmap },
                    m.cloud_state(id),
                    m.git_state(id),
                    m.opacity_of(id, e),
                );
                if let Some(c) = self.cache.get(&id) {
                    let mut text = translate(text);
                    let inset = if horizontal {
                        ((text[3] - text[1] - c.name.height()) * 0.5).max(0.0)
                    } else {
                        0.0
                    };
                    text[1] += inset;
                    text[3] -= inset;
                    frame.text_layout(
                        &c.name,
                        text,
                        selection::row_text_with(&palette, selected, self.hover == Some(p)),
                        m.opacity_of(id, e),
                    );
                }
                if let Some(r) = self.checkboxes.rect(r, 1., self.metrics, true) {
                    self.checkboxes.draw(
                        frame,
                        r,
                        if m.selection.selected.contains(&id) {
                            crate::views::checkbox::Header::All
                        } else {
                            crate::views::checkbox::Header::None
                        },
                        crate::controls::Visual {
                            hover: self.hover == Some(p),
                            pressed: self.pressed == Some(p),
                            focused: focus && m.selection.focus == Some(id),
                        },
                        true,
                    );
                }
                if focus && m.selection.focus == Some(id) {
                    selection::draw_focus_with(&palette, frame, selection::row_rect(r));
                }
                super::tag_marker::draw_dot(frame, image, m, id, bg);
            }
        }
        m.panel.draw(frame, focus);
        frame.unclip();
        if let Some(bar) = self
            .bar
            .filter(|_| m.panel.page(m.display_count()) == Page::Rows)
        {
            frame.fill(dip(bar.track), palette.bg_layer2.rgb);
            frame.fill(dip(bar.thumb), palette.scrollbar_thumb.rgb);
        }
        if focus && m.selection.focus.is_none() {
            frame.rounded_outline(
                dip(self.body),
                crate::theme::metrics::ROW_RADIUS,
                1.,
                palette.accent.rgb,
            );
        }
    }
}
