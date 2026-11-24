use super::{
    payload::{Document, Payload},
    Frame, State, TextEngine,
};
use crate::theme;
use oriel_preview::highlight::Kind;
use oriel_render::TextLayout;
use std::{collections::VecDeque, ops::Range};

pub(super) const INSET: f32 = 8.0;

#[derive(Default)]
pub(super) struct Viewport {
    first: usize,
    offset: f32,
    horizontal: f32,
    widest: f32,
    size: [f32; 2],
    rows: VecDeque<Row>,
    pub selection: Option<(usize, usize)>,
    pub scroll: f32,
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
        );
    }

    pub(super) fn card_scroll(&mut self, amount: f32, horizontal: bool) -> bool {
        let Some(payload) = self.result.as_ref().map(|r| &r.payload) else {
            return false;
        };
        if payload.document().is_none() || (horizontal && matches!(payload, Payload::Text(_))) {
            return false;
        }
        if horizontal {
            self.viewport.horizontal = (self.viewport.horizontal + amount)
                .clamp(0.0, (self.viewport.widest - self.viewport.size[0]).max(0.0));
        } else {
            self.viewport.scroll = (self.viewport.scroll + amount).clamp(-2048.0, 2048.0);
        }
        true
    }

    pub(super) fn text_position(&self, [x, y]: [f32; 2]) -> Option<usize> {
        let rect = self.type_rect()?;
        let Payload::Text(text) = &self.result.as_ref()?.payload else {
            return None;
        };
        let y = y - rect[1] - INSET;
        let row = self
            .viewport
            .rows
            .iter()
            .find(|row| y < row.top + row.height)
            .or_else(|| self.viewport.rows.back())?;
        let range = &text.document.lines[row.index];
        let pos = row
            .layout
            .as_ref()
            .and_then(|layout| layout.hit_position([x - rect[0] - INSET, y - row.top]))
            .unwrap_or(0);
        Some(range.start + pos.min(range.len()))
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
        let range = self.viewport.selected()?;
        Some(String::from_utf16_lossy(text.document.units.get(range)?))
    }

    pub(super) fn draw_viewport(&self, frame: &Frame<'_>, payload: &Payload, rect: [f32; 4]) {
        let Some(document) = payload.document() else {
            return;
        };
        let viewport = &self.viewport;
        let clip = [
            rect[0] + INSET,
            rect[1] + INSET,
            rect[2] - INSET,
            rect[3] - INSET,
        ];
        if clip[0] >= clip[2] || clip[1] >= clip[3] {
            return;
        }
        let (surface, ink, selection, palette) = if self.dark {
            (
                0x252A32,
                0xE7ECF3,
                0x394D68,
                [0x9EC5FF, 0xE8BD9E, 0xA7C8AB, 0xDBBBEF, 0x97D9E8, 0xE3C88D],
            )
        } else {
            (
                theme::ZEBRA,
                theme::TEXT,
                theme::SELECTION,
                [
                    theme::FOCUS,
                    0x9B3925,
                    0x47654B,
                    0x774299,
                    0x246279,
                    0x725116,
                ],
            )
        };
        let spans = match payload {
            Payload::Text(text) => text.spans.as_slice(),
            _ => &[],
        };
        let effects = (!spans.is_empty()).then(|| frame.text_effects(palette));
        let selected = self.text_focused.then(|| viewport.selected()).flatten();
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
                    });
                frame.text_layout_with_effects(layout, [x, y], ink, effects, ranges);
            } else {
                frame.text_layout(layout, [x, y, clip[2], clip[3]], ink, 1.0);
            }
        }
        frame.unclip();
    }
}

impl Viewport {
    fn selected(&self) -> Option<Range<usize>> {
        let (a, b) = self.selection?;
        (a != b).then_some(a.min(b)..a.max(b))
    }

    fn prepare(
        &mut self,
        engine: &TextEngine,
        document: &Document,
        size: [f32; 2],
        mono: bool,
        wrap: bool,
    ) {
        if self.size == size && self.scroll == 0.0 && !self.rows.is_empty() {
            return;
        }
        let mut cache = if self.size[0] == size[0] {
            std::mem::take(&mut self.rows)
        } else {
            self.rows.clear();
            self.widest = 0.0;
            VecDeque::new()
        };
        self.size = size;
        let mut shape = |index: usize| {
            if let Some(cached) = cache.iter().position(|row| row.index == index) {
                if let Some(row) = cache.remove(cached) {
                    return row;
                }
            }
            let units = &document.units[document.lines[index].clone()];
            let layout = (!units.is_empty())
                .then(|| engine.preview_layout(units, size[0], mono, wrap).ok())
                .flatten();
            let height = layout
                .as_ref()
                .map_or(if mono { 16.0 } else { 20.0 }, TextLayout::height);
            Row {
                index,
                layout,
                height,
                top: 0.0,
            }
        };
        let mut row = shape(self.first);
        self.offset += std::mem::take(&mut self.scroll);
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
        self.offset = self.offset.clamp(0.0, (row.height - 1.0).max(0.0));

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

        for row in &self.rows {
            if let Some(layout) = &row.layout {
                self.widest = self.widest.max(layout.width());
            }
        }
        self.horizontal = self.horizontal.min((self.widest - size[0]).max(0.0));
    }
}
