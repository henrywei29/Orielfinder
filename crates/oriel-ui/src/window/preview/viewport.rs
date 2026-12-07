use super::{
    payload::{Document, Payload},
    Frame, State, TextEngine,
};
use oriel_preview::{
    highlight::Kind,
    panel::{overflow, text_scale, Axis, Scroll},
};
use oriel_render::TextLayout;
use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
};

pub(super) const INSET: f32 = 8.0;

#[derive(Default)]
pub(super) struct Viewport {
    first: usize,
    offset: f32,
    pub(super) horizontal: f32,
    widest: f32,
    pub(super) size: [f32; 2],
    scale: f32,
    line: f32,
    line_count: usize,
    at_end: bool,
    rows: VecDeque<Row>,
    // Keep recently visible archive rows around the viewport for wheel reversals.
    nearby_archive_rows: BTreeMap<usize, Row>,
    pub(super) hold_archive_scale: bool,
    pub selection: Option<(usize, usize)>,
    scroll: f32,
    seek: Option<f32>,
}

struct Row {
    index: usize,
    layout: Option<TextLayout>,
    top: f32,
    height: f32,
}

impl State {
    pub(super) fn prepare_viewport(&mut self, engine: &TextEngine) {
        let Some(rect) = self.type_rect() else {
            return;
        };
        let Some(payload) = self.result.as_ref().map(|r| &r.payload) else {
            return;
        };
        let Some(document) = payload.document() else {
            return;
        };
        let size = [
            (rect[2] - rect[0] - INSET * 2.0).max(1.0),
            (rect[3] - rect[1] - INSET * 2.0).max(1.0),
        ];
        self.viewport.prepare(
            engine,
            document,
            size,
            !matches!(payload, Payload::Archive(_)),
            matches!(payload, Payload::Text(_)),
            text_scale(self.scale()),
        );
    }

    pub(super) fn document_scroll(&mut self, axis: Axis, action: Scroll) -> bool {
        self.viewport.scroll(axis, action)
    }

    pub(super) fn text_position(&self, [x, y]: [f32; 2]) -> Option<usize> {
        let rect = self.type_rect()?;
        let Payload::Text(text) = &self.result.as_ref()?.payload else {
            return None;
        };
        self.viewport.text_position(&text.document, rect, [x, y])
    }

    pub(super) fn select_text_all(&mut self) -> bool {
        let Some(Payload::Text(text)) = self.result.as_ref().map(|r| &r.payload) else {
            return false;
        };
        self.text_focused = true;
        self.viewport.selection = Some((0, text.document.units.len()));
        true
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        if !self.text_focused {
            return None;
        }
        let Payload::Text(text) = &self.result.as_ref()?.payload else {
            return None;
        };
        self.viewport.selected_text(&text.document)
    }

    pub(super) fn draw_viewport(&self, frame: &Frame<'_>, payload: &Payload, rect: [f32; 4]) {
        self.viewport
            .draw(frame, payload, rect, self.dark, self.text_focused);
    }
}

impl Viewport {
    pub(super) fn retheme(&mut self) {
        self.rows.clear();
        self.nearby_archive_rows.clear();
    }
    pub(super) fn text_position(
        &self,
        document: &Document,
        rect: [f32; 4],
        [x, y]: [f32; 2],
    ) -> Option<usize> {
        let y = y - rect[1] - INSET;
        let row = self
            .rows
            .iter()
            .find(|row| y < row.top + row.height)
            .or_else(|| self.rows.back())?;
        let range = &document.lines[row.index];
        let pos = row
            .layout
            .as_ref()
            .and_then(|layout| layout.hit_position([x - rect[0] - INSET, y - row.top]))
            .unwrap_or(0);
        Some(range.start + pos.min(range.len()))
    }

    pub(super) fn selected_text(&self, document: &Document) -> Option<String> {
        Some(String::from_utf16_lossy(
            document.units.get(self.selected()?)?,
        ))
    }

