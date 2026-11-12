//! Cached toolbar text and breadcrumb hit regions, independent of native EDIT.
use super::breadcrumb::{self, Segment};
use crate::views::scroll::contains;
use crate::{demo::Demo, theme, tree::ElementId};
use oriel_render::{DisplayList, DrawCmd, Frame, TextEngine, TextLayout, TextStyle};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Segment(usize),
    Inert,
    Empty,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::EN;

    #[test]
    fn breadcrumbs_hit_segments_padding_and_inert_separators_and_cache_layouts() {
        let engine = TextEngine::new().unwrap();
        let mut ui = Demo::new((900, 600), 96);
        let path = Path::new("C:\\Windows\\System32");
        let mut bar = AddressBar::default();
        bar.prepare(&engine, path, &ui, false, &EN).unwrap();
        assert!(bar.icons.is_empty(), "icon font must stay off frame 1");
        assert_eq!(bar.pieces.len(), 3);
        let first = &bar.pieces[0];
        let x = first.rect[0] + 1.0;
        let y = first.rect[1] + 1.0;
        assert_eq!(bar.hit(x, y), Hit::Segment(0));
        assert_eq!(bar.target(0), Some(PathBuf::from("C:\\")));
        assert_eq!(bar.target(2), None);
        assert_eq!(bar.hit(first.rect[2] + 1.0, y), Hit::Inert);
        assert_eq!(bar.hit(bar.rect[2] - 2.0, y), Hit::Empty);
        let layout = std::ptr::from_ref(&bar.pieces[0].text);
        bar.prepare(&engine, path, &ui, true, &EN).unwrap();
        assert_eq!(bar.icons.len(), 5);
        assert_eq!(std::ptr::from_ref(&bar.pieces[0].text), layout);
        ui.resize((320, 600), 96);
        bar.prepare(&engine, path, &ui, true, &EN).unwrap();
        assert!(bar.pieces.first().unwrap().segment.is_none());
        assert_eq!(bar.pieces.last().unwrap().segment, Some(2));
        let p = &bar.pieces[0];
        assert_eq!(bar.hit(p.rect[0] + 1.0, y), Hit::Inert);
    }
}
struct Piece {
    segment: Option<usize>,
    rect: [f32; 4],
    text: TextLayout,
}
#[derive(Default)]
pub struct AddressBar {
    path: Option<PathBuf>,
    dpi: u32,
    rect: [f32; 4],
    segments: Vec<Segment>,
    widths: Vec<f32>,
    pieces: Vec<Piece>,
    separator: Option<TextLayout>,
    icons: Vec<TextLayout>,
    pub hovered: Option<usize>,
    pub pressed: Option<usize>,
    pub tooltip_visible: bool,
    tooltip: Option<(ElementId, TextLayout)>,
    /// Tooltip of the view drop-down button (current view name + shortcuts).
    pub view_label: String,
}
impl AddressBar {
    pub fn prepare(
        &mut self,
        engine: &TextEngine,
        path: &Path,
        ui: &Demo,
        after_first_frame: bool,
        strings: &crate::strings::Strings,
    ) -> windows::core::Result<()> {
        let dpi = ui.dpi();
        let scale = dpi.max(96) as f32 / 96.0;
        let r = ui
            .rects
            .get(ui.path)
            .map(|r| {
                [
                    r.left as f32 / scale,
                    r.top as f32 / scale,
                    r.right as f32 / scale,
                    r.bottom as f32 / scale,
                ]
            })
            .unwrap_or_default();
        let path_changed = self.path.as_deref() != Some(path) || self.dpi != dpi;
        let layout = |label: &str, width: f32, height: f32| {
            engine.layout(
                &label.encode_utf16().collect::<Vec<_>>(),
                width,
                height,
                TextStyle::Name,
                false,
            )
        };
        if path_changed {
            self.segments = breadcrumb::segments(path);
            self.widths = self
                .segments
                .iter()
                .map(|s| layout(&s.label, 1_000_000.0, 28.0).map(|l| l.width() + 12.0))
                .collect::<Result<_, _>>()?;
            self.separator = Some(layout("›", breadcrumb::SEPARATOR, 28.0)?);
        }
        if path_changed || self.rect != r {
            self.pieces.clear();
            self.hovered = None;
            self.pressed = None;
            let mut x = r[0] + 4.0;
            for p in breadcrumb::fit(&self.widths, (r[2] - r[0] - 8.0).max(0.0)) {
                let label = p
                    .index
                    .and_then(|i| self.segments.get(i))
                    .map_or("…", |s| s.label.as_str());
                self.pieces.push(Piece {
                    segment: p.index,
                    rect: [x, r[1], x + p.width, r[3]],
                    text: layout(label, (p.width - 12.0).max(1.0), (r[3] - r[1]).max(1.0))?,
                });
                x += p.width + breadcrumb::SEPARATOR;
            }
            self.rect = r;
            self.path = Some(path.to_path_buf());
            self.dpi = dpi;
        }
        if after_first_frame && self.icons.is_empty() {
            // Back, Forward, Up, Refresh, View (Segoe Fluent / MDL2 "ViewAll").
            self.icons = [0xE72B, 0xE72A, 0xE74A, 0xE72C, 0xE8A9]
                .iter()
                .map(|&glyph| engine.layout(&[glyph], 28.0, 28.0, TextStyle::Icon, false))
                .collect::<Result<_, _>>()?;
        }
        let hovered = ui
            .input
            .hovered
            .filter(|id| ui.tree.get(*id).is_some_and(|e| e.enabled));
        if !self.tooltip_visible || self.tooltip.as_ref().map(|t| t.0) != hovered {
            self.tooltip = None;
        }
        if self.tooltip_visible && self.tooltip.is_none() {
            if let Some((i, id)) = [ui.back, ui.forward, ui.up, ui.refresh, ui.view]
                .into_iter()
                .enumerate()
                .find(|(_, id)| Some(*id) == hovered)
            {
                let label = strings
                    .navigation
                    .get(i)
                    .copied()
                    .unwrap_or(self.view_label.as_str());
                self.tooltip = Some((id, layout(label, 360.0, 28.0)?));
            }
        }
        Ok(())
    }
    pub fn hit(&self, x: f32, y: f32) -> Hit {
        for (i, p) in self.pieces.iter().enumerate() {
            if contains(p.rect, x, y) {
                return if p.segment.is_some() {
                    Hit::Segment(i)
                } else {
                    Hit::Inert
                };
            }
            if i + 1 < self.pieces.len()
                && contains(
                    [
                        p.rect[2],
                        p.rect[1],
                        p.rect[2] + breadcrumb::SEPARATOR,
                        p.rect[3],
                    ],
                    x,
                    y,
                )
            {
                return Hit::Inert;
            }
        }
        Hit::Empty
    }
    pub fn target(&self, piece: usize) -> Option<PathBuf> {
        let index = self.pieces.get(piece)?.segment?;
        (index + 1 < self.segments.len())
            .then(|| self.segments.get(index).map(|s| s.path.clone()))
            .flatten()
    }
    pub fn draw(&self, frame: &Frame<'_>, ui: &Demo, editing: bool) {
        let scale = self.dpi.max(96) as f32 / 96.0;
        for (i, id) in [ui.back, ui.forward, ui.up, ui.refresh, ui.view]
            .into_iter()
            .enumerate()
        {
            if let (Some(layout), Some(r)) = (self.icons.get(i), ui.rects.get(id)) {
                let enabled = ui.tree.get(id).is_some_and(|e| e.enabled);
                frame.text_layout(
                    layout,
                    [
                        r.left as f32 / scale,
                        r.top as f32 / scale,
                        r.right as f32 / scale,
                        r.bottom as f32 / scale,
                    ],
                    theme::TEXT,
                    if enabled { 1.0 } else { 0.4 },
                );
            }
        }
        if editing {
            return;
        }
        frame.clip(self.rect);
        for (i, p) in self.pieces.iter().enumerate() {
            if p.segment.is_some() && (self.hovered == Some(i) || self.pressed == Some(i)) {
                frame.display_list(&DisplayList(vec![DrawCmd::FillRoundedRect {
                    rect: p.rect,
                    radius: 6.0,
                    color: if self.pressed == Some(i) {
                        theme::PRESSED
                    } else {
                        theme::HOVER
                    },
                }]));
            }
            frame.text_layout(
                &p.text,
                [p.rect[0] + 6.0, p.rect[1], p.rect[2], p.rect[3]],
                theme::TEXT,
                1.0,
            );
            if i + 1 < self.pieces.len() {
                if let Some(separator) = &self.separator {
                    frame.text_layout(
                        separator,
                        [
                            p.rect[2],
                            p.rect[1],
                            p.rect[2] + breadcrumb::SEPARATOR,
                            p.rect[3],
                        ],
                        theme::TEXT,
                        0.7,
                    );
                }
            }
        }
        frame.unclip();
    }
    pub fn draw_tooltip(&self, frame: &Frame<'_>, ui: &Demo, client: [f32; 2]) {
        let Some((id, layout)) = &self.tooltip else {
            return;
        };
        let Some(r) = ui.rects.get(*id) else {
            return;
        };
        let scale = self.dpi.max(96) as f32 / 96.0;
        let w = (layout.width() + 16.0).min(client[0]).max(0.0);
        let x = (r.left as f32 / scale).clamp(0.0, (client[0] - w).max(0.0));
        let y = (r.bottom as f32 / scale + 6.0).min((client[1] - 28.0).max(0.0));
        let rect = [x, y, x + w, (y + 28.0).min(client[1])];
        frame.display_list(&DisplayList(vec![DrawCmd::FillRoundedRect {
            rect,
            radius: 6.0,
            color: theme::SURFACE,
        }]));
        frame.outline(rect, theme::BORDER);
        frame.clip(rect);
        frame.text_layout(layout, [x + 8.0, y, x + w, y + 28.0], theme::TEXT, 1.0);
        frame.unclip();
    }
}
