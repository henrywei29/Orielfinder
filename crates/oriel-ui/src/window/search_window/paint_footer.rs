//! Draws the bottom bar.

use super::{
    footer::{self, contains, Footer, FooterAction, FooterItem, PlacedFooterItem},
    layout::{BoxDip, Layout},
    paint::{centered_text, text},
};
use crate::{
    strings::Strings,
    theme::{PaintColor, Palette},
};
use oriel_core::view_mode::Metrics;
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};

const CORNER_RADIUS: f32 = 4.0;

/// The finished text layouts of the bar, and where they go.
pub(super) struct ShapedFooter {
    footer: Footer,
    items: Vec<ShapedItem>,
}

struct ShapedItem {
    placed: PlacedFooterItem,
    icon: Option<TextLayout>,
    label: Option<TextLayout>,
    keycap: Option<TextLayout>,
}

/// Colors of an item. They depend on whether the mouse is on it.
struct Inks {
    text: PaintColor,
    background: Option<PaintColor>,
    keycap: PaintColor,
}

pub(super) fn background(palette: Palette) -> PaintColor {
    if palette.is_high_contrast {
        palette.content
    } else if palette.is_dark {
        palette.chrome
    } else {
        palette.bg_layer2
    }
}

impl ShapedFooter {
    pub fn new(
        engine: &TextEngine,
        bar: BoxDip,
        metrics: Metrics,
        strings: &'static Strings,
        footer: Footer,
    ) -> Self {
        let items = footer::items(strings, footer);
        let text_width = |label: &str, size| {
            // Measure before trimming, even if the window is narrower than one label.
            let measure = [0., 0., 1024., bar[3] - bar[1]];
            let shaped = text(engine, label, measure, TextStyle::Secondary, size);
            shaped.map_or(0.0, |shaped| shaped.width().ceil())
        };
        let placed = footer::place(bar, metrics, &items, text_width);
        let items = items.iter().zip(placed);
        Self {
            footer,
            items: items
                .map(|(item, placed)| ShapedItem::new(engine, metrics, item, placed))
                .collect(),
        }
    }

    pub fn is_for(&self, footer: Footer) -> bool {
        self.footer == footer
    }

    pub fn action_at(&self, point: [f32; 2]) -> Option<FooterAction> {
        footer::action_at(self.items.iter().map(|item| &item.placed), point)
    }

    pub fn paint(
        &self,
        frame: &Frame<'_>,
        layout: &Layout,
        pointer: Option<[f32; 2]>,
        palette: Palette,
    ) {
        frame.fill(layout.footer, background(palette));
        frame.fill(layout.footer_separator, palette.border_subtle);
        for item in &self.items {
            let is_hovered = pointer.is_some_and(|point| contains(item.placed.hit_box, point));
            item.paint(
                frame,
                &Inks::new(palette, is_hovered),
                palette.border_control,
            );
        }
    }
}

impl ShapedItem {
    fn new(
        engine: &TextEngine,
        metrics: Metrics,
        item: &FooterItem,
        placed: PlacedFooterItem,
    ) -> Self {
        let icon = item.icon.zip(placed.icon_box);
        let label = item.label.zip(placed.label_box);
        let keycap = item.keycap.as_deref().zip(placed.keycap_box);
        Self {
            icon: icon.and_then(|(glyph, place)| {
                let size = metrics.chrome_font(footer::ICON_FONT);
                centered_text(engine, &glyph.to_string(), place, TextStyle::Icon, size)
            }),
            label: label.and_then(|(label, place)| {
                text(
                    engine,
                    label,
                    place,
                    TextStyle::Secondary,
                    placed.label_size,
                )
            }),
            keycap: keycap.and_then(|(key, place)| {
                let size = metrics.secondary_font;
                centered_text(engine, key, place, TextStyle::Secondary, size)
            }),
            placed,
        }
    }

    fn paint(&self, frame: &Frame<'_>, inks: &Inks, outline: PaintColor) {
        if let Some(background) = inks.background {
            frame.rounded_fill(self.placed.hit_box, CORNER_RADIUS, background);
        }
        if let Some(place) = self.placed.keycap_box {
            frame.rounded_fill(place, CORNER_RADIUS, inks.keycap);
            frame.rounded_outline(place, CORNER_RADIUS, 1.0, outline);
        }
        let texts = [
            (&self.icon, self.placed.icon_box),
            (&self.label, self.placed.label_box),
            (&self.keycap, self.placed.keycap_box),
        ];
        for (text, place) in texts {
            if let (Some(text), Some(place)) = (text, place) {
                frame.text_layout(text, place, inks.text, 1.0);
            }
        }
    }
}

impl Inks {
    fn new(palette: Palette, is_hovered: bool) -> Self {
        let (normal, hovered) = if palette.is_high_contrast {
            (palette.text_primary, palette.hover_text)
        } else {
            (palette.text_secondary, palette.text_primary)
        };
        let (hovered_background, keycap) = if palette.is_high_contrast {
            (palette.bg_hover, background(palette))
        } else {
            (palette.toolbar_hover, palette.card)
        };
        Self {
            text: if is_hovered { hovered } else { normal },
            background: is_hovered.then_some(hovered_background),
            keycap,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{strings::for_language, window::search_window::shortcut::Shortcut};
    use oriel_core::language::Lang;

    fn check_labels(engine: &TextEngine, footer: Footer, language: Lang, pixels: f32) {
        let bar = [0., 0., pixels / 1.5, 45.];
        let metrics = Metrics::new(2., 5.);
        let strings = for_language(language);
        let items = footer::items(strings, footer);
        let shaped = ShapedFooter::new(engine, bar, metrics, strings, footer);
        assert_eq!(shaped.items.len(), 3);
        let mut right = 0.;
        for (item, drawn) in items.iter().zip(&shaped.items) {
            let placed = drawn.placed;
            assert!(right < placed.hit_box[0], "{language:?} at {pixels}");
            right = placed.hit_box[2];
            assert!(right < bar[2]);
            let Some(label) = item.label else { continue };
            let size = placed.label_size;
            let full = text(
                engine,
                label,
                [0., 0., 680., 45.],
                TextStyle::Secondary,
                size,
            )
            .unwrap();
            let area = placed.label_box.unwrap();
            assert!(
                full.width() <= area[2] - area[0] + 0.01,
                "{language:?} at {pixels}"
            );
            assert!(drawn.label.is_some());
        }
    }

    #[test]
    fn long_translations_fit_at_large_text_size_on_a_narrow_150_percent_screen() {
        let engine = TextEngine::new().unwrap();
        let shortcut = Shortcut::from_setting("Ctrl+Shift+Alt+F23");
        let footer = footer::Footer::new("notes", false, true, shortcut);
        for language in Lang::ALL {
            for pixels in [360., 540., 1020.] {
                check_labels(&engine, footer, language, pixels);
            }
        }
    }
}
