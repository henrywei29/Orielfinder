//! The native tool panel (08 §6.3): eight groups in the saved order, presets, width /
//! opacity sliders, label box + saved labels, actions and the ⚙ reorder mode.
use super::*;
use crate::geometry::Rect;
use oriel_render::TextStyle;
use windows::Win32::UI::{
    Controls::{
        Dialogs::{ChooseColorW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW},
        EM_SETLIMITTEXT,
    },
    Shell::DefSubclassProc,
};

const TOGGLE: f32 = 34.0;
const PANEL_W: f32 = 284.0;
const ROW_H: f32 = 34.0;
const PAD: f32 = 8.0;
const CAPTION: f32 = 54.0;
const FOOTER: f32 = 30.0;
const BUTTON: f32 = 28.0;
const STEP: f32 = 30.0;
const SWATCH: f32 = 26.0;

/// Legacy 24 × 24 icon paths (annotation-tools.mjs).
fn icon(hit: Hit) -> &'static str {
    match hit {
        Hit::Tool(Tool::Select) => "M4 3v18m-2-18h4m-4 18h4M10 5h10M10 11h8M10 17h10",
        Hit::Tool(Tool::Pan) => "M8 12V5a2 2 0 0 1 4 0v6-8a2 2 0 0 1 4 0v8-5a2 2 0 0 1 4 0v8c0 5-3 8-7 8h-1c-3 0-4-2-6-5l-3-4a2 2 0 0 1 3-2l2 2",
        Hit::Tool(Tool::Pen) | Hit::Toggle => "m4 16 12-12 4 4L8 20l-5 1 1-5m10-10 4 4",
        Hit::Tool(Tool::Rect) => "M4 4h16v16H4z",
        Hit::Tool(Tool::Highlighter) => "m6 15 9-11 5 4-9 11-5-4m0 0-3 5h7M3 22h18",
        Hit::Tool(Tool::Text) => "M4 5V3h16v2M12 3v18m-4 0h8",
        Hit::Tool(Tool::MosaicRect) => "M3 3h18v18H3zM3 9h18M3 15h18M9 3v18M15 3v18",
        Hit::Tool(Tool::MosaicPen) => "m3 17 12-12 5 5L8 22H3v-5M7 13l5 5M11 9l5 5M3 17h5v5",
        Hit::Tool(Tool::RedactRect) => "M3 5h18v14H3zM6 8h12v8H6zM9 8v8M12 8v8M15 8v8",
        Hit::Tool(Tool::RedactPen) => "m3 17 12-12 5 5L8 22H3v-5M6 15l5 5M9 12l5 5M12 9l5 5",
        Hit::Undo => "M8 5 3 10l5 5M3 10h11a6 6 0 0 1 0 12",
        Hit::Copy => "M8 3h13v14M3 8h13v13H3zm0 10 4-5 3 3 2-2 4 4",
        Hit::Export => "M14 3H4v18h16V9L14 3v6h6M12 11v7m-3-3 3 3 3-3",
        _ => "",
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::window::preview::quicklook) enum Hit {
    Toggle,
    Tool(Tool),
    Color(usize),
    Custom,
    Slider(Slider),
    TextBox,
    Presets,
    Undo,
    Copy,
    Export,
    Gear,
    /// A group row (reorder mode).
    Row(Group),
}

pub(super) struct Layout {
    toggle: [f32; 4],
    panel: [f32; 4],
    rows: Vec<(Group, [f32; 4])>,
    gear: [f32; 4],
    status: [f32; 4],
    /// PR-30: how far the rows can scroll when the window is shorter than the panel.
    pub(super) scroll_max: f32,
    offset: f32,
}

fn inside(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[2] && p[1] >= r[1] && p[1] < r[3]
}

