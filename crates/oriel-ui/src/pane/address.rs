//! Cached toolbar text and breadcrumb hit regions, independent of native EDIT.
use super::breadcrumb::{self, Segment};
use super::special::Location;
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
        assert_eq!(bar.icons.len(), 4);
        assert_eq!(std::ptr::from_ref(&bar.pieces[0].text), layout);
        // Keep the 320-DIP workspace used by this breadcrumb truncation case.
        let left = ui.rects.get(ui.content).unwrap().left;
        ui.resize((left + 320, 600), 96);
        bar.prepare(&engine, path, &ui, true, &EN).unwrap();
        assert!(bar.pieces.first().unwrap().segment.is_none());
        assert_eq!(bar.pieces.last().unwrap().segment, Some(2));
        let p = &bar.pieces[0];
        assert_eq!(bar.hit(p.rect[0] + 1.0, y), Hit::Inert);
    }
    #[test]
    fn special_breadcrumb_is_one_inert_glyph_segment_and_folder_restores() {
        let engine = TextEngine::new().unwrap();
        let ui = Demo::new((900, 600), 96);
        let mut bar = AddressBar::default();
        let path = Path::new("C:\\Windows\\System32");
        for location in [Location::Home, Location::RecycleBin] {
            bar.prepare_location(&engine, path, &ui, true, &EN, location)
                .unwrap();
            assert_eq!(bar.segments.len(), 1);
            assert_eq!(
                bar.segments[0].label,
                EN.view_name(location.mode().unwrap())
            );
            assert!(bar.special_icon.is_some());
            let r = bar.pieces[0].rect;
            assert_eq!(bar.hit(r[0] + 1., r[1] + 1.), Hit::Inert);
            assert_eq!(bar.target(0), None);
        }
        bar.prepare(&engine, path, &ui, true, &EN).unwrap();
        assert_eq!(bar.segments.len(), 3);
        assert!(bar.special_icon.is_none());
        assert_eq!(bar.target(0), Some("C:\\".into()));
    }
}
struct Piece {
    segment: Option<usize>,
    rect: [f32; 4],
    text: TextLayout,
}
#[derive(Default)]
pub struct AddressBar {
    search_title: Option<(String, TextLayout)>,
    location: Location,
    special_icon: Option<TextLayout>,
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
    multi: bool,
    path_text: Option<TextLayout>,
    pub(crate) pending_path: Option<PathBuf>,
    error: Option<PathError>,
}

struct PathError {
    message: String,
    text: Option<(f32, TextLayout)>,
}

impl AddressBar {
    pub(crate) fn invalidate_text(&mut self) {
        self.path = None;
        self.pieces.clear();
        self.separator = None;
        self.icons.clear();
        self.tooltip = None;
        self.path_text = None;
        self.search_title = None;
        if let Some(error) = &mut self.error {
            error.text = None;
        }
    }
    pub(crate) fn prepare_search_title(
        &mut self,
        engine: &TextEngine,
        title: Option<String>,
    ) -> windows::core::Result<()> {
        let Some(title) = title else {
            self.search_title = None;
            return Ok(());
        };
        if self
            .search_title
            .as_ref()
            .is_none_or(|(text, _)| *text != title)
        {
            let layout = engine.layout(
                &title.encode_utf16().collect::<Vec<_>>(),
                1000.0,
                28.0,
                TextStyle::Name,
                false,
            )?;
            self.search_title = Some((title, layout));
        }
        Ok(())
    }
    pub(crate) fn clear_error(&mut self) -> bool {
        self.error.take().is_some()
    }

    pub(crate) fn set_error(&mut self, message: String) {
        self.error = Some(PathError {
            message,
            text: None,
        });
    }

