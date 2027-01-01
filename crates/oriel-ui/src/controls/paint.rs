use super::*;
use crate::theme::{PaintColor, Palette};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};

pub(super) fn visible_card(
    radio: &Radio,
    i: usize,
    row: [f32; 4],
    [clip_top, clip_bottom]: [f32; 2],
) -> Option<[f32; 4]> {
    let card = radio.rect(i, row);
    (card[3] > clip_top && card[1] < clip_bottom).then_some(card)
}

/// Prepared on value/layout/font/language changes or first entry into the viewport.
#[derive(Clone)]
pub struct ControlText {
    pub width: f32,
    pub name: TextLayout,
    pub icon: Option<TextLayout>,
    pub description: TextLayout,
    pub value: TextLayout,
    pub items: Vec<TextLayout>,
    pub badge: Option<TextLayout>,
}
#[derive(Clone, Copy, Default)]
pub struct Visual {
    pub hover: bool,
    pub pressed: bool,
    pub focused: bool,
}
#[derive(Clone, Copy)]
pub struct RowStyle {
    pub card: bool,
    pub label: bool,
    pub description: bool,
}
impl Default for RowStyle {
    fn default() -> Self {
        Self {
            card: true,
            label: true,
            description: true,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ButtonPaint {
    pub fill: PaintColor,
    pub border: PaintColor,
    pub foreground: PaintColor,
    pub opacity: f32,
}
#[derive(Clone, Copy, Debug)]
pub struct TogglePaint {
    pub fill: Option<PaintColor>,
    pub border: PaintColor,
    pub thumb: PaintColor,
}
pub fn toggle_paint(p: Palette, on: bool, enabled: bool, v: Visual) -> TogglePaint {
    let t = p.controls();
    TogglePaint {
        fill: if p.is_high_contrast && !enabled {
            None
        } else {
            Some(if !on {
                t.toggle_off
            } else if v.pressed {
                t.toggle_on_pressed
            } else if v.hover {
                t.toggle_on_hover
            } else {
                t.toggle_on
            })
        },
        border: p.disabled_ink(p.border_control, enabled),
        thumb: p.disabled_ink(if on { t.toggle_knob } else { p.text_secondary }, enabled),
    }
}
pub fn button_paint(p: Palette, style: ButtonStyle, enabled: bool, v: Visual) -> ButtonPaint {
    if p.is_high_contrast {
        let accent = matches!(style, ButtonStyle::Accent) && enabled;
        let foreground = if !enabled {
            p.text_disabled
        } else if accent {
            p.on_accent
        } else {
            p.hover_text
        };
        return ButtonPaint {
            fill: if accent { p.accent } else { p.bg_layer3 },
            border: foreground,
            foreground,
            opacity: 1.,
        };
    }
    let t = p.controls();
    let hover = enabled && v.hover;
    let pressed = enabled && v.pressed;
    let fill = match style {
        ButtonStyle::Normal => {
            let overlay = if pressed {
                p.toolbar_pressed
            } else if hover {
                p.toolbar_hover
            } else {
                PaintColor::TRANSPARENT
            };
            PaintColor::opaque(overlay.blend_over(p.bg_layer2.rgb))
        }
        ButtonStyle::Accent => {
            if !enabled {
                t.accent_button_disabled
            } else if pressed {
                t.accent_button_pressed
            } else if hover {
                t.accent_button_hover
            } else {
                t.accent_button
            }
        }
        ButtonStyle::Danger => {
            if pressed {
                t.danger_button_pressed
            } else if hover {
                t.danger_button_hover
            } else {
                t.danger_button
            }
        }
    };
    ButtonPaint {
        fill,
        border: if matches!(style, ButtonStyle::Normal) {
            p.border_control
        } else {
            PaintColor::TRANSPARENT
        },
        foreground: match style {
            ButtonStyle::Normal => p.text_primary,
            ButtonStyle::Accent => t.accent_button_text,
            ButtonStyle::Danger => t.danger_button_text,
        },
        opacity: if enabled { 1. } else { 0.3 },
    }
}
pub fn card_label_rect(card: [f32; 4], bounds: [f32; 4], has_description: bool) -> [f32; 4] {
    let row = [card[0] + 16., card[1], card[2] - 16., card[3]];
    if has_description {
        [row[0], card[1] + 16. - bounds[1], row[2], row[3]]
    } else {
        nav_text_rect(row, bounds)
    }
}
impl Control {
    fn center_card_text(&self, width: f32) -> bool {
        self.glyph.is_some() && !self.description.is_empty() && !self.stacked_action(width)
    }

    pub(crate) fn card_text_positions(
        &self,
        card: [f32; 4],
        name: [f32; 4],
        description: [f32; 4],
    ) -> ([f32; 4], f32) {
        let image_combo = matches!(&self.kind, Kind::Combo(c) if c.row_height > Combo::ROW_HEIGHT);
        let mut header = card;
        if image_combo {
            header[3] = card[1] + 76.;
        } else if matches!(self.kind, Kind::ColorBox(_) | Kind::Hue(_)) {
            header[3] = card[1] + 34.;
        } else if matches!(self.kind, Kind::Radio(_)) {
            header[3] = card[1] + 64.;
        }
        let mut label = card_label_rect(header, name, !self.description.is_empty() && !image_combo);
        label[0] += self.glyph_indent();
        if self.center_card_text(card[2] - card[0]) {
            let height = name[3] - name[1] + 4. + (description[3] - description[1]);
            let padding = ((card[3] - card[1] - height) * 0.5).max(16.);
            label[1] = card[1] + padding - name[1];
        }
        let description_y = if image_combo {
            card[1] + 82.
        } else {
            label[1] + name[3] + 4. - description[1]
        };
        (label, description_y)
    }
}
/// The border of a text box.
pub(super) fn edit_border(p: &Palette, focused: bool, invalid: bool) -> PaintColor {
    if invalid {
        return invalid_border(p);
    }
    if !focused {
        p.border_control
    } else if p.is_high_contrast {
        p.focus_visual
    } else {
        p.textbox_focus_border
    }
}

/// The user can choose the colors of high contrast, and there a danger color can be the same
/// as one of the usual borders or hard to see. The color of the text always stands out.
fn invalid_border(p: &Palette) -> PaintColor {
    let usual = [p.border_control, p.textbox_focus_border, p.focus_visual];
    let stands_out = |color: &PaintColor| {
        usual.iter().all(|border| border.rgb != color.rgb)
            && crate::theme::contrast_ratio(*color, p.bg_layer2) >= 3.
    };
    let danger = [p.danger_caption_close, p.danger_toast];
    let color = danger.into_iter().find(stands_out);
    color.unwrap_or(p.text_primary)
}

pub fn edit_box_rect(card: [f32; 4]) -> [f32; 4] {
    let cy = (card[1] + card[3]) * 0.5;
    [card[2] - 250., cy - 17., card[2] - 16., cy + 17.]
}
pub fn edit_content_rect(outer: [f32; 4], line_height: f32) -> [f32; 4] {
    let height = line_height.min((outer[3] - outer[1] - 4.).max(1.));
    let y = (outer[1] + outer[3] - height) * 0.5;
    let inset = ((outer[2] - outer[0]) * 0.2).min(8.);
    [outer[0] + inset, y, outer[2] - inset, y + height]
}
pub fn control_box_rect(control: &Control, card: [f32; 4]) -> [f32; 4] {
    if control.glyph.is_some() {
        let cy = if control.stacked_action(card[2] - card[0]) {
            card[3] - 30.
        } else {
            (card[1] + card[3]) * 0.5
        };
        if matches!(control.kind, Kind::Toggle(_)) {
            return [card[2] - 66., cy - 11., card[2] - 24., cy + 11.];
        }
        return [
            (card[2] - 196.).max(card[0] + 16.),
            cy - 18.,
            card[2] - 16.,
            cy + 18.,
        ];
    }
    let mut r = edit_box_rect(card);
    if matches!(
        control.binding,
        Some("DownloaderMaxActive" | "DownloaderSpeedLimit")
    ) {
        // Short values leave room for longer translated names on narrow pages.
        r[0] = r[0].max(card[2] - 154.);
    }
    if matches!(control.id.as_str(), "dl.programPort" | "dl.programSecret") {
        r[0] = r[0]
            .max(card[2] - 154.)
            .max(card[0] + (card[2] - card[0]) * 0.4);
    }
    if matches!(&control.kind, Kind::TextBox(text) if text.fill_slot) {
        return [card[0], r[1], card[2], r[3]];
    }
    if matches!(&control.kind, Kind::Combo(c) if c.row_height > Combo::ROW_HEIGHT) {
        let cy = card[1] + 38.;
        r[0] = (card[2] - 346.).max(card[0] + 16.);
        r[1] = cy - 26.;
        r[3] = cy + 26.;
    }
    r
}
pub fn button_width(measured: f32, available: f32) -> f32 {
    (measured + 24.).ceil().min(available.max(1.))
}
fn combo_text_rect(combo: &Combo, bounds: [f32; 4], selected: bool) -> [f32; 4] {
    let left = bounds[0]
        + 10.
        + if combo.row_height > Combo::ROW_HEIGHT {
            50.
        } else {
            0.
        };
    // The chevron starts 17 DIP from the right edge; leave its usual 8 DIP gap.
    let right = bounds[2] - if selected { 25. } else { 10. };
    [left, bounds[1], right.max(left + 1.), bounds[3]]
}
impl ControlText {
    pub(super) fn content_height(&self, control: &Control, label: bool, description: bool) -> f32 {
        let bounds = self.name.bounds();
        let name_height = bounds[3] - bounds[1];
        if !description || control.description.is_empty() {
            return if label {
                (name_height + 24.).ceil()
            } else {
                0.
            };
        }
        let padding = if matches!(&control.kind, Kind::Combo(c) if c.row_height > Combo::ROW_HEIGHT)
        {
            82. + 8.
        } else if !label {
            24.
        } else if control.center_card_text(self.width) {
            16. + name_height + 4. + 16.
        } else {
            16. + name_height + 4. + 12.
        };
        let action = if control.stacked_action(self.width) {
            48.
        } else {
            0.
        };
        (padding + self.description.height() + action).ceil()
    }

    pub fn overflow_tooltip<'a>(&self, control: &'a Control) -> Option<&'a str> {
        let truncated = |text: &TextLayout| text.width() > text.max_width() + 0.5;
        match &control.kind {
            Kind::Combo(combo) if combo.open => self
                .items
                .get(combo.highlight)
                .filter(|text| truncated(text))
                .and_then(|_| combo.items.get(combo.highlight).map(String::as_str)),
            Kind::Combo(combo) if truncated(&self.value) => {
                combo.items.get(combo.selected).map(String::as_str)
            }
            Kind::Button(_) if truncated(&self.value) => Some(&control.name),
            _ => None,
        }
    }
    pub fn new(
        engine: &TextEngine,
        control: &Control,
        width: f32,
        level: f32,
    ) -> windows::core::Result<Self> {
        let layout = |text: &str, size, width, style| {
            engine.layout_sized(
                &text.encode_utf16().collect::<Vec<_>>(),
                width,
                36. + level,
                style,
                false,
                Some(size),
            )
        };
        let wrapped = |text: &str, size: f32, width: f32| {
            let units: Vec<_> = text.encode_utf16().collect();
            // Even one UTF-16 unit per line plus a trailing newline must fit.
            let lines = units.len() + 1;
            engine.layout_wrapped(
                &units,
                width.max(1.),
                size * 1.2 * lines as f32,
                size,
                lines,
                false,
            )
        };
        let items = match &control.kind {
            Kind::Combo(c) => &c.items[..],
            Kind::Radio(r) => &r.items[..],
            _ => &[],
        };
        let mut reserved: f32 = if control.id.starts_with("dl.name.") {
            32.
        } else if matches!(
            control.kind,
            Kind::Combo(_) | Kind::TextBox(_) | Kind::Slider(_) | Kind::Button(_)
        ) {
            280.
        } else {
            110.
        };
        let image_combo =
            matches!(&control.kind, Kind::Combo(c) if c.row_height > Combo::ROW_HEIGHT);
        let box_rect = control_box_rect(control, [0., 0., width, 100.]);
        if matches!(
            control.binding,
            Some("DownloaderMaxActive" | "DownloaderSpeedLimit")
        ) {
            reserved = width - box_rect[0] + 30.;
        } else if control.stacked_action(width) {
            reserved = 32. + control.glyph_indent();
        } else if control.glyph.is_some() {
            reserved = width - box_rect[0] + 16. + control.glyph_indent() + 12.;
        }
        let value_width = if let Kind::Combo(combo) = &control.kind {
            let r = combo_text_rect(combo, box_rect, true);
            r[2] - r[0]
        } else {
            220.
        };
        let item_width = if matches!(control.kind, Kind::Radio(_)) {
            116.
        } else if let Kind::Combo(combo) = &control.kind {
            let r = combo_text_rect(combo, box_rect, false);
            r[2] - r[0]
        } else {
            value_width
        };
        let label = match &control.kind {
            Kind::Button(_) => control.name.clone(),
            Kind::Slider(s) if control.id == "appearance.density" => density_label(s.value),
            Kind::Slider(s) if control.id == "appearance.scale" => {
                format!("{} px", number_string(s.value))
            }
            Kind::Slider(s) => slider_label(s),
            _ => control.data().value,
        };
        let value = if let Some(icon) = control.button_icon {
            engine.layout_sized(
                &[icon],
                14. + level,
                36. + level,
                TextStyle::Icon,
                false,
                Some(14. + level),
            )?
        } else if matches!(control.kind, Kind::Button(_) | Kind::Combo(_)) {
            // Keep full shaped metrics for sizing/tooltips; SetMaxWidth changes
            // only the cached drawing box, with single-line character ellipsis.
            let text = layout(
                &label,
                14. + level,
                32767.,
                if matches!(control.kind, Kind::Button(_)) {
                    TextStyle::Strong
                } else {
                    TextStyle::Name
                },
            )?;
            let drawing_width =
                if control.glyph.is_some() && matches!(control.kind, Kind::Button(_)) {
                    box_rect[2] - box_rect[0] - 24.
                } else if matches!(control.kind, Kind::Button(_)) {
                    let button = button_width(text.width(), width - 32.);
                    if !control.id.starts_with("dl.name.") {
                        reserved = reserved.max(button + 48.);
                    }
                    button - 24.
                } else {
                    value_width
                };
            text.set_width(drawing_width.max(1.))?;
            text
        } else {
            layout(&label, 14. + level, value_width, TextStyle::Name)?
        };
        Ok(Self {
            badge: if control.badge.is_empty() {
                None
            } else {
                Some(layout(
                    &control.badge,
                    12. + level,
                    280.,
                    TextStyle::Secondary,
                )?)
            },
            width,
            icon: control
                .glyph
                .map(|glyph| {
                    engine.layout_sized(
                        &[glyph],
                        28.,
                        32. + level,
                        TextStyle::Icon,
                        false,
                        Some(18. + level),
                    )
                })
                .transpose()?,
            name: if control.glyph.is_some() {
                wrapped(
                    control.row_label.as_deref().unwrap_or(&control.name),
                    14. + level,
                    width - reserved,
                )?
            } else if matches!(
                control.id.as_str(),
                "general.backupStatus" | "recommended.intro"
            ) {
                wrapped(&control.name, 14. + level, width - 32.)?
            } else {
                layout(
                    control.row_label.as_deref().unwrap_or(&control.name),
                    14. + level,
                    (width - reserved).max(1.),
                    TextStyle::Strong,
                )?
            },
            description: wrapped(
                &control.description,
                12. + level,
                width - if image_combo { 32. } else { reserved },
            )?,
            value,
            items: items
                .iter()
                .map(|s| {
                    let text = layout(
                        s,
                        14. + level,
                        if matches!(control.kind, Kind::Combo(_)) {
                            32767.
                        } else {
                            item_width
                        },
                        TextStyle::Name,
                    )?;
                    text.set_width(item_width)?;
                    Ok(text)
                })
                .collect::<windows::core::Result<_>>()?,
        })
    }
    pub fn draw(&self, f: &Frame<'_>, c: &Control, r: [f32; 4], p: &Palette, v: Visual) {
        self.draw_row(
            f,
            c,
            r,
            p,
            v,
            RowStyle::default(),
            [f32::NEG_INFINITY, f32::INFINITY],
        );
    }
    #[allow(clippy::too_many_arguments)]
    pub fn draw_row(
        &self,
        f: &Frame<'_>,
        c: &Control,
        r: [f32; 4],
        p: &Palette,
        v: Visual,
        row: RowStyle,
        clip: [f32; 2],
    ) {
        if matches!(c.kind, Kind::Info { closed: true, .. }) {
            return;
        }
        let opacity = p.disabled_opacity(c.enabled, 0.3);
        let color = |c: PaintColor| PaintColor::rgba(c.rgb, (c.alpha as f32 * opacity) as u8);
        let ink = |paint: PaintColor| color(p.disabled_ink(paint, c.enabled));
        let [l, top, right, bottom] = r;
        let inline = matches!(c.kind, Kind::Button(_))
            && (c.id.starts_with("dl.name.") || c.id.starts_with("dl.path."));
        if inline && (v.hover || v.pressed) {
            f.rounded_fill([l + 8., top + 6., right - 8., bottom - 6.], 4., p.bg_hover);
        }
        let image_combo = matches!(&c.kind, Kind::Combo(c) if c.row_height > Combo::ROW_HEIGHT);
        let cy = if c.stacked_action(right - l) {
            bottom - 30.
        } else if image_combo {
            top + 38.
        } else {
            (top + bottom) * 0.5
        };
        if row.card {
            f.rounded_fill(r, crate::theme::metrics::CARD_RADIUS, color(p.card));
            f.rounded_outline(
                r,
                crate::theme::metrics::CARD_RADIUS,
                1.,
                ink(p.border_subtle),
            );
        }
        let (mut label, description_y) =
            c.card_text_positions(r, self.name.bounds(), self.description.bounds());
        if let Some(icon) = &self.icon {
            f.text_layout(
                icon,
                nav_text_rect([l + 16., top, l + 44., bottom], icon.bounds()),
                p.disabled_ink(p.text_primary, c.enabled).rgb,
                opacity,
            );
        }
        if c.id.starts_with("appearance.tags.name.") {
            label[0] += 20.;
        }
        let foreground = if matches!(c.kind, Kind::Hyperlink) {
            p.settings_link_text(v.hover, v.pressed)
        } else {
            p.text_primary
        };
        if row.label {
            f.text_layout(
                &self.name,
                label,
                p.disabled_ink(foreground, c.enabled).rgb,
                opacity,
            );
            if let Some(badge) = &self.badge {
                let x = label[0] + self.name.width() + 12.;
                let br = [
                    x,
                    label[1],
                    (x + badge.width() + 12.).min(right - 16.),
                    label[1] + 24.,
                ];
                f.rounded_fill(br, 4., p.bg_selected);
                f.text_layout(
                    badge,
                    [x + 6., label[1], br[2], br[3]],
                    p.disabled_ink(p.text_primary, c.enabled).rgb,
                    opacity,
                );
            }
        }
        let reason = !c.enabled && !c.description.is_empty();
        if row.description {
            f.text_layout(
                &self.description,
                if image_combo {
                    [l + 16., description_y, right - 16., bottom - 8.]
                } else if row.label {
                    [
                        l + 16. + c.glyph_indent(),
                        description_y,
                        right - 16.,
                        bottom,
                    ]
                } else {
                    nav_text_rect(
                        [l + 16., top, right - 16., bottom],
                        self.description.bounds(),
                    )
                },
                if p.is_high_contrast && !c.enabled {
                    p.text_disabled.rgb
                } else if reason {
                    p.settings_reason_text().rgb
                } else {
                    p.text_secondary.rgb
                },
                if reason { 1. } else { opacity },
            );
        }
        let control = [right - 66., cy - 11., right - 24., cy + 11.];
        match &c.kind {
            Kind::Toggle(on) => {
                let style = toggle_paint(*p, *on, c.enabled, v);
                if let Some(bg) = style.fill {
                    f.rounded_fill(control, 11., color(bg));
                }
                f.rounded_outline(control, 11., 1., color(style.border));
                let x = if *on {
                    control[2] - 18.
                } else {
                    control[0] + 4.
                };
                f.rounded_fill([x, cy - 7., x + 14., cy + 7.], 7., color(style.thumb));
            }
            Kind::Combo(_) | Kind::TextBox(_) => {
                let box_r = control_box_rect(c, r);
                f.rounded_fill(
                    box_r,
                    crate::theme::metrics::CONTROL_RADIUS,
                    color(p.bg_layer2),
                );
                let edit_focused = matches!(c.kind, Kind::TextBox(_)) && v.focused;
                let invalid = matches!(&c.kind, Kind::TextBox(text) if text.invalid);
                let border = edit_border(p, edit_focused, invalid);
                f.rounded_outline(
                    box_r,
                    crate::theme::metrics::CONTROL_RADIUS,
                    if edit_focused || invalid {
                        p.focus_stroke_width
                    } else {
                        1.
                    },
                    ink(border),
                );
                if let Kind::Combo(combo) = &c.kind {
                    if let Some(Some(image)) = combo.previews.get(combo.selected) {
                        f.bitmap(
                            [box_r[0] + 6., cy - 20., box_r[0] + 46., cy + 20.],
                            image.size[0],
                            image.size[1],
                            image.stride,
                            &image.pixels,
                            1.,
                        );
                    }
                    f.text_layout(
                        &self.value,
                        nav_text_rect(combo_text_rect(combo, box_r, true), self.value.bounds()),
                        p.disabled_ink(p.text_primary, c.enabled).rgb,
                        opacity,
                    );
                    f.line(
                        [right - 33., cy - 2.],
                        [right - 28., cy + 3.],
                        ink(p.text_secondary),
                    );
                    f.line(
                        [right - 28., cy + 3.],
                        [right - 23., cy - 2.],
                        ink(p.text_secondary),
                    );
                }
            }
            Kind::Slider(s) => {
                let t = p.controls();
                let x = right - 220.;
                let end = right - 65.;
                let thumb =
                    x + ((s.value - s.min) / (s.max - s.min).max(f64::EPSILON)) as f32 * (end - x);
                f.rounded_fill([x, cy - 2., end, cy + 2.], 2., ink(t.slider_track));
                f.rounded_fill([x, cy - 2., thumb, cy + 2.], 2., ink(t.slider_fill));
                f.rounded_fill(
                    [thumb - 7., cy - 7., thumb + 7., cy + 7.],
                    7.,
                    ink(t.slider_thumb),
                );
                f.text_layout(
                    &self.value,
                    [end + 10., cy - 16., right, cy + 16.],
                    p.disabled_ink(p.text_primary, c.enabled).rgb,
                    opacity,
                );
            }
            Kind::Radio(radio) => {
                let t = p.controls();
                for (i, text) in self.items.iter().enumerate() {
                    let Some(card) = visible_card(radio, i, r, clip) else {
                        continue;
                    };
                    let x = card[0];
                    let selected = i == radio.selected;
                    f.rounded_fill(
                        card,
                        crate::theme::metrics::CARD_RADIUS,
                        color(if selected { p.bg_selected } else { p.bg_layer2 }),
                    );
                    f.rounded_outline(
                        card,
                        crate::theme::metrics::CARD_RADIUS,
                        1.,
                        ink(if selected { t.radio } else { p.border_subtle }),
                    );
                    let circle = [x + 8., card[1] + 8., x + 28., card[1] + 28.];
                    let radio_color = if v.pressed {
                        t.radio_pressed
                    } else if v.hover {
                        t.radio_hover
                    } else {
                        t.radio
                    };
                    if selected {
                        f.rounded_fill(circle, 10., ink(radio_color));
                        f.rounded_fill(
                            [x + 14., card[1] + 14., x + 22., card[1] + 22.],
                            4.,
                            ink(t.toggle_knob),
                        );
                    } else {
                        f.rounded_outline(circle, 10., 1., ink(p.border_control));
                    }
                    f.text_layout(
                        text,
                        [x + 34., card[1] + 3., card[2] - 6., card[3]],
                        p.disabled_ink(p.text_primary, c.enabled).rgb,
                        opacity,
                    );
                    let preview_rect = [x + 8., card[1] + 36., card[2] - 8., card[3] - 6.];
                    if let Some(preview) = radio.theme_previews.get(i) {
                        let draw = |r: [f32; 4], colors: [PaintColor; 4]| {
                            f.fill(r, colors[0]);
                            f.fill([r[0] + 4., r[1] + 6., r[2] - 4., r[3] - 4.], colors[1]);
                            f.fill([r[0] + 8., r[1] + 12., r[2] - 16., r[1] + 15.], colors[2]);
                            f.fill([r[0] + 8., r[1] + 22., r[2] - 8., r[1] + 27.], colors[3]);
                        };
                        if let Some(other) = preview.right {
                            let mid = (preview_rect[0] + preview_rect[2]) * 0.5;
                            draw(
                                [preview_rect[0], preview_rect[1], mid, preview_rect[3]],
                                preview.left,
                            );
                            draw(
                                [mid, preview_rect[1], preview_rect[2], preview_rect[3]],
                                other,
                            );
                        } else {
                            draw(preview_rect, preview.left);
                        }
                    } else {
                        f.rounded_fill(
                            preview_rect,
                            4.,
                            color(radio.previews.get(i).copied().unwrap_or(p.chrome)),
                        );
                    }
                }
            }
            Kind::Button(style) if !inline => {
                let style = button_paint(*p, *style, c.enabled, v);
                let width = button_width(self.value.width(), right - l - 32.);
                let button = if c.glyph.is_some() {
                    control_box_rect(c, r)
                } else {
                    [right - 16. - width, cy - 18., right - 16., cy + 18.]
                };
                f.rounded_fill(
                    button,
                    crate::theme::metrics::CONTROL_RADIUS,
                    color(style.fill),
                );
                f.rounded_outline(
                    button,
                    crate::theme::metrics::CONTROL_RADIUS,
                    1.,
                    color(style.border),
                );
                f.text_layout(
                    &self.value,
                    nav_text_rect(
                        [button[0] + 12., button[1], button[2] - 12., button[3]],
                        self.value.bounds(),
                    ),
                    style.foreground.rgb,
                    style.opacity,
                );
            }
            Kind::Hyperlink => f.line(
                [l + 16., label[1] + self.name.bounds()[3] + 1.],
                [
                    l + 16. + self.name.width(),
                    label[1] + self.name.bounds()[3] + 1.,
                ],
                ink(foreground),
            ),
            Kind::Info {
                warning, closable, ..
            } => {
                f.rounded_fill(
                    [l + 2., top + 10., l + 5., bottom - 10.],
                    1.,
                    color(if *warning { p.danger_toast } else { p.accent }),
                );
                if *closable {
                    f.line(
                        [right - 32., cy - 5.],
                        [right - 22., cy + 5.],
                        ink(p.text_secondary),
                    );
                    f.line(
                        [right - 32., cy + 5.],
                        [right - 22., cy - 5.],
                        ink(p.text_secondary),
                    );
                }
            }
            Kind::Swatch(swatch) => f.rounded_fill(control, 4., color(*swatch)),
            _ => {}
        }
        if v.focused
            && c.enabled
            && !matches!(c.kind, Kind::TextBox(_) | Kind::ColorBox(_) | Kind::Hue(_))
        {
            let focus = if inline {
                [l + 8., top + 6., right - 8., bottom - 6.]
            } else if !row.card && matches!(c.kind, Kind::Button(_)) {
                let width = button_width(self.value.width(), right - l - 32.);
                [right - 18. - width, cy - 20., right - 14., cy + 20.]
            } else {
                [l + 2., top + 2., right - 2., bottom - 2.]
            };
            f.rounded_outline(focus, 8., p.focus_stroke_width, color(p.focus_visual));
        }
    }
    pub fn popup(&self, f: &Frame<'_>, c: &Combo, anchor: [f32; 4], client: [f32; 2], p: &Palette) {
        if !c.open {
            return;
        }
        let r = c.popup(anchor, client);
        f.rounded_fill(r, crate::theme::metrics::POPUP_RADIUS, p.flyout_background);
        f.rounded_outline(r, crate::theme::metrics::POPUP_RADIUS, 1., p.border_control);
        f.clip(r);
        for (i, text) in self.items.iter().enumerate().skip(c.first_visible()) {
            let top = r[1] + i as f32 * c.row_height - c.scroll.offset;
            if top >= r[3] {
                break;
            }
            let row = [r[0], top, r[2], top + c.row_height];
            let (bg, fg) = nav_colors(*p, i == c.highlight, false);
            f.rounded_fill(
                crate::pane::selection::row_rect(row),
                crate::theme::metrics::ROW_RADIUS,
                bg,
            );
            if let Some(Some(image)) = c.previews.get(i) {
                f.bitmap(
                    [r[0] + 6., top + 8., r[0] + 46., top + 48.],
                    image.size[0],
                    image.size[1],
                    image.stride,
                    &image.pixels,
                    1.,
                );
            }
            f.text_layout(
                text,
                nav_text_rect(combo_text_rect(c, row, false), text.bounds()),
                fg,
                1.,
            );
        }
        if c.scroll.max > 0. {
            let height = r[3] - r[1];
            let thumb = height * height / (c.items.len() as f32 * c.row_height);
            let top = r[1] + (height - thumb) * c.scroll.offset / c.scroll.max;
            f.rounded_fill(
                [r[2] - 5., top, r[2] - 2., top + thumb],
                1.5,
                p.scrollbar_thumb,
            );
        }
        f.unclip();
    }
}