impl Layout {
    /// `anchor` = top-right corner; the panel opens leftwards under the toggle and
    /// ends above `limit` (window bottom), scrolling by `scroll` when it does not fit.
    fn new(anchor: [f32; 2], order: &[Group], limit: f32, scroll: f32) -> Self {
        let [right, y] = anchor;
        let toggle = [right - TOGGLE, y, right, y + TOGGLE];
        let x = right - PANEL_W;
        let top = y + TOGGLE + 6.0;
        let full = PAD + order.len() as f32 * ROW_H + FOOTER + PAD * 0.5;
        let room = (limit - top).max(ROW_H * 2.0);
        let scroll_max = (full - room).max(0.0);
        let offset = scroll.clamp(0.0, scroll_max);
        let rows: Vec<_> = order
            .iter()
            .enumerate()
            .map(|(i, &group)| {
                let t = top + PAD + i as f32 * ROW_H - offset;
                (group, [x + PAD, t, x + PANEL_W - PAD, t + ROW_H])
            })
            .collect();
        let bottom = top + PAD + rows.len() as f32 * ROW_H - offset;
        let gear = [
            x + PAD,
            bottom + 2.0,
            x + PAD + BUTTON,
            bottom + 2.0 + BUTTON - 2.0,
        ];
        let status = [gear[2] + 6.0, gear[1], x + PANEL_W - PAD, gear[3]];
        Self {
            toggle,
            panel: [x, top, x + PANEL_W, top + full.min(room)],
            rows,
            gear,
            status,
            scroll_max,
            offset,
        }
    }

    pub(super) fn inside(&self, point: [f32; 2]) -> bool {
        inside(self.panel, point)
    }

    fn row(&self, group: Group) -> Option<[f32; 4]> {
        self.rows.iter().find(|(g, _)| *g == group).map(|(_, r)| *r)
    }

    fn controls(&self, group: Group, image: bool) -> Vec<(Hit, [f32; 4])> {
        let Some(row) = self.row(group) else {
            return Vec::new();
        };
        let x = row[0] + CAPTION;
        let (t, b) = (row[1] + 3.0, row[1] + 3.0 + BUTTON);
        let button = |i: usize| [x + i as f32 * STEP, t, x + i as f32 * STEP + BUTTON, b];
        let tools = |tools: &[Tool]| {
            tools
                .iter()
                .enumerate()
                .map(|(i, &tool)| (Hit::Tool(tool), button(i)))
                .collect::<Vec<_>>()
        };
        match group {
            Group::Navigation => tools(&[Tool::Select, Tool::Pan]),
            Group::Brushes => tools(&[
                Tool::Pen,
                Tool::Highlighter,
                Tool::MosaicPen,
                Tool::RedactPen,
            ]),
            Group::Rectangles => tools(&[Tool::Rect, Tool::MosaicRect, Tool::RedactRect]),
            Group::Colors => {
                let mut out: Vec<_> = (0..5)
                    .map(|i| {
                        let l = x + i as f32 * SWATCH;
                        (Hit::Color(i), [l, t, l + SWATCH - 2.0, b])
                    })
                    .collect();
                let l = x + 5.0 * SWATCH + 4.0;
                out.push((Hit::Custom, [l, t, l + BUTTON, b]));
                out
            }
            Group::Width => vec![(Hit::Slider(Slider::Width), [x, t, row[2] - 40.0, b])],
            Group::Opacity => vec![(Hit::Slider(Slider::Opacity), [x, t, row[2] - 40.0, b])],
            Group::Labels => vec![
                (Hit::Tool(Tool::Text), button(0)),
                (Hit::TextBox, [x + STEP, t + 2.0, x + STEP + 96.0, b - 2.0]),
                (Hit::Presets, [x + STEP + 100.0, t + 2.0, row[2], b - 2.0]),
            ],
            Group::Actions => {
                let mut hits = vec![Hit::Undo];
                if image {
                    hits.push(Hit::Copy);
                }
                hits.push(Hit::Export);
                hits.into_iter()
                    .enumerate()
                    .map(|(i, hit)| (hit, button(i)))
                    .collect()
            }
        }
    }

