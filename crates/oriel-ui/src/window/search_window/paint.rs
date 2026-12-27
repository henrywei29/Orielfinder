//! Draws the search window. It only uses what it is given and never asks a window or
//! the settings, so tests can draw into memory.

use super::{
    layout::{share_row, BoxDip, Layout},
    rows::Row,
};
use crate::{
    strings::Strings,
    theme::{PaintColor, Palette},
    views::scroll::Bar,
};
use oriel_core::view_mode::Metrics;
use oriel_fs::Entry;
use oriel_render::{Frame, TextEffects, TextEngine, TextLayout, TextStyle};
use std::{collections::HashMap, ops::Range};

const CORNER_RADIUS: f32 = 6.0;
const GLASS: &str = "\u{e721}";
/// Enough for the reason why a file could not be opened.
const MESSAGE_LINES: usize = 4;
/// More rows than ever fit into the window, so that scrolling back finds its texts.
const MOST_CACHED_ROWS: usize = 256;

/// Everything that is on the screen, except the text box.
pub(super) struct Scene<'a> {
    pub layout: &'a Layout,
    pub rows: &'a [Row],
    pub selected: usize,
    pub hover: Option<usize>,
    pub scroll: f32,
    pub scrollbar: Option<Bar>,
    /// Shown instead of the rows.
    pub message: Option<&'a str>,
    pub metrics: Metrics,
    pub strings: &'static Strings,
    pub show_extensions: bool,
    /// Windows 10 has no outline of its own around the window.
    pub outline: bool,
    /// Draws the icon of a row. The number is the color of the text beside it.
    pub draw_icon: &'a dyn Fn(&Frame<'_>, usize, BoxDip, u32),
}

/// The finished text layouts of a row. Only rows that changed are shaped again.
struct RowText {
    shape: RowShape,
    name: TextLayout,
    /// With its width. A drive is in no folder.
    place: Option<(TextLayout, f32)>,
    glyph: Option<TextLayout>,
}

/// Whatever changes the layouts of a row, apart from its address.
#[derive(Clone, Debug, PartialEq)]
struct RowShape {
    width: f32,
    show_extensions: bool,
    /// Matched letters are bold where a color cannot show them.
    bold: Vec<Range<usize>>,
}

/// Belongs to one font, text size and window size. Start a new one when they change.
#[derive(Default)]
pub(super) struct Cache {
    rows: HashMap<String, RowText>,
    glass: Option<TextLayout>,
    message: Option<(String, TextLayout)>,
}

/// Colors of the letters that matched. `None` where only bold letters stand out enough.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MatchInks {
    normal: PaintColor,
    selected: PaintColor,
}

impl MatchInks {
    fn new(palette: Palette) -> Option<Self> {
        if palette.is_high_contrast {
            return None;
        }
        let selected_row =
            PaintColor::opaque(palette.list_selected.blend_over(palette.content.rgb));
        let readable = |surface| palette.readable_accent(palette.accent, surface);
        Some(Self {
            normal: readable(palette.content)?,
            selected: readable(selected_row)?,
        })
    }
}

