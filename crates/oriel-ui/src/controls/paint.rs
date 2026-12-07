use super::*;
use crate::theme::{PaintColor, Palette};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};

/// Prepared only on value/layout/font/language changes, never in steady paint.
pub struct ControlText {
    pub width: f32,
    pub name: TextLayout,
    pub description: TextLayout,
    pub value: TextLayout,
    pub items: Vec<TextLayout>,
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
pub fn button_paint(p: Palette, style: ButtonStyle, enabled: bool, v: Visual) -> ButtonPaint {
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
            if pressed {
                t.accent_button_pressed
            } else if hover {
                t.accent_button_hover
            } else {
                t.accent_button
            }
        }
        ButtonStyle::Danger => p.danger_toast,
    };
    ButtonPaint {
        fill,
        border: if matches!(style, ButtonStyle::Normal) {
            p.border_control
        } else {
            PaintColor::TRANSPARENT
        },
        foreground: if matches!(style, ButtonStyle::Accent) {
            t.accent_button_text
        } else {
            p.text_primary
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
pub fn edit_box_rect(card: [f32; 4]) -> [f32; 4] {
    let cy = (card[1] + card[3]) * 0.5;
    [card[2] - 250., cy - 17., card[2] - 16., cy + 17.]
}
pub fn edit_content_rect(outer: [f32; 4], line_height: f32) -> [f32; 4] {
    let height = line_height.min((outer[3] - outer[1] - 4.).max(1.));
    let y = (outer[1] + outer[3] - height) * 0.5;
    [outer[0] + 8., y, outer[2] - 8., y + height]
}
impl ControlText {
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
        let items = match &control.kind {
            Kind::Combo(c) => &c.items[..],
            Kind::Radio(r) => &r.items[..],
            _ => &[],
        };
        let reserved = if matches!(
            control.kind,
            Kind::Combo(_) | Kind::TextBox(_) | Kind::Slider(_) | Kind::Button(_)
        ) {
            280.
        } else {
            110.
        };
        Ok(Self {
            width,
            name: layout(
                control.row_label.as_deref().unwrap_or(&control.name),
                14. + level,
                (width - reserved).max(1.),
                TextStyle::Strong,
            )?,
            description: layout(
                &control.description,
                12. + level,
                (width - reserved).max(1.),
                TextStyle::Secondary,
            )?,
            value: if matches!(control.kind, Kind::Button(_)) {
                layout(&control.name, 14. + level, 234., TextStyle::Strong)?
            } else {
                layout(&control.data().value, 14. + level, 220., TextStyle::Name)?
            },
            items: items
                .iter()
                .map(|s| layout(s, 14. + level, 220., TextStyle::Name))
                .collect::<windows::core::Result<_>>()?,
        })
    }
    pub fn draw(&self, f: &Frame<'_>, c: &Control, r: [f32; 4], p: &Palette, v: Visual) {
        self.draw_row(f, c, r, p, v, RowStyle::default());
    }
    pub fn draw_row(
        &self,
        f: &Frame<'_>,
        c: &Control,
        r: [f32; 4],
        p: &Palette,
        v: Visual,
        row: RowStyle,
    ) {
        if matches!(c.kind, Kind::Info { closed: true, .. }) {
            return;
        }
        let opacity = if c.enabled { 1. } else { 0.3 };
        let color = |c: PaintColor| PaintColor::rgba(c.rgb, (c.alpha as f32 * opacity) as u8);
        let t = p.controls();
        let [l, top, right, bottom] = r;
        let cy = (top + bottom) * 0.5;
        if row.card {
            f.rounded_fill(r, 10., color(p.card));
            f.rounded_outline(r, 10., 1., color(p.border_subtle));
        }
        let header = if matches!(c.kind, Kind::Radio(_)) {
            [l, top, right, top + 64.]
        } else {
            r
        };
        let label = card_label_rect(header, self.name.bounds(), !c.description.is_empty());
        let foreground = if matches!(c.kind, Kind::Hyperlink) {
            p.settings_link_text(v.hover, v.pressed)
        } else {
            p.text_primary
        };
        if row.label {
            f.text_layout(&self.name, label, foreground.rgb, opacity);
        }
        let description_y = label[1] + self.name.bounds()[3] + 4. - self.description.bounds()[1];
        if row.description {
            f.text_layout(
                &self.description,
                if row.label {
                    [l + 16., description_y, right - 16., bottom]
                } else {
                    nav_text_rect(
                        [l + 16., top, right - 16., bottom],
                        self.description.bounds(),
                    )
                },
                p.text_secondary.rgb,
                opacity,
            );
        }
        let control = [right - 66., cy - 11., right - 24., cy + 11.];
        match &c.kind {
            Kind::Toggle(on) => {
                let bg = if *on {
                    if v.pressed {
                        t.toggle_on_pressed
                    } else if v.hover {
                        t.toggle_on_hover
                    } else {
                        t.toggle_on
                    }
                } else {
                    t.toggle_off
                };
                f.rounded_fill(control, 11., color(bg));
                f.rounded_outline(control, 11., 1., color(p.border_control));
                let x = if *on {
                    control[2] - 18.
                } else {
                    control[0] + 4.
                };
                f.rounded_fill(
                    [x, cy - 7., x + 14., cy + 7.],
                    7.,
                    color(if *on { t.toggle_knob } else { p.text_secondary }),
                );
            }
            Kind::Combo(_) | Kind::TextBox(_) => {
                let box_r = edit_box_rect(r);
                f.rounded_fill(box_r, 6., color(p.bg_layer2));
                let edit_focused = matches!(c.kind, Kind::TextBox(_)) && v.focused;
                let border = if edit_focused {
                    if p.is_high_contrast {
                        p.focus_visual
                    } else {
                        p.textbox_focus_border
                    }
                } else {
                    p.border_control
                };
                f.rounded_outline(
                    box_r,
                    6.,
                    if edit_focused {
                        p.focus_stroke_width
                    } else {
                        1.
                    },
                    color(border),
                );
                if matches!(c.kind, Kind::Combo(_)) {
                    f.text_layout(
                        &self.value,
                        nav_text_rect(
                            [box_r[0] + 10., box_r[1], box_r[2] - 20., box_r[3]],
                            self.value.bounds(),
                        ),
                        p.text_primary.rgb,
                        opacity,
                    );
                    f.line(
                        [right - 33., cy - 2.],
                        [right - 28., cy + 3.],
                        color(p.text_secondary),
                    );
                    f.line(
                        [right - 28., cy + 3.],
                        [right - 23., cy - 2.],
                        color(p.text_secondary),
                    );
                }
            }
            Kind::Slider(s) => {
                let x = right - 220.;
                let end = right - 65.;
                let thumb =
                    x + ((s.value - s.min) / (s.max - s.min).max(f64::EPSILON)) as f32 * (end - x);
                f.rounded_fill([x, cy - 2., end, cy + 2.], 2., color(t.slider_track));
                f.rounded_fill([x, cy - 2., thumb, cy + 2.], 2., color(t.slider_fill));
                f.rounded_fill(
                    [thumb - 7., cy - 7., thumb + 7., cy + 7.],
                    7.,
                    color(t.slider_thumb),
                );
                f.text_layout(
                    &self.value,
                    [end + 10., cy - 16., right, cy + 16.],
                    p.text_primary.rgb,
                    opacity,
                );
            }
            Kind::Radio(radio) => {
                for (i, text) in self.items.iter().enumerate() {
                    let card = Radio::card_rect(i, r);
                    let x = card[0];
                    let selected = i == radio.selected;
                    f.rounded_fill(
                        card,
                        8.,
                        color(if selected { p.bg_selected } else { p.bg_layer2 }),
                    );
                    f.rounded_outline(
                        card,
                        8.,
                        1.,
                        color(if selected { t.radio } else { p.border_subtle }),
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
                        f.rounded_fill(circle, 10., color(radio_color));
                        f.rounded_fill(
                            [x + 14., card[1] + 14., x + 22., card[1] + 22.],
                            4.,
                            color(t.toggle_knob),
                        );
                    } else {
                        f.rounded_outline(circle, 10., 1., color(p.border_control));
                    }
                    f.text_layout(
                        text,
                        [x + 34., card[1] + 3., card[2] - 6., card[3]],
                        p.text_primary.rgb,
                        opacity,
                    );
                    f.rounded_fill(
                        [x + 8., card[1] + 36., card[2] - 8., card[3] - 6.],
                        4.,
                        color(radio.previews.get(i).copied().unwrap_or(p.chrome)),
                    );
                }
            }
            Kind::Button(style) => {
                let style = button_paint(*p, *style, c.enabled, v);
                let width = (self.value.width() + 24.)
                    .min(234.)
                    .min((right - l - 32.).max(1.));
                let button = [right - 16. - width, cy - 18., right - 16., cy + 18.];
                f.rounded_fill(button, 6., color(style.fill));
                f.rounded_outline(button, 6., 1., color(style.border));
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
                color(foreground),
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
                        color(p.text_secondary),
                    );
                    f.line(
                        [right - 32., cy + 5.],
                        [right - 22., cy - 5.],
                        color(p.text_secondary),
                    );
                }
            }
            Kind::Swatch(swatch) => f.rounded_fill(control, 4., color(*swatch)),
            _ => {}
        }
        if v.focused && c.enabled && !matches!(c.kind, Kind::TextBox(_)) {
            let focus = if !row.card && matches!(c.kind, Kind::Button(_)) {
                let width = (self.value.width() + 24.)
                    .min(234.)
                    .min((right - l - 32.).max(1.));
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
        f.rounded_fill(r, 6., p.flyout_background);
        f.rounded_outline(r, 6., 1., p.border_control);
        f.clip(r);
        for (i, text) in self.items.iter().enumerate().skip(c.first_visible()) {
            let top = r[1] + i as f32 * Combo::ROW_HEIGHT - c.scroll.offset;
            if top >= r[3] {
                break;
            }
            let row = [r[0], top, r[2], top + Combo::ROW_HEIGHT];
            let (bg, fg) = nav_colors(*p, i == c.highlight, false);
            f.fill(row, bg);
            f.text_layout(
                text,
                nav_text_rect(
                    [r[0] + 10., top, r[2] - 10., top + Combo::ROW_HEIGHT],
                    text.bounds(),
                ),
                fg,
                1.,
            );
        }
        if c.scroll.max > 0. {
            let height = r[3] - r[1];
            let thumb = height * height / (c.items.len() as f32 * Combo::ROW_HEIGHT);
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