    pub(super) fn hit(
        &self,
        point: [f32; 2],
        open: bool,
        image: bool,
        order: &[Group],
    ) -> Option<Hit> {
        if inside(self.toggle, point) {
            return Some(Hit::Toggle);
        }
        if !open || !self.inside(point) {
            return None;
        }
        if inside(self.gear, point) {
            return Some(Hit::Gear);
        }
        for &group in order {
            for (hit, r) in self.controls(group, image) {
                let grown = if matches!(hit, Hit::Slider(_)) {
                    [r[0] - 6.0, r[1], r[2] + 6.0, r[3]]
                } else {
                    r
                };
                if inside(grown, point) {
                    return Some(hit);
                }
            }
        }
        self.rows
            .iter()
            .find(|(_, r)| inside(*r, point))
            .map(|(group, _)| Hit::Row(*group))
    }

    /// Reorder target under the pointer: (row, insert after it).
    pub(super) fn drop_target(&self, point: [f32; 2], dragged: Group) -> Option<(Group, bool)> {
        if !self.inside(point) {
            return None;
        }
        self.rows
            .iter()
            .find(|(g, r)| *g != dragged && point[1] >= r[1] && point[1] < r[3])
            .map(|(g, r)| (*g, point[1] >= (r[1] + r[3]) * 0.5))
    }

    pub(super) fn slider_fraction(&self, slider: Slider, x: f32) -> Option<f32> {
        let group = match slider {
            Slider::Width => Group::Width,
            Slider::Opacity => Group::Opacity,
        };
        let (_, r) = self
            .controls(group, false)
            .into_iter()
            .find(|(hit, _)| *hit == Hit::Slider(slider))?;
        Some(((x - r[0] - 6.0) / (r[2] - r[0] - 12.0)).clamp(0.0, 1.0))
    }

    fn rect_of(&self, hit: Hit, image: bool) -> Option<[f32; 4]> {
        let rect = self.rows.iter().find_map(|(group, _)| {
            self.controls(*group, image)
                .into_iter()
                .find(|(h, _)| *h == hit)
                .map(|(_, r)| r)
        })?;
        // A native label editor is not clipped by the panel's drawing clip.
        (rect[1] >= self.panel[1] && rect[3] <= self.panel[3]).then_some(rect)
    }
}

#[test]
fn quicklook_scrolled_label_cannot_capture_the_zoom_slider() {
    let anchor = super::anchor(500., true);
    let layout = Layout::new(anchor, &Group::DEFAULT, 296., 0.);
    assert!(layout.scroll_max > 0.);
    assert!(layout.rect_of(Hit::TextBox, true).is_none());
    let scrolled = Layout::new(anchor, &Group::DEFAULT, 296., layout.scroll_max);
    let label = scrolled.rect_of(Hit::TextBox, true).unwrap();
    assert!(label[1] >= scrolled.panel[1] && label[3] <= scrolled.panel[3]);
}

/// Text layouts of the panel, rebuilt only when a shown value changes.
#[derive(Default)]
pub(super) struct Texts {
    pub dirty: bool,
    key: String,
    captions: Vec<(Group, TextLayout)>,
    width: Option<TextLayout>,
    opacity: Option<TextLayout>,
    label: Option<TextLayout>,
    presets: Option<TextLayout>,
    gear: Option<TextLayout>,
    status: Option<TextLayout>,
    tip: Option<(Hit, TextLayout)>,
}

fn shape(engine: &TextEngine, text: &str, w: f32, h: f32, size: f32) -> Option<TextLayout> {
    let units: Vec<u16> = text.encode_utf16().collect();
    engine
        .layout_sized(&units, w, h, TextStyle::Name, false, Some(size))
        .ok()
}