    pub(super) fn draw(
        &self,
        frame: &Frame<'_>,
        payload: &Payload,
        rect: [f32; 4],
        dark: bool,
        text_focused: bool,
    ) {
        let Some(document) = payload.document() else {
            return;
        };
        let viewport = self;
        let clip = [
            rect[0] + INSET,
            rect[1] + INSET,
            rect[2] - INSET,
            rect[3] - INSET,
        ];
        if clip[0] >= clip[2] || clip[1] >= clip[3] {
            return;
        }
        let (surface, ink, _) = crate::theme::viewer::surface(dark);
        let selection = crate::theme::viewer::selection(dark);
        let palette = crate::theme::viewer::code(dark);
        let p = crate::theme::palette();
        let palette = [
            palette[0],
            palette[1],
            palette[2],
            palette[3],
            palette[4],
            palette[5],
            p.selected_text.rgb,
        ];
        let spans = match payload {
            Payload::Text(text) => text.spans.as_slice(),
            _ => &[],
        };
        let selected = text_focused.then(|| viewport.selected()).flatten();
        let effects = (!spans.is_empty() || (p.is_high_contrast && selected.is_some()))
            .then(|| frame.text_effects(palette));
        frame.rounded_fill(rect, 8.0, surface);
        frame.clip(clip);
        for row in &viewport.rows {
            let Some(layout) = &row.layout else {
                continue;
            };
            let [x, y] = [clip[0] - viewport.horizontal, clip[1] + row.top];
            let range = &document.lines[row.index];
            if let Some(selected) = &selected {
                let start = selected.start.max(range.start);
                let end = selected.end.min(range.end);
                if end > start {
                    for [l, t, r, b] in layout.selection_rects(start - range.start, end - start) {
                        frame.fill([x + l, y + t, x + r, y + b], selection);
                    }
                }
            }
            if let Some(effects) = &effects {
                let start = spans.partition_point(|span| span.range.end <= range.start);
                let ranges = spans[start..]
                    .iter()
                    .take_while(|span| span.range.start < range.end)
                    .filter_map(|span| {
                        let index = match span.kind {
                            Kind::Keyword => 0,
                            Kind::String => 1,
                            Kind::Comment => 2,
                            Kind::Number => 3,
                            Kind::Tag => 4,
                            Kind::Attr => 5,
                            _ => return None,
                        };
                        Some((
                            (span.range.start.max(range.start) - range.start)
                                ..(span.range.end.min(range.end) - range.start),
                            index,
                        ))
                    })
                    .chain(
                        selected
                            .as_ref()
                            .filter(|_| p.is_high_contrast)
                            .and_then(|s| {
                                let start = s.start.max(range.start);
                                let end = s.end.min(range.end);
                                (end > start)
                                    .then_some(((start - range.start)..(end - range.start), 6))
                            }),
                    );
                frame.text_layout_with_effects(layout, [x, y], ink, effects, ranges);
            } else if matches!(payload, Payload::Archive(_))
                && (viewport.horizontal != 0.0 || layout.width() > viewport.size[0])
            {
                frame.text_layout_clipped_x(layout, [x, y], [clip[0], clip[2]], ink);
            } else {
                frame.text_layout(layout, [x, y, clip[2], clip[3]], ink, 1.0);
            }
        }
        frame.unclip();
    }
}

impl Viewport {
    pub(super) fn horizontal_max(&self) -> f32 {
        overflow(self.widest, self.size[0])
    }

    pub(super) fn vertical_offset(&self) -> f32 {
        // Logical row position, interpolated over that row's wrapped height.
        self.rows.front().map_or(0.0, |row| {
            (row.index as f32 + self.offset / row.height) * self.line
        })
    }

    pub(super) fn vertical_metrics(&self) -> Option<(f32, f32, f32)> {
        let last = self.rows.back()?;
        let offset = self.vertical_offset();
        let end = (last.index as f32 + ((self.size[1] - last.top) / last.height).clamp(0.0, 1.0))
            * self.line;
        let visible = end - offset;
        let max = overflow(self.line_count as f32 * self.line, visible);
        Some((offset.min(max), max, visible))
    }

