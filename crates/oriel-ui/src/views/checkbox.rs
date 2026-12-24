//! Item check boxes share the selection, geometry and one cached icon-font glyph.
use super::{scroll, Metrics};
use crate::pane::selection::Selection;
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Header {
    None,
    Some,
    All,
}
impl Header {
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Some => "some",
            Self::All => "all",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Item(u32),
    Header,
}

pub fn paint(
    p: crate::theme::Palette,
    state: Header,
    v: crate::controls::Visual,
    enabled: bool,
) -> crate::controls::ButtonPaint {
    if p.is_high_contrast && !enabled {
        return crate::controls::button_paint(p, crate::controls::ButtonStyle::Normal, false, v);
    }
    let t = p.controls();
    let checked = state != Header::None;
    let fill = if checked {
        if !enabled {
            t.accent_button_disabled
        } else if v.pressed {
            t.check_box_pressed
        } else if v.hover {
            t.check_box_hover
        } else {
            t.check_box
        }
    } else if enabled && v.pressed {
        p.toolbar_pressed
    } else if enabled && v.hover {
        p.toolbar_hover
    } else {
        p.content
    };
    crate::controls::ButtonPaint {
        fill,
        border: if !enabled {
            p.text_disabled
        } else if checked {
            fill
        } else {
            p.text_secondary
        },
        foreground: if checked {
            t.accent_button_text
        } else {
            p.text_primary
        },
        opacity: if enabled { 1. } else { 0.3 },
    }
}

pub fn header_state(selection: &Selection, universe: &[u32]) -> Header {
    if selection.selected.is_empty() || universe.is_empty() {
        return Header::None;
    }
    let mut checked = false;
    let mut unchecked = false;
    for id in universe {
        if selection.selected.contains(id) {
            checked = true;
        } else {
            unchecked = true;
        }
        if checked && unchecked {
            return Header::Some;
        }
    }
    if checked {
        Header::All
    } else {
        Header::None
    }
}

#[derive(Default)]
pub struct Checkboxes {
    pub enabled: bool,
    glyph: Option<TextLayout>,
    key: Option<(u64, u64, u32, u32)>,
}
impl Checkboxes {
    pub fn set(&mut self, enabled: bool) -> bool {
        let changed = self.enabled != enabled;
        self.enabled = enabled;
        changed
    }
    pub fn size(metrics: Metrics) -> f32 {
        16. + metrics.zoom + metrics.spacing * 0.25
    }
    /// Leading content space in DIP. The disabled branch is exactly zero.
    pub fn inset(&self, metrics: Metrics) -> f32 {
        if self.enabled {
            Self::size(metrics) + 8.
        } else {
            0.
        }
    }
    /// Coordinates match the supplied row (physical pixels for hits, DIP for paint).
    pub fn rect(
        &self,
        row: [f32; 4],
        scale: f32,
        metrics: Metrics,
        tile: bool,
    ) -> Option<[f32; 4]> {
        if !self.enabled {
            return None;
        }
        let size = Self::size(metrics) * scale;
        let x = row[0] + 4. * scale;
        let y = if tile {
            row[1] + 4. * scale
        } else {
            (row[1] + row[3] - size) * 0.5
        };
        Some([x, y, x + size, y + size])
    }
    /// Font / zoom / palette changes shape one glyph; steady frames do no work.
    pub fn prepare(
        &mut self,
        engine: &TextEngine,
        metrics: Metrics,
        dpi: u32,
    ) -> windows::core::Result<usize> {
        if !self.enabled {
            return Ok(0);
        }
        let key = (
            engine.font_generation,
            crate::theme::generation(),
            dpi,
            Self::size(metrics).to_bits(),
        );
        if self.key == Some(key) {
            return Ok(0);
        }
        let size = Self::size(metrics);
        self.glyph = Some(engine.layout_sized(
            &[0xE73E],
            size,
            size,
            TextStyle::Icon,
            false,
            Some(size - 3.),
        )?);
        self.key = Some(key);
        Ok(1)
    }
    pub fn draw(
        &self,
        frame: &Frame<'_>,
        rect: [f32; 4],
        state: Header,
        visual: crate::controls::Visual,
        enabled: bool,
    ) {
        let p = crate::theme::palette();
        let paint = paint(p, state, visual, enabled);
        frame.rounded_fill_alpha(
            rect,
            crate::theme::metrics::CONTROL_RADIUS,
            paint.fill,
            paint.opacity,
        );
        frame.rounded_outline_alpha(
            rect,
            crate::theme::metrics::CONTROL_RADIUS,
            1.,
            paint.border,
            paint.opacity,
        );
        let ink = paint.foreground;
        if state == Header::All {
            if let Some(glyph) = &self.glyph {
                let x = rect[0] + (rect[2] - rect[0] - glyph.width()) * 0.5;
                frame.text_layout(
                    glyph,
                    [x, rect[1], rect[2], rect[3]],
                    ink.rgb,
                    paint.opacity,
                );
            }
        } else if state == Header::Some {
            let y = (rect[1] + rect[3]) * 0.5;
            frame.fill([rect[0] + 4., y - 1., rect[2] - 4., y + 1.], ink);
        }
        if visual.focused {
            crate::pane::selection::draw_focus_with(
                &p,
                frame,
                [rect[0] - 2., rect[1] - 2., rect[2] + 2., rect[3] + 2.],
            );
        }
    }
}

pub fn hit(rect: Option<[f32; 4]>, x: f32, y: f32) -> bool {
    rect.is_some_and(|r| scroll::contains(r, x, y))
}

#[cfg(test)]
mod tests;