impl Ink {
    pub(in crate::window::preview::quicklook) fn relocalize(&mut self) {
        self.texts = Texts::default();
    }
    pub(in crate::window::preview::quicklook) fn layout(
        &mut self,
        anchor: [f32; 2],
        limit: f32,
        image: bool,
        engine: &TextEngine,
        strings: &Strings,
    ) {
        let _ = image;
        let layout = Layout::new(anchor, &self.order, limit, self.panel_scroll);
        self.panel_scroll = layout.offset;
        self.layout = Some(layout);
        let tip = self.hover.and_then(|hit| {
            Some(match hit {
                Hit::Toggle => strings.ink_text(0),
                Hit::Tool(tool) => strings.ink_tool(tool),
                Hit::Undo => strings.ink_text(3),
                Hit::Copy => strings.ink_text(4),
                Hit::Export => strings.ink_text(5),
                Hit::Custom => strings.ink_text(6),
                Hit::Gear => strings.ink_text(7),
                _ => return None,
            })
            .map(|text| (hit, text))
        });
        if tip.map(|(hit, _)| hit) != self.texts.tip.as_ref().map(|(hit, _)| *hit) {
            self.texts.tip =
                tip.and_then(|(hit, text)| Some((hit, shape(engine, text, 260.0, 24.0, 12.0)?)));
        }
        let key = format!(
            "{}|{}|{}|{}|{}|{}",
            self.width,
            self.opacity(self.tool),
            self.text,
            self.status.unwrap_or_default(),
            strings.lang().code(),
            self.tool.mask()
        );
        if !self.texts.dirty && self.texts.key == key && !self.texts.captions.is_empty() {
            return;
        }
        let opacity = if self.tool.mask() {
            100
        } else {
            self.opacity(self.tool)
        };
        let texts = &mut self.texts;
        texts.dirty = false;
        texts.key = key;
        texts.captions = Group::DEFAULT
            .iter()
            .filter_map(|&g| {
                Some((
                    g,
                    shape(engine, strings.ink_group(g), CAPTION, ROW_H, 11.0)?,
                ))
            })
            .collect();
        texts.width = shape(engine, &self.width.to_string(), 36.0, ROW_H, 12.0);
        texts.opacity = shape(engine, &format!("{opacity}%"), 40.0, ROW_H, 12.0);
        texts.label = shape(engine, &self.text, 90.0, 24.0, 12.0);
        texts.presets = shape(
            engine,
            &format!("{} ▾", strings.ink_text(1)),
            90.0,
            24.0,
            12.0,
        );
        texts.gear = shape(engine, "⚙", BUTTON, BUTTON, 15.0);
        texts.status = self
            .status
            .and_then(|status| shape(engine, status, PANEL_W - 48.0, BUTTON, 11.0));
        if let Some(gear) = &texts.gear {
            let _ = gear.center();
        }
    }