    pub(super) fn seek_vertical(&mut self, offset: f32, max: f32) {
        self.scroll = 0.0;
        self.seek = if offset >= max {
            self.scroll = f32::INFINITY;
            None
        } else {
            Some(offset / self.line)
        };
    }

    pub(super) fn scroll(&mut self, axis: Axis, action: Scroll) -> bool {
        if axis == Axis::Horizontal {
            let old = self.horizontal;
            self.horizontal = action.offset(old, self.horizontal_max(), self.size[0], self.line);
            return old != self.horizontal;
        }
        let at_start = self.first == 0 && self.offset <= 0.001;
        if self.rows.is_empty() || !action.can_scroll(at_start, self.at_end) {
            return false;
        }
        self.scroll = match action {
            Scroll::Delta(n) => n.clamp(-2048.0, 2048.0),
            _ => action.distance(self.size[1], self.line),
        };
        self.scroll != 0.0
    }

    fn selected(&self) -> Option<Range<usize>> {
        let (a, b) = self.selection?;
        (a != b).then_some(a.min(b)..a.max(b))
    }

    pub(super) fn prepare(
        &mut self,
        engine: &TextEngine,
        document: &Document,
        size: [f32; 2],
        mono: bool,
        wrap: bool,
        scale: f32,
    ) {
        let scale = if document.icons && self.hold_archive_scale && self.scale > 0.0 {
            self.scale
        } else {
            scale
        };
        if document.lines.is_empty()
            || (self.size == size
                && self.scale == scale
                && self.scroll == 0.0
                && self.seek.is_none()
                && !self.rows.is_empty())
        {
            return;
        }
        let reflow = wrap && self.size[0] != size[0];
        let mut cache = if self.scale == scale {
            std::mem::take(&mut self.rows)
        } else {
            self.rows.clear();
            self.nearby_archive_rows.clear();
            self.widest = 0.0;
            VecDeque::new()
        };
        self.size = size;
        self.scale = scale;
        let line = (if mono { 16.0 } else { 20.0 }) * scale;
        self.line = line;
        self.line_count = document.lines.len();
        let first_cached = cache.front().map_or(0, |row| row.index);
        let mut nearby = std::mem::take(&mut self.nearby_archive_rows);
        let mut shape = |index: usize| {
            if let Some(cached) = index
                .checked_sub(first_cached)
                .and_then(|i| cache.get_mut(i))
            {
                if cached.index == index {
                    let mut row = Row {
                        index,
                        layout: cached.layout.take(),
                        height: cached.height,
                        top: 0.0,
                    };
                    cached.index = usize::MAX;
                    if let Some(layout) = row.layout.as_mut().filter(|_| reflow) {
                        let _ = layout.reflow(size[0], line);
                        row.height = layout.height();
                    }
                    return row;
                }
            }
            if let Some(row) = nearby.remove(&index) {
                return row;
            }
            let units = &document.units[document.lines[index].clone()];
            let layout = (!units.is_empty())
                .then(|| {
                    let mut layout = engine
                        .preview_layout_scaled(units, size[0], mono, wrap, scale)
                        .ok()?;
                    if document.icons {
                        layout.set_monochrome();
                    }
                    Some(layout)
                })
                .flatten();
            let height = layout.as_ref().map_or(line, TextLayout::height);
            Row {
                index,
                layout,
                height,
                top: 0.0,
            }
        };
        let scroll = std::mem::take(&mut self.scroll);
        let last = document.lines.len() - 1;
        let seek = self.seek.take();
        if let Some(position) = seek {
            self.first = (position as usize).min(last);
            self.offset = 0.0;
        } else if !wrap {
            let max = overflow(document.lines.len() as f32 * line, size[1]);
            let position = Scroll::Delta(scroll).offset(
                self.first as f32 * line + self.offset,
                max,
                size[1],
                line,
            );
            self.first = ((position / line) as usize).min(last);
            self.offset = (position - self.first as f32 * line).max(0.0);
        } else if scroll == f32::NEG_INFINITY {
            self.first = 0;
            self.offset = 0.0;
        } else if scroll == f32::INFINITY {
            self.first = last;
            self.offset = f32::MAX;
        } else {
            self.offset += scroll;
        }
        let mut row = shape(self.first);
        if let Some(position) = seek {
            self.offset = position.fract() * row.height;
        }
        while self.offset >= row.height && self.first + 1 < document.lines.len() {
            self.offset -= row.height;
            self.first += 1;
            row = shape(self.first);
        }
        while self.offset < 0.0 && self.first > 0 {
            self.first -= 1;
            row = shape(self.first);
            self.offset += row.height;
        }
        self.offset = self.offset.clamp(0.0, row.height);

        let mut top = -self.offset;
        row.top = top;
        top += row.height;
        self.rows.push_back(row);
        for index in self.first + 1..document.lines.len() {
            if top >= size[1] {
                break;
            }
            let mut row = shape(index);
            row.top = top;
            top += row.height;
            self.rows.push_back(row);
        }

        // At the end of the document, fill from earlier rows instead of
        // scrolling the last line away into an empty viewport.
        if top < size[1] {
            let mut first_top = -self.offset;
            while top - first_top < size[1] && self.first > 0 {
                self.first -= 1;
                let mut row = shape(self.first);
                first_top -= row.height;
                row.top = first_top;
                self.rows.push_front(row);
            }
            let adjust = (size[1] - top).min(-first_top);
            for row in &mut self.rows {
                row.top += adjust;
            }
            self.offset = -(first_top + adjust);
        }

        self.at_end = self
            .rows
            .back()
            .is_some_and(|row| row.index == last && row.top + row.height <= size[1] + 0.001);
        if document.icons {
            const NEARBY: usize = 16;
            let end = self.rows.back().map_or(self.first, |row| row.index);
            let keep = self.first.saturating_sub(NEARBY)..=end.saturating_add(NEARBY);
            nearby.retain(|index, _| keep.contains(index));
            nearby.extend(
                cache
                    .into_iter()
                    .filter(|row| keep.contains(&row.index))
                    .map(|row| (row.index, row)),
            );
            self.nearby_archive_rows = nearby;
        }
        if !wrap {
            for row in &mut self.rows {
                if let Some(layout) = &mut row.layout {
                    self.widest = self.widest.max(layout.width());
                    if !mono && layout.width() > size[0] {
                        layout.cache_visible_glyphs(engine);
                    }
                }
            }
        }
        self.horizontal = self.horizontal.min(self.horizontal_max());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_rows_survive_width_changes_and_wheel_reversals_at_the_same_scale() {
        let engine = TextEngine::new().unwrap();
        let name: Vec<_> = "📄 Long archive filename "
            .repeat(8)
            .encode_utf16()
            .collect();
        let len = name.len();
        let document = Document {
            units: name.repeat(64),
            lines: (0..64).map(|i| i * len..(i + 1) * len).collect(),
            icons: true,
        };
        let mut view = Viewport::default();
        view.prepare(&engine, &document, [320.0, 120.0], false, false, 1.0);
        view.prepare(&engine, &document, [280.0, 120.0], false, false, 1.0);
        assert_eq!(view.rows[0].layout.as_ref().unwrap().max_width(), 320.0);

        assert!(view.scroll(Axis::Vertical, Scroll::Delta(60.0)));
        view.hold_archive_scale = true;
        view.prepare(&engine, &document, [250.0, 120.0], false, false, 0.85);
        assert_eq!(view.scale, 1.0);
        assert!(view.scroll(Axis::Vertical, Scroll::Delta(-60.0)));
        view.prepare(&engine, &document, [250.0, 120.0], false, false, 0.85);
        assert_eq!(view.rows[0].layout.as_ref().unwrap().max_width(), 320.0);

        view.hold_archive_scale = false;
        view.prepare(&engine, &document, [250.0, 120.0], false, false, 0.85);
        assert_eq!(view.rows[0].layout.as_ref().unwrap().max_width(), 250.0);
        assert!(view.nearby_archive_rows.is_empty());
    }
}