impl Scene<'_> {
    pub fn paint(&self, frame: &Frame<'_>, engine: &TextEngine, cache: &mut Cache) {
        let palette = crate::theme::palette();
        let layout = self.layout;
        frame.fill(layout.window, palette.content);
        frame.fill(layout.separator, palette.border_subtle);
        self.paint_glass(frame, engine, cache, palette);

        frame.clip(layout.list);
        if let Some(message) = self.message {
            self.paint_message(frame, engine, cache, palette, message);
        } else {
            self.paint_rows(frame, engine, cache, palette);
        }
        frame.unclip();

        if self.outline {
            frame.outline(layout.window, palette.border_control);
        }
    }

    fn paint_glass(
        &self,
        frame: &Frame<'_>,
        engine: &TextEngine,
        cache: &mut Cache,
        palette: Palette,
    ) {
        let place = self.layout.glass;
        if cache.glass.is_none() {
            let size = self.metrics.chrome_font(16.0);
            cache.glass = text(engine, GLASS, place, TextStyle::Icon, size);
        }
        if let Some(glass) = &cache.glass {
            frame.text_layout(glass, place, palette.text_secondary, 1.0);
        }
    }

    fn paint_message(
        &self,
        frame: &Frame<'_>,
        engine: &TextEngine,
        cache: &mut Cache,
        palette: Palette,
        message: &str,
    ) {
        let [left, top, right, bottom] = self.layout.list;
        let margin = self.layout.glass[0];
        let place = [left + margin, top + margin, right - margin, bottom];
        let is_current = |(shown, _): &(String, TextLayout)| shown == message;
        if !cache.message.as_ref().is_some_and(is_current) {
            let units: Vec<u16> = message.encode_utf16().collect();
            let (width, height) = (place[2] - place[0], place[3] - place[1]);
            let size = self.metrics.item_font;
            cache.message = engine
                .layout_wrapped(&units, width, height, size, MESSAGE_LINES, false)
                .ok()
                .map(|layout| (message.to_owned(), layout));
        }
        if let Some((_, layout)) = &cache.message {
            frame.text_layout(layout, place, palette.text_secondary, 1.0);
        }
    }

    fn paint_rows(
        &self,
        frame: &Frame<'_>,
        engine: &TextEngine,
        cache: &mut Cache,
        palette: Palette,
    ) {
        if cache.rows.len() > MOST_CACHED_ROWS {
            cache.rows.clear();
        }
        let match_inks = MatchInks::new(palette);
        let brushes =
            match_inks.map(|inks| frame.text_effects([inks.normal.rgb, inks.selected.rgb]));
        for index in self.layout.visible_rows(self.scroll, self.rows.len()) {
            let row = &self.rows[index];
            self.paint_row(frame, palette, index);
            if let Some(text) = self.row_text(engine, cache, row, brushes.is_none()) {
                self.paint_row_text(frame, palette, index, text, brushes.as_ref());
            }
        }
        if let Some(bar) = &self.scrollbar {
            let radius = (bar.thumb[2] - bar.thumb[0]) / 2.0;
            frame.rounded_fill(bar.thumb, radius, palette.scrollbar_thumb);
        }
    }

    /// Background and icon. A glyph is a text and comes with the others.
    fn paint_row(&self, frame: &Frame<'_>, palette: Palette, index: usize) {
        let boxes = self.layout.row(index, self.scroll);
        if index == self.selected {
            frame.rounded_fill(boxes.highlight, CORNER_RADIUS, palette.list_selected);
        } else if self.hover == Some(index) {
            frame.rounded_fill(boxes.highlight, CORNER_RADIUS, palette.bg_hover);
        }
        if self.rows[index].glyph().is_none() {
            (self.draw_icon)(frame, index, boxes.icon, self.ink(palette, index).rgb);
        }
    }

    fn ink(&self, palette: Palette, index: usize) -> PaintColor {
        palette.row_text(index == self.selected, self.hover == Some(index))
    }

    fn paint_row_text(
        &self,
        frame: &Frame<'_>,
        palette: Palette,
        index: usize,
        text: &RowText,
        match_brushes: Option<&TextEffects<2>>,
    ) {
        let boxes = self.layout.row(index, self.scroll);
        let [left, top, right, bottom] = boxes.text;
        let ink = self.ink(palette, index);
        if let Some(glyph) = &text.glyph {
            frame.text_layout(glyph, boxes.icon, ink, 1.0);
        }
        if let Some(brushes) = match_brushes {
            let brush = usize::from(index == self.selected);
            let shown = shown_length(&self.rows[index], self.show_extensions);
            let ranges = shown_ranges(&self.rows[index].matched_utf16, shown);
            let colored = ranges.iter().map(|range| (range.clone(), brush));
            frame.text_layout_with_effects(&text.name, [left, top], ink.rgb, brushes, colored);
        } else {
            frame.text_layout(&text.name, [left, top, right, bottom], ink, 1.0);
        }
        if let Some((place, width)) = &text.place {
            let place_ink = if palette.is_high_contrast {
                ink
            } else {
                palette.text_secondary
            };
            frame.text_layout(place, [right - width, top, right, bottom], place_ink, 1.0);
        }
    }

    fn row_text<'c>(
        &self,
        engine: &TextEngine,
        cache: &'c mut Cache,
        row: &Row,
        matches_are_bold: bool,
    ) -> Option<&'c RowText> {
        let address = row.address();
        let [left, _, right, _] = self.layout.row(0, 0.0).text;
        let bold = if matches_are_bold {
            shown_ranges(&row.matched_utf16, shown_length(row, self.show_extensions))
        } else {
            Vec::new()
        };
        let shape = RowShape {
            width: right - left,
            show_extensions: self.show_extensions,
            bold,
        };
        let is_current = cache
            .rows
            .get(&*address)
            .is_some_and(|text| text.shape == shape);
        if !is_current {
            let text = self.shape_row(engine, row, shape)?;
            cache.rows.insert(address.to_string(), text);
        }
        cache.rows.get(&*address)
    }

    fn shape_row(&self, engine: &TextEngine, row: &Row, shape: RowShape) -> Option<RowText> {
        let (height, metrics) = (self.layout.sizes.row, self.metrics);
        let whole_row = [0.0, 0.0, shape.width, height];
        let shown = shown_name(row, shape.show_extensions);
        let mut name = text(
            engine,
            &shown,
            whole_row,
            TextStyle::Name,
            metrics.item_font,
        )?;
        for range in &shape.bold {
            let _ = name.style_span(range.clone(), true, false, false, false, false);
        }
        // Bold letters are wider than the ones that were measured.
        let _ = name.reflow(shape.width, height);

        let size = metrics.secondary_font;
        let place = row.place(self.strings);
        let place = text(engine, place, whole_row, TextStyle::Secondary, size)?;
        let (name_width, place_width) =
            share_row(shape.width, name.width().ceil(), place.width().ceil());
        let _ = name.set_box(name_width, height);
        let _ = place.set_box(place_width, height);
        let _ = engine.trim_as_path(&place);
        Some(RowText {
            shape,
            name,
            place: (place_width > 0.0).then_some((place, place_width)),
            glyph: row
                .glyph()
                .and_then(|glyph| self.shape_glyph(engine, glyph)),
        })
    }

    fn shape_glyph(&self, engine: &TextEngine, glyph: char) -> Option<TextLayout> {
        let place = self.layout.row(0, 0.0).icon;
        let size = self.metrics.chrome_font(16.0);
        text(engine, &glyph.to_string(), place, TextStyle::Icon, size)
    }
}

fn text(
    engine: &TextEngine,
    text: &str,
    [left, top, right, bottom]: BoxDip,
    style: TextStyle,
    size: f32,
) -> Option<TextLayout> {
    let units: Vec<u16> = text.encode_utf16().collect();
    engine
        .layout_sized(&units, right - left, bottom - top, style, false, Some(size))
        .ok()
}

/// The name as the file list shows it: the setting can hide the extension.
fn shown_name(row: &Row, show_extensions: bool) -> String {
    let Some(file) = row.file() else {
        return row.name.clone();
    };
    let units: Vec<u16> = row.name.encode_utf16().collect();
    let entry = Entry::unkeyed(&units, file.attributes, 0, 0);
    String::from_utf16_lossy(entry.display_name(show_extensions))
}

fn shown_length(row: &Row, show_extensions: bool) -> usize {
    shown_name(row, show_extensions).encode_utf16().count()
}

/// Matched letters without those in a hidden extension.
fn shown_ranges(matched: &[Range<usize>], length: usize) -> Vec<Range<usize>> {
    matched
        .iter()
        .map(|range| range.start..range.end.min(length))
        .filter(|range| !range.is_empty())
        .collect()
}