    pub fn prepare(
        &mut self,
        engine: &TextEngine,
        path: &Path,
        ui: &Demo,
        after_first_frame: bool,
        strings: &crate::strings::Strings,
    ) -> windows::core::Result<()> {
        self.prepare_location(
            engine,
            path,
            ui,
            after_first_frame,
            strings,
            Location::Folder,
        )
    }
    pub fn prepare_location(
        &mut self,
        engine: &TextEngine,
        path: &Path,
        ui: &Demo,
        after_first_frame: bool,
        strings: &crate::strings::Strings,
        location: Location,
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
        let bank = ui.current();
        let multi = bank.multi.is_some();
        let path_changed = self.path.as_deref() != Some(path)
            || self.dpi != dpi
            || self.location != location
            || self.multi != multi;
        let layout = |label: &str, width: f32, height: f32| {
            engine.layout_sized(
                &label.encode_utf16().collect::<Vec<_>>(),
                width,
                height,
                TextStyle::Name,
                false,
                Some(crate::window::appearance_assets::metrics().address_font()),
            )
        };
        if multi && (path_changed || self.rect != r) {
            let label = if let Some(mode) = location.mode() {
                strings.view_name(mode).encode_utf16().collect::<Vec<_>>()
            } else {
                super::navigation::display(path)
                    .encode_utf16()
                    .collect::<Vec<_>>()
            };
            self.path_text = Some(engine.layout_sized(
                &label,
                (r[2] - r[0] - 8.0).max(1.0),
                (r[3] - r[1]).max(1.0),
                TextStyle::Name,
                false,
                Some(crate::window::appearance_assets::metrics().address_font()),
            )?);
            self.hovered = None;
            self.pressed = None;
            self.rect = r;
            self.path = Some(path.to_path_buf());
            self.dpi = dpi;
            self.location = location;
        }
        if !multi && path_changed {
            self.segments = if let Some(mode) = location.mode() {
                vec![Segment {
                    label: strings.view_name(mode).into(),
                    path: PathBuf::new(),
                }]
            } else {
                breadcrumb::segments(path)
            };
            self.special_icon = if location != Location::Folder {
                Some(engine.layout_sized(
                    &[if location == Location::Home {
                        0xe80f
                    } else {
                        0xe74d
                    }],
                    28.,
                    28.,
                    TextStyle::Icon,
                    false,
                    Some(crate::window::appearance_assets::metrics().address_icon_font()),
                )?)
            } else {
                None
            };
            self.widths = self
                .segments
                .iter()
                .map(|s| {
                    layout(&s.label, 1_000_000.0, 28.0).map(|l| {
                        l.width()
                            + 12.0
                            + if location == Location::Folder {
                                if crate::window::appearance_assets::has_icon_pack() {
                                    22.
                                } else {
                                    0.
                                }
                            } else {
                                28.
                            }
                    })
                })
                .collect::<Result<_, _>>()?;
            self.separator = Some(layout("›", breadcrumb::SEPARATOR, 28.0)?);
        }
        if !multi && (path_changed || self.rect != r) {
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
                    text: layout(
                        label,
                        (p.width
                            - 12.0
                            - if location == Location::Folder {
                                if crate::window::appearance_assets::has_icon_pack() {
                                    22.
                                } else {
                                    0.
                                }
                            } else {
                                28.
                            })
                        .max(1.0),
                        (r[3] - r[1]).max(1.0),
                    )?,
                });
                x += p.width + breadcrumb::SEPARATOR;
            }
            self.rect = r;
            self.path = Some(path.to_path_buf());
            self.dpi = dpi;
            self.location = location;
        }
        self.multi = multi;
        if let Some(error) = self
            .error
            .as_mut()
            .filter(|_| multi || bank.header.is_some())
        {
            let width = ui
                .rects
                .get(ui.tree.root())
                .map_or(320.0, |r| ((r.right - r.left) as f32 / scale).min(320.0));
            if error.text.as_ref().is_none_or(|(w, _)| *w != width) {
                error.text = Some((
                    width,
                    engine.layout_wrapped(
                        &error.message.encode_utf16().collect::<Vec<_>>(),
                        (width - 16.0).max(1.0),
                        72.0,
                        12.0,
                        4,
                        false,
                    )?,
                ));
            }
        }
        if after_first_frame && self.icons.is_empty() {
            // Back, Forward, Up, Refresh (Segoe Fluent / MDL2).
            self.icons = [0xE72B, 0xE72A, 0xE74A, 0xE72C]
                .iter()
                .map(|&glyph| {
                    engine.layout_sized(
                        &[glyph],
                        28.0,
                        28.0,
                        TextStyle::Icon,
                        false,
                        Some(crate::window::appearance_assets::metrics().address_icon_font()),
                    )
                })
                .collect::<Result<_, _>>()?;
        }
        let hovered = ui
            .input
            .hovered
            .filter(|id| ui.tree.get(*id).is_some_and(|e| e.enabled || multi));
        if !self.tooltip_visible || self.tooltip.as_ref().map(|t| t.0) != hovered {
            self.tooltip = None;
        }
        if self.tooltip_visible && self.tooltip.is_none() {
            if let Some(id) = hovered {
                let nav = bank.nav().into_iter().zip(strings.navigation);
                let label = if let Some(h) = bank.multi {
                    [
                        (h.grip, strings.pane_grip()),
                        (h.view, strings.pane_view()),
                        (h.close, strings.close_pane()),
                        (bank.up, strings.navigation[2]),
                        (bank.refresh, strings.navigation[3]),
                    ]
                    .into_iter()
                    .find_map(|(button, label)| (button == id).then_some(label))
                } else {
                    nav.into_iter()
                        .find_map(|(button, label)| (button == id).then_some(label))
                };
                if let Some(label) = label {
                    self.tooltip = Some((id, layout(label, 360.0, 28.0)?));
                } else if multi && id == bank.path {
                    let path = path.to_string_lossy();
                    let label = if path.is_empty() {
                        strings.view_name(
                            self.location
                                .mode()
                                .unwrap_or(oriel_core::view_mode::ViewMode::Home),
                        )
                    } else {
                        &path
                    };
                    self.tooltip = Some((id, layout(label, 360.0, 28.0)?));
                }
            }
        }
        Ok(())
    }
    pub fn hit(&self, x: f32, y: f32) -> Hit {
        if self.search_title.is_some() {
            return Hit::Empty;
        }
        if self.location != Location::Folder
            && self.pieces.first().is_some_and(|p| {
                contains(
                    [
                        p.rect[0],
                        p.rect[1],
                        p.rect[2] + breadcrumb::SEPARATOR,
                        p.rect[3],
                    ],
                    x,
                    y,
                )
            })
        {
            return Hit::Inert;
        }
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
        if self.location != Location::Folder {
            return None;
        }
        let index = self.pieces.get(piece)?.segment?;
        (index + 1 < self.segments.len())
            .then(|| self.segments.get(index).map(|s| s.path.clone()))
            .flatten()
    }
    pub fn draw(&self, frame: &Frame<'_>, ui: &Demo, bank: &crate::demo::Bank, editing: bool) {
        let scale = self.dpi.max(96) as f32 / 96.0;
        let start = if bank.multi.is_some() { 2 } else { 0 };
        for (i, id) in bank.nav().into_iter().enumerate().skip(start) {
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
                    if ui.input.hovered == Some(id) || ui.input.pressed == Some(id) {
                        theme::palette().text_primary.rgb
                    } else {
                        theme::palette().text_secondary.rgb
                    },
                    if enabled { 1.0 } else { 0.3 },
                );
            }
        }
        if editing {
            frame.outline_alpha(
                self.rect,
                theme::palette().textbox_focus_border.rgb,
                1.0,
                theme::palette().textbox_focus_border.alpha_f32(),
            );
            return;
        }
        if let Some((_, title)) = &self.search_title {
            let [l, t, r, b] = self.rect;
            frame.clip(self.rect);
            frame.text_layout(
                title,
                [l + 6.0, t, r, b],
                theme::palette().text_primary.rgb,
                1.0,
            );
            frame.unclip();
            return;
        }
        if bank.multi.is_some() {
            if let Some(layout) = &self.path_text {
                let [l, t, r, b] = self.rect;
                frame.clip(self.rect);
                frame.text_layout(
                    layout,
                    [l + 4.0, t, r, b],
                    theme::palette().text_primary.rgb,
                    1.0,
                );
                frame.unclip();
            }
            return;
        }
        frame.clip(self.rect);
        for (i, p) in self.pieces.iter().enumerate() {
            if p.segment.is_none() && self.location == Location::Folder {
                frame.fill_h_gradient(
                    p.rect,
                    theme::palette().bg_layer2,
                    theme::palette().bg_layer2_transparent,
                );
            }
            if p.segment.is_some() && (self.hovered == Some(i) || self.pressed == Some(i)) {
                frame.display_list(&DisplayList(vec![DrawCmd::FillRoundedRect {
                    rect: p.rect,
                    radius: 6.0,
                    color: if self.pressed == Some(i) {
                        theme::palette().bg_active.into()
                    } else {
                        theme::palette().bg_hover.into()
                    },
                }]));
            }
            if let Some(icon) = &self.special_icon {
                frame.text_layout(
                    icon,
                    [p.rect[0] + 4., p.rect[1], p.rect[0] + 32., p.rect[3]],
                    theme::palette().accent.rgb,
                    1.,
                );
            }
            let packed_icon = self.location == Location::Folder
                && p.segment.is_some()
                && crate::window::appearance_assets::structural_icon(
                    frame,
                    |g| {
                        if p.segment == Some(0) {
                            if self.path.as_ref().is_some_and(|p| {
                                p.as_os_str().as_encoded_bytes().starts_with(br"\\")
                            }) {
                                g.network
                            } else {
                                g.drive
                            }
                        } else {
                            g.folder
                        }
                    },
                    crate::window::appearance_assets::metrics().address_icon_font(),
                    [p.rect[0] + 4., p.rect[1], p.rect[0] + 24., p.rect[3]],
                    theme::palette().text_secondary.rgb,
                    1.,
                );
            frame.text_layout(
                &p.text,
                [
                    p.rect[0]
                        + 6.0
                        + if self.special_icon.is_some() {
                            28.
                        } else if packed_icon {
                            22.
                        } else {
                            0.
                        },
                    p.rect[1],
                    p.rect[2],
                    p.rect[3],
                ],
                theme::palette().text_primary.rgb,
                1.0,
            );
            if i + 1 < self.pieces.len() || self.location != Location::Folder {
                if let Some(separator) = &self.separator {
                    frame.text_layout(
                        separator,
                        [
                            p.rect[2],
                            p.rect[1],
                            p.rect[2] + breadcrumb::SEPARATOR,
                            p.rect[3],
                        ],
                        theme::palette().text_primary.rgb,
                        0.7,
                    );
                }
            }
        }
        frame.unclip();
    }
    pub(crate) fn draw_path_error(
        &self,
        frame: &Frame<'_>,
        [client_width, client_height]: [f32; 2],
    ) {
        let Some((width, text)) = self.error.as_ref().and_then(|e| e.text.as_ref()) else {
            return;
        };
        let x = self.rect[0].clamp(0.0, (client_width - width).max(0.0));
        let y = self.rect[3] + 2.0;
        let r = [
            x,
            y,
            x + width,
            (y + text.height() + 12.0).min(client_height),
        ];
        if r[3] <= y {
            return;
        }
        frame.rounded_fill(r, 4.0, theme::palette().content.rgb);
        frame.rounded_outline(r, 4.0, 1.0, theme::palette().border_subtle);
        frame.clip(r);
        frame.text_layout(
            text,
            [x + 8.0, y + 6.0, r[2] - 8.0, r[3]],
            theme::palette().text_primary.rgb,
            1.0,
        );
        frame.unclip();
    }
    pub fn draw_tooltip(&self, frame: &Frame<'_>, ui: &Demo, client: [f32; 2]) {
        // `tooltip.0` is the hovered element itself, so any bank's rect works.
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
            color: theme::palette().content.into(),
        }]));
        frame.outline(rect, theme::palette().border_subtle);
        frame.clip(rect);
        frame.text_layout(
            layout,
            [x + 8.0, y, x + w, y + 28.0],
            theme::palette().text_primary.rgb,
            1.0,
        );
        frame.unclip();
    }
}
