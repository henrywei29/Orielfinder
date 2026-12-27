//! Cached toolbar text and breadcrumb hit regions, independent of native EDIT.
use super::breadcrumb::{self, Segment};
use super::special::Location;
use crate::views::scroll::contains;
use crate::{demo::Demo, theme, tree::ElementId};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
use std::path::{Path, PathBuf};

/// First label and EDIT share the leading icon slot when a pack is active.
pub(crate) fn text_inset() -> f32 {
    theme::metrics::FIELD_PADDING
        + if crate::window::appearance_assets::has_icon_pack() {
            crate::window::appearance_assets::metrics().address_icon_font()
                + theme::metrics::ICON_GAP
        } else {
            0.
        }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Segment(usize),
    Chevron(usize),
    Inert,
    Empty,
}

struct Piece {
    segment: Option<usize>,
    rect: [f32; 4],
    text: TextLayout,
    tooltip: Option<String>,
}
#[derive(Default)]
pub struct AddressBar {
    search_title: Option<(String, TextLayout)>,
    location: Location,
    segment_icons: Vec<Option<TextLayout>>,
    path: Option<PathBuf>,
    dpi: u32,
    rect: [f32; 4],
    segments: Vec<Segment>,
    widths: Vec<f32>,
    compact_names: Vec<String>,
    compact_widths: Vec<f32>,
    compact: bool,
    pieces: Vec<Piece>,
    separator: Option<TextLayout>,
    icons: Vec<TextLayout>,
    pub hovered: Option<usize>,
    pub pressed: Option<usize>,
    pub tooltip_visible: bool,
    tooltip: Option<(ElementId, TextLayout)>,
    segment_tip: Option<(usize, TextLayout)>,
    multi: bool,
    pub(crate) pending_path: Option<PathBuf>,
    error: Option<PathError>,
}

struct PathError {
    message: String,
    text: Option<(f32, TextLayout)>,
}