    /// Toggle button and (when open) the panel; drawn over the content.
    pub(in crate::window::preview::quicklook) fn draw_panel(
        &self,
        frame: &Frame<'_>,
        palette: super::paint::Palette,
        image: bool,
    ) {
        let Some(layout) = &self.layout else {
            return;
        };
        let accent = palette.link;
        let hovered = |hit: Hit| self.hover == Some(hit);
        // Toggle.
        frame.rounded_shadow(layout.toggle, 10.0, 6.0, 0.18);
        frame.rounded_fill(
            layout.toggle,
            10.0,
            if self.open {
                palette.layer
            } else {
                palette.background
            },
        );
        frame.rounded_outline(layout.toggle, 10.0, 1.0, palette.border);
        let inset = |r: [f32; 4], d: f32| [r[0] + d, r[1] + d, r[2] - d, r[3] - d];
        frame.icon(
            icon(Hit::Toggle),
            inset(layout.toggle, 7.0),
            if self.open { accent } else { palette.ink },
            1.7,
        );
        if !self.open {
            self.draw_tip(frame, layout, palette, image);
            return;
        }
        frame.rounded_shadow(layout.panel, 10.0, 10.0, 0.2);
        frame.rounded_fill(layout.panel, 10.0, palette.background);
        frame.rounded_outline(layout.panel, 10.0, 1.0, palette.border);
        // PR-30: rows scrolled out of a short panel stay inside its border.
        frame.clip([
            layout.panel[0],
            layout.panel[1] + 1.0,
            layout.panel[2],
            layout.panel[3] - 1.0,
        ]);
        let dragged = match &self.drag {
            Some(Drag::Group {
                group, moved: true, ..
            }) => Some(*group),
            _ => None,
        };
        for &(group, row) in &layout.rows {
            if self.editing {
                frame.rounded_outline(row, 6.0, 1.0, palette.border);
            }
            if dragged == Some(group) {
                frame.rounded_fill_alpha(row, 6.0, accent, 0.10);
                continue;
            }
            self.draw_row(frame, layout, palette, group, row, image, &hovered);
        }
        if let Some(Drag::Group {
            group,
            point,
            moved: true,
            ..
        }) = &self.drag
        {
            if let Some(row) = layout.row(*group) {
                let h = row[3] - row[1];
                let top =
                    (point[1] - h * 0.5).clamp(layout.panel[1] + 1.0, layout.panel[3] - h - 1.0);
                let ghost = [row[0], top, row[2], top + h];
                frame.rounded_fill_alpha(ghost, 6.0, palette.layer, 0.95);
                frame.rounded_outline(ghost, 6.0, 1.0, accent);
                self.draw_row(frame, layout, palette, *group, ghost, image, &hovered);
            }
        }
        // Footer: ⚙ and the reorder status.
        if self.editing || hovered(Hit::Gear) {
            frame.rounded_fill_alpha(
                layout.gear,
                6.0,
                accent,
                if self.editing { 0.22 } else { 0.10 },
            );
        }
        if let Some(gear) = &self.texts.gear {
            frame.text_layout(gear, layout.gear, palette.ink, 1.0);
        }
        if let Some(status) = &self.texts.status {
            frame.text_layout(status, layout.status, palette.subtle, 1.0);
        }
        if layout.scroll_max > 0.0 {
            let [_, t, r, b] = layout.panel;
            let room = b - t - 8.0;
            let thumb = (room * room / (room + layout.scroll_max)).max(16.0);
            let y = t + 4.0 + (room - thumb) * layout.offset / layout.scroll_max;
            frame.rounded_fill_alpha([r - 6.0, y, r - 3.0, y + thumb], 1.5, palette.ink, 0.3);
        }
        frame.unclip();
        self.draw_tip(frame, layout, palette, image);
    }

