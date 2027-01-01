use super::*;
fn draw_text(
    frame: &Frame<'_>,
    layout: &TextLayout,
    owner: [f32; 4],
    color: PaintColor,
    alpha: f32,
    center: bool,
) {
    frame.clip(owner);
    frame.text_layout(
        layout,
        geometry::text_rect(owner, layout.bounds(), center),
        color,
        alpha,
    );
    frame.unclip();
}

impl View {
    pub fn draw(
        &self,
        frame: &Frame<'_>,
        p: Palette,
        hover: Option<usize>,
        pressed: Option<usize>,
        focus: Option<usize>,
        _level: f32,
    ) {
        for c in &self.categories {
            let r = self.translated(c.rect, false);
            if r[3] < self.frame[1] || r[1] > self.frame[3] {
                continue;
            }
            frame.rounded_fill(r, 6., p.card);
            if let Some(text) = &c.text {
                draw_text(
                    frame,
                    text,
                    [r[0] + 40., r[1], r[2] - 28., r[3]],
                    p.text_primary,
                    1.,
                    false,
                );
            }
            if let Some(icon) = &c.icon {
                draw_text(
                    frame,
                    icon,
                    [r[0] + 8., r[1], r[0] + 32., r[3]],
                    p.text_secondary,
                    1.,
                    true,
                );
            }
            let center = [r[2] - 18., (r[1] + r[3]) * 0.5];
            let angle = c.collapse.angle.to_radians();
            let rotate = |x: f32, y: f32| {
                [
                    center[0] + x * angle.cos() - y * angle.sin(),
                    center[1] + x * angle.sin() + y * angle.cos(),
                ]
            };
            frame.line(rotate(-4., -2.), rotate(0., 2.), p.text_secondary);
            frame.line(rotate(0., 2.), rotate(4., -2.), p.text_secondary);
        }
        for (i, row) in self.rows.iter().enumerate() {
            let c = &self.categories[row.category];
            if row.rect[1] >= c.bottom {
                continue;
            }
            let r = self.translated(row.rect, false);
            let clip = self.translated(c.clip(row.rect), false);
            if clip[3] <= self.frame[1] || r[1] >= self.frame[3] {
                continue;
            }
            if clip != r {
                frame.clip(clip);
            }
            let a = c.collapse.opacity;
            if i % 2 == 1 {
                frame.rounded_fill(r, 4., opacity(p.bg_layer2, a));
            }
            if row.modified {
                let cy = (row.main_rect[1] + row.main_rect[3]) * 0.5 + r[1] - row.rect[1];
                frame.rounded_fill(
                    [r[0] + 6., cy - 3., r[0] + 12., cy + 3.],
                    3.,
                    opacity(p.accent, a),
                );
            }
            if let Some(t) = &row.name_text {
                let main = self.translated(row.main_rect, false);
                draw_text(
                    frame,
                    t,
                    [
                        main[0] + 20.,
                        main[1],
                        main[0] + layout::name_width(row.rect[2]) - 12.,
                        main[3],
                    ],
                    if row.data.enabled {
                        p.text_primary
                    } else {
                        p.text_disabled
                    },
                    a,
                    false,
                );
            }
            if self.editor.target != Some(row.entry.id) {
                if row.keys.is_empty() {
                    if let Some(t) = row.key_text.first() {
                        let main = self.translated(row.main_rect, false);
                        draw_text(
                            frame,
                            t,
                            [
                                main[0] + layout::name_width(row.rect[2]),
                                main[1],
                                main[2] - 108.,
                                main[3],
                            ],
                            p.text_tertiary,
                            a,
                            false,
                        );
                    }
                } else {
                    for (rect, label) in row.badges.iter().zip(&row.key_text) {
                        let r = self.translated(*rect, false);
                        frame.rounded_fill(r, 4., opacity(self.tokens.badge, a));
                        frame.rounded_outline(r, 4., 1., opacity(p.border_control, a));
                        let owner = geometry::badge_parts(r).0;
                        draw_text(frame, label, owner, self.tokens.key_text, a, false);
                    }
                }
            }
            if let Some(t) = &row.notice_text {
                let notice = self.translated(row.notice_rect, false);
                let warning = self.editor.target == Some(row.entry.id)
                    && self.editor.conflict != Conflict::None;
                let fg = if warning {
                    self.tokens.warning_text
                } else {
                    self.tokens.notice_text
                };
                frame.rounded_fill(notice, 4., opacity(self.tokens.notice, a));
                draw_text(
                    frame,
                    t,
                    self.translated(row.notice_text_rect, false),
                    fg,
                    a,
                    false,
                );
            }
            if clip != r {
                frame.unclip();
            }
        }
        if self.editor.prompt.is_some() {
            frame.fill(self.frame, p.scrim_modal);
            let r = self.translated(self.prompt_rect, true);
            frame.rounded_fill(r, 8., p.dialog_background);
            frame.rounded_outline(r, 8., 1., p.border_control);
            if let Some(t) = &self.prompt_text {
                let height = t.bounds()[3] - t.bounds()[1];
                draw_text(
                    frame,
                    t,
                    [r[0] + 12., r[1] + 12., r[2] - 12., r[1] + 12. + height],
                    p.text_primary,
                    1.,
                    false,
                );
            }
        }
        for (i, b) in self.buttons.iter().enumerate().filter(|(_, b)| b.visible) {
            let r = self.translated(b.rect, self.editor.prompt.is_some());
            if r[3] < self.frame[1] || r[1] > self.frame[3] {
                continue;
            }
            let clip = self.button_rect(b);
            if clip != b.rect {
                frame.clip(self.translated(clip, false));
            }
            let a = if matches!(b.action, Action::Category(_)) {
                1.
            } else {
                b.category
                    .map_or(1., |c| self.categories[c].collapse.opacity)
            };
            let v = Visual {
                hover: hover == Some(i),
                pressed: pressed == Some(i),
                focused: focus == Some(i),
            };
            if !matches!(b.action, Action::Category(_)) {
                let style = if matches!(b.action, Action::Save) {
                    ButtonStyle::Accent
                } else {
                    ButtonStyle::Normal
                };
                let paint = controls::button_paint(p, style, b.control.enabled, v);
                let alpha = if p.is_high_contrast {
                    1.
                } else {
                    paint.opacity * a
                };
                frame.rounded_fill(r, 4., opacity(paint.fill, alpha));
                frame.rounded_outline(r, 4., 1., opacity(paint.border, alpha));
                if matches!(b.action, Action::Remove(..)) {
                    let center = [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5];
                    for direction in [-1., 1.] {
                        frame.line_alpha(
                            [center[0] - 3., center[1] - 3. * direction],
                            [center[0] + 3., center[1] + 3. * direction],
                            if p.is_high_contrast {
                                paint.foreground.rgb
                            } else {
                                p.text_secondary.rgb
                            },
                            1.5,
                            alpha,
                        );
                    }
                }
                if let Some(t) = &b.text {
                    let pad = if matches!(b.action, Action::Reset(_)) {
                        2.
                    } else {
                        4.
                    };
                    draw_text(
                        frame,
                        t,
                        [r[0] + pad, r[1], r[2] - pad, r[3]],
                        paint.foreground,
                        alpha,
                        true,
                    );
                }
            }
            if v.focused {
                frame.rounded_outline(r, 4., p.focus_stroke_width, p.focus_visual);
            }
            if clip != b.rect {
                frame.unclip();
            }
        }
        if let Some(t) = &self.status_text {
            let r = self.translated(
                self.status_rect(
                    self.frame[2] - self.frame[0],
                    self.cache.map_or(0., |c| f32::from_bits(c.4)),
                ),
                false,
            );
            draw_text(frame, t, r, p.text_secondary, 1., false);
        }
    }
}