impl AddressBar {
    pub(crate) fn accessibility_hidden_ancestors(&self) -> impl Iterator<Item = (usize, &Segment)> {
        self.segments.iter().enumerate().filter(|(index, _)| {
            self.location == Location::Folder
                && self.search_title.is_none()
                && !self.pieces.is_empty()
                && *index + 1 < self.segments.len()
                && !self.pieces.iter().any(|p| p.segment == Some(*index))
        })
    }
    pub(crate) fn ancestor_target(&self, index: usize) -> Option<PathBuf> {
        (self.location == Location::Folder && index + 1 < self.segments.len())
            .then(|| self.segments.get(index).map(|s| s.path.clone()))
            .flatten()
    }
    /// Realised breadcrumb labels and hit boxes, without exposing text layouts.
    pub(crate) fn accessibility_pieces(&self) -> Vec<(usize, String, [f32; 4], bool)> {
        self.pieces
            .iter()
            .enumerate()
            .map(|(i, p)| {
                (
                    i,
                    p.segment
                        .and_then(|index| self.segments.get(index))
                        .map(|s| s.label.clone())
                        .unwrap_or_else(|| {
                            oriel_core::catalogue::current(
                                oriel_core::catalogue::Key::Uia_BreadcrumbOverflow,
                            )
                            .into()
                        }),
                    p.rect,
                    self.location == Location::Folder && p.segment.is_some(),
                )
            })
            .collect()
    }
    #[cfg(not(feature = "release"))]
    pub(crate) fn test_layout_state(&self) -> (bool, usize, usize) {
        (self.compact, self.segments.len(), self.pieces.len())
    }
    pub(crate) fn invalidate_text(&mut self) {
        self.path = None;
        self.pieces.clear();
        self.separator = None;
        self.icons.clear();
        self.tooltip = None;
        self.segment_tip = None;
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
        if path_changed || self.rect != r {
            crate::window::uia::address_changed();
        }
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
        let packed = crate::window::appearance_assets::has_icon_pack();
        if path_changed {
            self.segments = if location == Location::DiskUsage {
                vec![Segment {
                    label: strings.t(oriel_core::catalogue::Key::Disk_Title).into(),
                    path: PathBuf::new(),
                }]
            } else if let Some(mode) = location.mode() {
                vec![Segment {
                    label: strings.view_name(mode).into(),
                    path: PathBuf::new(),
                }]
            } else {
                breadcrumb::segments(path)
            };
            self.segment_icons.clear();
            self.widths.clear();
            self.compact_names.clear();
            self.compact_widths.clear();
            for segment in &self.segments {
                let glyph = match location {
                    Location::Home => Some(0xe80f),
                    Location::RecycleBin => Some(0xe74d),
                    Location::DiskUsage => Some(0xeb05),
                    Location::Folder if crate::window::cloud::is_root(&segment.path) => {
                        Some(0xe753)
                    }
                    Location::Folder => None,
                };
                let icon = if let Some(glyph) = glyph {
                    let icon = engine.layout_sized(
                        &[glyph],
                        28.,
                        28.,
                        TextStyle::Icon,
                        false,
                        Some(crate::window::appearance_assets::metrics().address_icon_font()),
                    )?;
                    icon.center()?;
                    Some(icon)
                } else {
                    None
                };
                let width = |label: &str| -> windows::core::Result<f32> {
                    if icon.is_some() || packed {
                        return Ok(28.);
                    }
                    Ok(layout(label, 1_000_000., 28.)?.width() + 2. * breadcrumb::PADDING)
                };
                let compact = breadcrumb::compact_label(&segment.label);
                self.widths.push(width(&segment.label)?);
                self.compact_widths.push(width(&compact)?);
                self.compact_names.push(compact);
                self.segment_icons.push(icon);
            }
        }
        if path_changed || self.rect != r {
            self.pieces.clear();
            self.hovered = None;
            self.pressed = None;
            self.segment_tip = None;
            let separator = layout("\u{203a}", breadcrumb::SEPARATOR, (r[3] - r[1]).max(1.))?;
            separator.center()?;
            self.separator = Some(separator);
            let gutter = theme::metrics::FIELD_PADDING - breadcrumb::PADDING;
            let available = (r[2] - r[0] - 2. * gutter).max(0.);
            self.compact = breadcrumb::needs_compact(&self.widths, available);
            let widths = if self.compact {
                &self.compact_widths
            } else {
                &self.widths
            };
            let fitted = breadcrumb::fit(widths, available);
            let first_visible = fitted.iter().find_map(|p| p.index).unwrap_or(0);
            let mut x = r[0] + gutter;
            for p in fitted {
                let label = p.index.and_then(|i| self.segments.get(i)).map_or("…", |s| {
                    if self.compact {
                        self.compact_names[p.index.unwrap_or(0)].as_str()
                    } else {
                        s.label.as_str()
                    }
                });
                let tooltip = if let Some(index) = p.index {
                    let segment = &self.segments[index];
                    if location != Location::Folder {
                        Some(segment.label.clone())
                    } else {
                        (packed
                            || self.segment_icons[index].is_some()
                            || p.ellipsized
                            || label != segment.label)
                            .then(|| {
                                format!(
                                    "{}\n{}",
                                    segment.label,
                                    super::navigation::display(&segment.path)
                                )
                            })
                    }
                } else {
                    Some(
                        self.segments
                            .iter()
                            .take(first_visible)
                            .map(|s| {
                                format!("{} — {}", s.label, super::navigation::display(&s.path))
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                    )
                };
                self.pieces.push(Piece {
                    segment: p.index,
                    rect: [x, r[1], x + p.width, r[3]],
                    text: layout(
                        label,
                        (p.width - 2. * breadcrumb::PADDING).max(1.0),
                        (r[3] - r[1]).max(1.0),
                    )?,
                    tooltip,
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
            self.icons = [0xE72B, 0xE72A, 0xE74A, 0xE72C, 0xE8C8]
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
        if !self.tooltip_visible || self.segment_tip.as_ref().map(|t| t.0) != self.hovered {
            self.segment_tip = None;
        }
        if self.tooltip_visible && self.segment_tip.is_none() {
            if let Some((index, text)) = self.hovered.and_then(|i| {
                self.pieces
                    .get(i)
                    .and_then(|p| p.tooltip.as_deref())
                    .map(|text| (i, text))
            }) {
                self.segment_tip = Some((
                    index,
                    engine.layout_wrapped(
                        &text.encode_utf16().collect::<Vec<_>>(),
                        600.,
                        160.,
                        12.,
                        6,
                        false,
                    )?,
                ));
            }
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
                let label = if bank.copy == Some(id) || bank.header.is_some_and(|h| h.copy == id) {
                    Some(strings.t(oriel_core::catalogue::Key::CopyPath))
                } else if let Some(h) = bank.multi {
                    [
                        (h.grip, strings.pane_grip()),
                        (h.view, strings.pane_view()),
                        (h.close, strings.close_pane()),
                        (bank.up, strings.navigation[2]),
                        (bank.refresh, strings.navigation[3]),
                        (bank.back, strings.navigation[0]),
                        (bank.forward, strings.navigation[1]),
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
            if p.segment
                .is_some_and(|index| index + 1 < self.segments.len())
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
                return Hit::Chevron(i);
            }
        }
        Hit::Empty
    }
    pub fn hover_piece(&self, x: f32, y: f32) -> Option<usize> {
        self.pieces.iter().position(|p| contains(p.rect, x, y))
    }
    pub(crate) fn chevron(&self, piece: usize) -> Option<(usize, PathBuf, [f32; 4])> {
        if self.location != Location::Folder || self.search_title.is_some() {
            return None;
        }
        let p = self.pieces.get(piece)?;
        let index = p.segment?;
        (index + 1 < self.segments.len()).then(|| {
            (
                index,
                self.segments[index].path.clone(),
                [
                    p.rect[2],
                    p.rect[1],
                    p.rect[2] + breadcrumb::SEPARATOR,
                    p.rect[3],
                ],
            )
        })
    }
    /// Dev hook `crumb:menu:<i>` only.
    #[cfg(not(feature = "release"))]
    pub(crate) fn segment_menu(&self, index: usize) -> Option<(PathBuf, [f32; 4])> {
        if self.location != Location::Folder
            || self.search_title.is_some()
            || index >= self.segments.len().saturating_sub(1)
        {
            return None;
        }
        if let Some(piece) = self.pieces.iter().position(|p| p.segment == Some(index)) {
            return self.chevron(piece).map(|(_, path, rect)| (path, rect));
        }
        // Dev segment-index hooks also work when fit has hidden that ancestor.
        Some((self.segments.get(index)?.path.clone(), self.rect))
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
    /// Only where a folder is shown as an icon anyway, others show their name.
    /// False if the user did not choose an icon for it.
    fn draw_chosen_icon(&self, frame: &Frame<'_>, segment: usize, rect: [f32; 4]) -> bool {
        use crate::window::{appearance_assets, folder_icons};
        let shows_icon =
            self.segment_icons[segment].is_some() || appearance_assets::has_icon_pack();
        if self.location != Location::Folder || !shows_icon {
            return false;
        }
        let path = &self.segments[segment].path;
        let size = appearance_assets::metrics().address_icon_font();
        let ink = theme::palette().text_primary.rgb;
        folder_icons::draw(frame, path, folder_icons::centered(rect, size), ink, 1.).is_some()
    }
    pub fn draw(&self, frame: &Frame<'_>, ui: &Demo, bank: &crate::demo::Bank, editing: bool) {
        let scale = self.dpi.max(96) as f32 / 96.0;
        for (i, id) in bank.nav().into_iter().chain(bank.copy).enumerate() {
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
                    if !enabled && theme::palette().is_high_contrast {
                        theme::palette().text_disabled.rgb
                    } else if ui.input.hovered == Some(id) || ui.input.pressed == Some(id) {
                        theme::palette().text_primary.rgb
                    } else {
                        theme::palette().text_secondary.rgb
                    },
                    theme::palette().disabled_opacity(enabled, 0.3),
                );
            }
        }
        if editing {
            frame.rounded_outline(
                self.rect,
                theme::metrics::CONTROL_RADIUS,
                theme::palette().focus_stroke_width,
                theme::palette().textbox_focus_border,
            );
            return;
        }
        if let Some((_, title)) = &self.search_title {
            let [l, t, r, b] = self.rect;
            frame.clip(self.rect);
            frame.text_layout(
                title,
                [l + theme::metrics::FIELD_PADDING, t, r, b],
                theme::palette().text_primary.rgb,
                1.0,
            );
            frame.unclip();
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
                frame.rounded_fill(
                    p.rect,
                    theme::metrics::CONTROL_RADIUS,
                    if self.pressed == Some(i) {
                        theme::palette().bg_active
                    } else {
                        theme::palette().bg_hover
                    },
                );
            }
            let icon = p.segment.and_then(|i| self.segment_icons[i].as_ref());
            let has_chosen_icon = p
                .segment
                .is_some_and(|i| self.draw_chosen_icon(frame, i, p.rect));
            if let Some(icon) = icon.filter(|_| !has_chosen_icon) {
                frame.text_layout(icon, p.rect, theme::palette().accent.rgb, 1.);
            }
            let packed_icon = icon.is_none()
                && p.segment.is_some()
                && !has_chosen_icon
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
            if icon.is_none() && !packed_icon && !has_chosen_icon {
                frame.text_layout(
                    &p.text,
                    [
                        p.rect[0] + breadcrumb::PADDING,
                        p.rect[1],
                        p.rect[2],
                        p.rect[3],
                    ],
                    theme::palette().text_primary.rgb,
                    1.0,
                );
            }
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
        frame.rounded_fill(
            r,
            theme::metrics::POPUP_RADIUS,
            theme::palette().content.rgb,
        );
        frame.rounded_outline(
            r,
            theme::metrics::POPUP_RADIUS,
            1.0,
            theme::palette().border_subtle,
        );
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
        if let Some((_, text)) = &self.segment_tip {
            crate::window::tooltip::draw(frame, text, self.rect, client, false);
            return;
        }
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
        frame.rounded_fill(rect, theme::metrics::POPUP_RADIUS, theme::palette().content);
        frame.rounded_outline(
            rect,
            theme::metrics::POPUP_RADIUS,
            1.,
            theme::palette().border_subtle,
        );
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::EN;

    #[test]
    fn compact_layout_keeps_full_width_cache_and_segment_tooltips_in_each_pane() {
        let engine = TextEngine::new().unwrap();
        let mut ui = Demo::new((1600, 800), 96);
        ui.set_workspace(&mut crate::workspace::Workspace::Classic {
            left: crate::workspace::PaneId(1),
            right: crate::workspace::PaneId(2),
            ratio: 0.7,
            active: crate::workspace::Side::Left,
        });
        let path = Path::new(r"C:\Adobe Acrobat Pro DC 2019\一二三四五六七八九十");
        let mut wide = AddressBar::default();
        let mut narrow = AddressBar::default();
        ui.select(crate::demo::Slot::Left);
        wide.prepare(&engine, path, &ui, true, &EN).unwrap();
        assert!(!wide.compact);
        ui.select(crate::demo::Slot::Right);
        narrow.prepare(&engine, path, &ui, true, &EN).unwrap();
        assert!(narrow.compact);
        let widths = narrow.widths.clone();
        let pointer = narrow.widths.as_ptr();
        let piece = narrow
            .pieces
            .iter()
            .position(|p| p.segment == Some(2))
            .unwrap();
        assert!(narrow.pieces[piece]
            .tooltip
            .as_ref()
            .unwrap()
            .contains("一二三四五六七八九十"));
        narrow.hovered = Some(piece);
        narrow.tooltip_visible = true;
        for _ in 0..6 {
            narrow.prepare(&engine, path, &ui, true, &EN).unwrap();
            assert!(narrow.compact);
        }
        assert!(narrow.segment_tip.is_some());
        assert_eq!(narrow.widths, widths);
        assert_eq!(narrow.widths.as_ptr(), pointer);
    }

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
        assert_eq!(
            first.rect[0] + breadcrumb::PADDING,
            bar.rect[0] + text_inset()
        );
        assert_eq!(bar.pieces[1].rect[0] - first.rect[2], breadcrumb::SEPARATOR);
        let x = first.rect[0] + 1.0;
        let y = first.rect[1] + 1.0;
        assert_eq!(bar.hit(x, y), Hit::Segment(0));
        assert_eq!(bar.target(0), Some(PathBuf::from("C:\\")));
        assert_eq!(bar.target(2), None);
        assert_eq!(bar.hit(first.rect[2] + 1.0, y), Hit::Chevron(0));
        assert_eq!(bar.chevron(0).unwrap().1, PathBuf::from(r"C:\"));
        assert_eq!(bar.hit(bar.rect[2] - 2.0, y), Hit::Empty);
        let layout = std::ptr::from_ref(&bar.pieces[0].text);
        bar.prepare(&engine, path, &ui, true, &EN).unwrap();
        assert_eq!(bar.icons.len(), 5);
        assert_eq!(std::ptr::from_ref(&bar.pieces[0].text), layout);
        // Keep the 320-DIP workspace used by this breadcrumb truncation case.
        let left = ui.rects.get(ui.content).unwrap().left;
        ui.resize((left + 320, 600), 96);
        bar.prepare(&engine, path, &ui, true, &EN).unwrap();
        assert!(bar.pieces.first().unwrap().segment.is_none());
        assert_eq!(bar.pieces.last().unwrap().segment, Some(2));
        let p = &bar.pieces[0];
        assert_eq!(bar.hit(p.rect[0] + 1.0, y), Hit::Inert);
        let hidden: Vec<_> = bar.accessibility_hidden_ancestors().collect();
        assert!(!hidden.is_empty());
        for (index, segment) in hidden {
            assert!(!bar.pieces.iter().any(|p| p.segment == Some(index)));
            assert_eq!(bar.ancestor_target(index), Some(segment.path.clone()));
            assert!(index + 1 < bar.segments.len());
        }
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
            assert!(bar.segment_icons[0].is_some());
            let r = bar.pieces[0].rect;
            assert_eq!(r[2] - r[0], 28.);
            assert_eq!(
                bar.pieces[0].tooltip.as_deref(),
                Some(bar.segments[0].label.as_str())
            );
            assert_eq!(bar.hit(r[0] + 1., r[1] + 1.), Hit::Inert);
            assert_eq!(bar.target(0), None);
        }
        bar.prepare(&engine, path, &ui, true, &EN).unwrap();
        assert_eq!(bar.segments.len(), 3);
        assert!(bar.segment_icons.iter().all(Option::is_none));
        assert_eq!(bar.target(0), Some("C:\\".into()));
    }
}