    fn draw_tip(
        &self,
        frame: &Frame<'_>,
        layout: &Layout,
        palette: super::paint::Palette,
        image: bool,
    ) {
        let Some((hit, tip)) = &self.texts.tip else {
            return;
        };
        if !self.tip_ready || self.hover != Some(*hit) || self.drag.is_some() {
            return;
        }
        let anchor = match hit {
            Hit::Toggle => Some(layout.toggle),
            Hit::Gear => Some(layout.gear),
            _ => layout.rect_of(*hit, image),
        };
        let Some(anchor) = anchor else {
            return;
        };
        let width = tip.width() + 16.0;
        let left = anchor[0].min(layout.toggle[2] - width);
        let r = [left, anchor[3] + 4.0, left + width, anchor[3] + 30.0];
        frame.rounded_fill(r, crate::theme::metrics::POPUP_RADIUS, palette.background);
        frame.rounded_outline(r, crate::theme::metrics::POPUP_RADIUS, 1., palette.border);
        frame.text_layout(
            tip,
            crate::controls::nav_text_rect([r[0] + 8., r[1], r[2], r[3]], tip.bounds()),
            palette.ink,
            1.0,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_row(
        &self,
        frame: &Frame<'_>,
        layout: &Layout,
        palette: super::paint::Palette,
        group: Group,
        row: [f32; 4],
        image: bool,
        hovered: &dyn Fn(Hit) -> bool,
    ) {
        let accent = palette.link;
        let shift = |r: [f32; 4]| {
            let original = layout.row(group).unwrap_or(row);
            let dy = row[1] - original[1];
            [r[0], r[1] + dy, r[2], r[3] + dy]
        };
        if let Some((_, caption)) = self.texts.captions.iter().find(|(g, _)| *g == group) {
            frame.text_layout(
                caption,
                [row[0], row[1], row[0] + CAPTION, row[3]],
                palette.subtle,
                1.0,
            );
        }
        for (hit, r) in layout.controls(group, image) {
            let r = shift(r);
            match hit {
                Hit::Tool(_) | Hit::Undo | Hit::Copy | Hit::Export => {
                    let selected = hit == Hit::Tool(self.tool);
                    if selected {
                        frame.rounded_fill_alpha(r, 6.0, accent, 0.22);
                    } else if hovered(hit) && !self.editing {
                        frame.rounded_fill_alpha(r, 6.0, palette.ink, 0.08);
                    }
                    let disabled = matches!(hit, Hit::Copy | Hit::Export) && self.busy();
                    frame.icon(
                        icon(hit),
                        [r[0] + 5.0, r[1] + 5.0, r[2] - 5.0, r[3] - 5.0],
                        if disabled && crate::theme::palette().is_high_contrast {
                            crate::theme::palette().text_disabled.rgb
                        } else if disabled {
                            palette.border
                        } else if selected {
                            accent
                        } else {
                            palette.ink
                        },
                        1.7,
                    );
                }
                Hit::Color(i) => {
                    let color = oriel_preview::annotate::PRESETS[i];
                    let c = [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5];
                    frame.disc(c, 8.0, color);
                    if self.color == color {
                        frame.ring(c, 11.0, 1.6, palette.ink);
                    }
                }
                Hit::Custom => {
                    let c = [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5];
                    frame.ring(c, 10.0, 1.2, palette.border);
                    frame.disc(c, 7.0, self.color);
                    if !oriel_preview::annotate::PRESETS.contains(&self.color) {
                        frame.ring(c, 12.0, 1.6, palette.ink);
                    }
                }
                Hit::Slider(slider) => {
                    let disabled = slider == Slider::Opacity && self.tool.mask();
                    let border = crate::theme::palette()
                        .disabled_ink(crate::theme::PaintColor::opaque(palette.border), !disabled)
                        .rgb;
                    let fraction = match slider {
                        Slider::Width => f32::from(self.width - 1) / 23.0,
                        Slider::Opacity if disabled => 1.0,
                        Slider::Opacity => f32::from(self.opacity(self.tool) - 10) / 90.0,
                    };
                    let y = (r[1] + r[3]) * 0.5;
                    let (l, w) = (r[0] + 6.0, r[2] - r[0] - 12.0);
                    frame.rounded_fill(
                        [l, y - 1.5, l + w, y + 1.5],
                        crate::theme::metrics::SLIDER_RADIUS,
                        border,
                    );
                    frame.rounded_fill(
                        [l, y - 1.5, l + w * fraction, y + 1.5],
                        crate::theme::metrics::SLIDER_RADIUS,
                        if disabled { border } else { accent },
                    );
                    frame.disc(
                        [l + w * fraction, y],
                        6.5,
                        if disabled { border } else { accent },
                    );
                    let value = match slider {
                        Slider::Width => &self.texts.width,
                        Slider::Opacity => &self.texts.opacity,
                    };
                    if let Some(value) = value {
                        frame.text_layout(
                            value,
                            [r[2] + 4.0, row[1], row[2] + 44.0, row[3]],
                            crate::theme::palette()
                                .disabled_ink(
                                    crate::theme::PaintColor::opaque(palette.ink),
                                    !disabled,
                                )
                                .rgb,
                            1.0,
                        );
                    }
                }
                Hit::TextBox => {
                    frame.rounded_fill(r, crate::theme::metrics::CONTROL_RADIUS, palette.layer);
                    frame.rounded_outline(
                        r,
                        crate::theme::metrics::CONTROL_RADIUS,
                        1.0,
                        palette.border,
                    );
                    if self.label_edit.is_none() {
                        if let Some(label) = &self.texts.label {
                            frame.clip(r);
                            frame.text_layout(
                                label,
                                crate::controls::nav_text_rect(
                                    [
                                        r[0] + crate::theme::metrics::FIELD_PADDING,
                                        r[1],
                                        r[2] - 2.0,
                                        r[3],
                                    ],
                                    label.bounds(),
                                ),
                                palette.ink,
                                1.0,
                            );
                            frame.unclip();
                        }
                    }
                }
                Hit::Presets => {
                    if hovered(hit) && !self.editing {
                        frame.rounded_fill_alpha(
                            r,
                            crate::theme::metrics::CONTROL_RADIUS,
                            palette.ink,
                            0.08,
                        );
                    }
                    frame.rounded_outline(
                        r,
                        crate::theme::metrics::CONTROL_RADIUS,
                        1.0,
                        palette.border,
                    );
                    if let Some(presets) = &self.texts.presets {
                        frame.clip(r);
                        frame.text_layout(
                            presets,
                            crate::controls::nav_text_rect(
                                [
                                    r[0] + crate::theme::metrics::FIELD_PADDING,
                                    r[1],
                                    r[2] - 2.0,
                                    r[3],
                                ],
                                presets.bounds(),
                            ),
                            if self.presets.is_empty() {
                                palette.subtle
                            } else {
                                palette.ink
                            },
                            1.0,
                        );
                        frame.unclip();
                    }
                }
                Hit::Toggle | Hit::Gear | Hit::Row(_) => {}
            }
        }
    }
}

/// Starts the inline label EDIT when the click hits the text box (outside borrows).
pub(in crate::window::preview::quicklook) fn try_start_label_edit(
    hwnd: HWND,
    point: [f32; 2],
) -> bool {
    let Some((bounds, dpi, text, old)) = native::window(hwnd, |view| {
        let ink = &view.ink;
        if !ink.open || ink.editing || !view.ink_available() {
            return None;
        }
        let image = view.ink.doc.as_ref().is_some_and(|d| d.image);
        let rect = ink.layout.as_ref()?.rect_of(Hit::TextBox, image)?;
        inside(rect, point).then(|| {
            (
                rect,
                view.gfx.dpi(),
                ink.text.clone(),
                ink.label_edit.as_ref().map(|edit| edit.hwnd),
            )
        })
    })
    .flatten() else {
        return false;
    };
    if let Some(old) = old {
        edit::focus(old, true);
        return true;
    }
    let bounds = bounds.map(|v| (v * dpi / 96.).round() as i32);
    let rect = Rect {
        left: bounds[0],
        top: bounds[1],
        right: bounds[2],
        bottom: bounds[3],
    };
    let text: Vec<_> = text.encode_utf16().chain([0]).collect();
    let Ok(mut host) = edit::EditHost::create_borderless(
        hwnd,
        rect,
        dpi as u32,
        &text,
        CMD_LABEL.into(),
        subclass,
        12.,
    ) else {
        return true;
    };
    let _ = host.update_line(rect, dpi as u32, 12., crate::theme::metrics::FIELD_PADDING);
    let child = host.hwnd;
    let mut unowned = Some(host);
    native::window(hwnd, |view| view.ink.label_edit = unowned.take());
    // SAFETY: child was created by this thread; no App borrow survives these calls.
    unsafe {
        if unowned.is_some() {
            let _ = DestroyWindow(child);
            return true;
        }
        SendMessageW(
            child,
            EM_SETLIMITTEXT,
            WPARAM(oriel_preview::annotate::MAX_LABEL_CHARS),
            LPARAM(0),
        );
        let _ = ShowWindow(child, SW_SHOW);
    }
    edit::focus(child, true);
    invalidate(hwnd);
    true
}

/// Enter / focus loss commit the label, Esc keeps the old one.
pub(super) fn finish_label_edit(parent: HWND, child: HWND, commit: bool) {
    let Some(host) = native::window(parent, |view| {
        view.ink
            .label_edit
            .as_ref()
            .is_some_and(|edit| edit.hwnd == child)
            .then(|| view.ink.label_edit.take())
            .flatten()
    })
    .flatten() else {
        return;
    };
    if commit {
        let text = edit::text(child);
        native::window(parent, |view| view.ink.set_text(text));
    }
    // SAFETY: we own the child and hold no App borrow.
    unsafe {
        if GetFocus() == child {
            edit::focus(parent, false);
        }
        let _ = DestroyWindow(child);
    }
    drop(host);
    invalidate(parent);
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: comctl32 calls this for our label EDIT; the parent owns the control.
    unsafe {
        match msg {
            WM_KEYDOWN if wp.0 == 0x0D || wp.0 == 0x1B => return LRESULT(0),
            WM_CHAR if wp.0 == 0x0D || wp.0 == 0x1B => {
                if let Ok(parent) = GetParent(hwnd) {
                    finish_label_edit(parent, hwnd, wp.0 == 0x0D);
                }
                return LRESULT(0);
            }
            WM_KILLFOCUS => {
                if let Ok(parent) = GetParent(hwnd) {
                    let _ = PostMessageW(
                        parent,
                        WM_COMMAND,
                        WPARAM(CMD_LABEL.into()),
                        LPARAM(hwnd.0 as isize),
                    );
                }
            }
            WM_GETDLGCODE => return LRESULT(DLGC_WANTALLKEYS as isize),
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

/// Applies a saved label: text, colour, text tool (legacy `label-presets.mjs`).
pub(in crate::window::preview::quicklook) fn apply_preset(view: &mut Window, index: usize) {
    if let Some(preset) = view.ink.presets.get(index).cloned() {
        view.ink.set_text(preset.text);
        view.ink.set_color(preset.color);
        view.ink.select_tool(Tool::Text);
        if let Some(reader) = &mut view.state.pdf {
            reader.clear_selection();
        }
        invalidate(view.hwnd);
    }
}

pub(super) fn presets_menu(hwnd: HWND) {
    let Some((at, items)) = native::window(hwnd, |view| {
        let image = view.ink.doc.as_ref().is_some_and(|d| d.image);
        let rect = view.ink.layout.as_ref()?.rect_of(Hit::Presets, image)?;
        let dpi = view.gfx.dpi() / 96.0;
        let items: Vec<String> = view
            .ink
            .presets
            .iter()
            .map(|p| p.text.chars().take(60).collect())
            .collect();
        Some((
            [
                (rect[0] * dpi).round() as i32,
                (rect[3] * dpi).round() as i32,
            ],
            items,
        ))
    })
    .flatten() else {
        return;
    };
    // SAFETY: a private popup menu tracked on this thread with no App borrow held.
    let picked = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        if items.is_empty() {
            let text: Vec<u16> = browse::strings()
                .ink_text(2)
                .encode_utf16()
                .chain([0])
                .collect();
            let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(text.as_ptr()));
        }
        for (i, item) in items.iter().enumerate() {
            let text: Vec<u16> = item.replace('&', "&&").encode_utf16().chain([0]).collect();
            let _ = AppendMenuW(menu, MF_STRING, i + 1, PCWSTR(text.as_ptr()));
        }
        let point = platform::client_to_screen(hwnd, at);
        let id = TrackPopupMenuEx(
            menu,
            (TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN).0,
            point[0],
            point[1],
            hwnd,
            None,
        )
        .0 as usize;
        let _ = DestroyMenu(menu);
        id
    };
    if picked > 0 {
        native::window(hwnd, |view| apply_preset(view, picked - 1));
    }
}

pub(super) fn color_dialog(hwnd: HWND) {
    let Some((color, mut custom)) =
        native::window(hwnd, |view| (view.ink.color, view.ink.custom_colors))
    else {
        return;
    };
    let bgr = |rgb: u32| ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF);
    let mut colors: [COLORREF; 16] = custom.map(|c| COLORREF(bgr(c)));
    let mut choose = CHOOSECOLORW {
        lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: hwnd,
        rgbResult: COLORREF(bgr(color)),
        lpCustColors: colors.as_mut_ptr(),
        Flags: CC_RGBINIT | CC_FULLOPEN,
        ..Default::default()
    };
    // SAFETY: modal dialog on this thread with no App borrow; the struct and the
    // custom-colour array outlive the call.
    let ok = unsafe { ChooseColorW(&mut choose) }.as_bool();
    for (dest, value) in custom.iter_mut().zip(colors) {
        *dest = bgr(value.0);
    }
    native::window(hwnd, |view| {
        view.ink.custom_colors = custom;
        if ok {
            view.ink.set_color(bgr(choose.rgbResult.0));
        }
        invalidate(hwnd);
    });
}
