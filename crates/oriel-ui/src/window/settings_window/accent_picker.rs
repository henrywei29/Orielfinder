//! Opaque HSV interaction. Timer 48 is the shared one-shot accent frame wake.
use super::*;
use crate::{
    controls::color::{format_hex, parse_hex, Hsv},
    theme::{self, PaintColor, Palette},
};
use oriel_render::{Frame, LinearGradient};

#[derive(Default)]
pub(super) struct Picker {
    saturation: RefCell<LinearGradient>,
    brightness: RefCell<LinearGradient>,
    hue: RefCell<LinearGradient>,
    labels: Option<[TextLayout; 2]>,
}
pub(super) fn initial_hsv(settings: &Settings) -> Hsv {
    Hsv::from_rgb(
        settings
            .string_value("CustomAccentColor")
            .and_then(parse_hex)
            .unwrap_or_else(|| appearance::unoverridden_accent().rgb),
        0.,
    )
}
pub(super) fn box_rect(row: [f32; 4]) -> [f32; 4] {
    [
        row[0] + 16.,
        row[1] + 38.,
        (row[0] + 376.).min(row[2] - 16.),
        row[3] - 16.,
    ]
}
pub(super) fn hue_rect(row: [f32; 4]) -> [f32; 4] {
    [
        row[0] + 16.,
        row[1] + 36.,
        (row[0] + 376.).min(row[2] - 16.),
        row[1] + 54.,
    ]
}
fn marker(r: [f32; 4], hsv: Hsv) -> [f32; 2] {
    let inset = 8_f32
        .min((r[2] - r[0]) * 0.5)
        .min((r[3] - r[1]) * 0.5)
        .max(0.);
    [
        (r[0] + hsv.s as f32 * (r[2] - r[0])).clamp(r[0] + inset, r[2] - inset),
        (r[1] + (1. - hsv.v) as f32 * (r[3] - r[1])).clamp(r[1] + inset, r[3] - inset),
    ]
}
impl Picker {
    pub(super) fn clear_text(&mut self) {
        self.labels = None;
    }
    pub(super) fn prepare(&mut self, engine: &TextEngine, level: f32) -> Result<()> {
        if self.labels.is_none() {
            let label = |key| {
                engine.layout_sized(
                    &language::strings()
                        .t(key)
                        .encode_utf16()
                        .collect::<Vec<_>>(),
                    220.,
                    40. + level,
                    TextStyle::Name,
                    false,
                    Some(12. + level),
                )
            };
            self.labels = Some([
                label(TextKey::Settings_AccentCurrent)?,
                label(TextKey::Settings_AccentCustom)?,
            ]);
        }
        Ok(())
    }
    pub(super) fn draw(
        &self,
        f: &Frame<'_>,
        control: &Control,
        row: [f32; 4],
        p: &Palette,
        settings: &Settings,
        focused: bool,
    ) {
        match control.kind {
            Kind::ColorBox(hsv) => {
                let r = box_rect(row);
                f.clip(r);
                let hue = PaintColor::opaque(Hsv::new(hsv.h, 1., 1.).rgb());
                let _ = f.gradient(
                    &mut self.saturation.borrow_mut(),
                    r,
                    false,
                    &[(0., theme::PICKER_WHITE.into()), (1., hue.into())],
                );
                let _ = f.gradient(
                    &mut self.brightness.borrow_mut(),
                    r,
                    true,
                    &[
                        (0., PaintColor::rgba(theme::PICKER_BLACK.rgb, 0).into()),
                        (1., theme::PICKER_BLACK.into()),
                    ],
                );
                f.rounded_outline(r, 2., 1., p.border_control);
                let xy = marker(r, hsv);
                f.ring(xy, 6., 3., theme::PICKER_BLACK.rgb);
                f.ring(xy, 6., 1.5, theme::PICKER_WHITE.rgb);
                f.unclip();
                if focused {
                    f.rounded_outline(
                        [r[0] - 3., r[1] - 3., r[2] + 3., r[3] + 3.],
                        4.,
                        p.focus_stroke_width,
                        p.focus_visual,
                    );
                }
            }
            Kind::Hue(hsv) => {
                let r = hue_rect(row);
                let stops = std::array::from_fn::<_, 7, _>(|i| {
                    (i as f32 / 6., theme::PICKER_HUES[i].into())
                });
                let _ = f.gradient(&mut self.hue.borrow_mut(), r, false, &stops);
                let x = r[0] + hsv.h as f32 / 360. * (r[2] - r[0]);
                f.rounded_outline(
                    [x - 3., r[1] - 2., x + 3., r[3] + 2.],
                    3.,
                    3.,
                    theme::PICKER_BLACK,
                );
                f.rounded_outline(
                    [x - 3., r[1] - 2., x + 3., r[3] + 2.],
                    3.,
                    1.5,
                    theme::PICKER_WHITE,
                );
                if focused {
                    f.rounded_outline(
                        [r[0] - 3., r[1] - 4., r[2] + 3., r[3] + 4.],
                        4.,
                        p.focus_stroke_width,
                        p.focus_visual,
                    );
                }
            }
            _ if control.id == "appearance.accent.swatches" => {
                if let Some(labels) = &self.labels {
                    let base = appearance::unoverridden_accent();
                    let custom = PaintColor::opaque(initial_hsv(settings).rgb());
                    let y = (row[1] + row[3]) * 0.5;
                    for (i, color) in [base, custom].into_iter().enumerate() {
                        let x = row[0] + 16. + i as f32 * 280.;
                        f.rounded_fill([x, y - 14., x + 28., y + 14.], 4., color);
                        f.rounded_outline([x, y - 14., x + 28., y + 14.], 4., 1., p.border_control);
                        f.text_layout(
                            &labels[i],
                            controls::nav_text_rect(
                                [x + 38., y - 18., x + 258., y + 18.],
                                labels[i].bounds(),
                            ),
                            p.text_primary.rgb,
                            1.,
                        );
                    }
                    let x = row[0] + 274.;
                    f.line([x - 12., y], [x, y], p.text_secondary);
                    f.line([x - 4., y - 4.], [x, y], p.text_secondary);
                    f.line([x - 4., y + 4.], [x, y], p.text_secondary);
                }
            }
            _ => {}
        }
    }
}
impl State {
    pub(super) fn accent_step(&mut self, part: &str, x: f64, y: f64) {
        if !x.is_finite() || !y.is_finite() || self.navigation.page != Page::Appearance {
            return;
        }
        let id = match part {
            "box" => "appearance.accent.box",
            "hue" => "appearance.accent.hue",
            _ => return,
        };
        let Some(index) = self
            .page()
            .controls
            .iter()
            .position(|c| c.id == id && c.visible && c.enabled)
        else {
            return;
        };
        let start = Instant::now();
        let mut hsv = match self.page().controls[index].kind {
            Kind::ColorBox(h) | Kind::Hue(h) => h,
            _ => return,
        };
        if part == "box" {
            hsv.set_box(x, y);
        } else {
            hsv.h = x.clamp(0., 1.) * 360.;
        }
        self.write_picker(index, hsv, start);
    }
    pub(super) fn write_picker(&mut self, index: usize, hsv: Hsv, start: Instant) {
        for c in &mut self.page_mut().controls {
            if let Kind::ColorBox(h) | Kind::Hue(h) = &mut c.kind {
                *h = hsv;
            }
        }
        self.changed(index, start);
        #[cfg(not(feature = "release"))]
        record(
            &self.diag,
            "accent_preview",
            &[
                ("hex", &format_hex(hsv.rgb())),
                (
                    "ms",
                    &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.),
                ),
                ("rebuilds", &appearance::rebuilds_pending().to_string()),
            ],
        );
    }
    pub(super) fn accent_key(&mut self, key: Key, shift: bool) -> bool {
        let Focus::Control(index) = self.focus else {
            return false;
        };
        if !self
            .page()
            .controls
            .get(index)
            .is_some_and(Control::focusable)
        {
            return false;
        }
        let (mut hsv, box_part) = match self.page().controls[index].kind {
            Kind::ColorBox(h) => (h, true),
            Kind::Hue(h) => (h, false),
            _ => return false,
        };
        let step = if shift { 10. } else { 1. };
        if box_part {
            match key {
                Key::Left => hsv.s -= step / 100.,
                Key::Right => hsv.s += step / 100.,
                Key::Up => hsv.v += step / 100.,
                Key::Down => hsv.v -= step / 100.,
                _ => return false,
            }
            hsv.s = hsv.s.clamp(0., 1.);
            hsv.v = hsv.v.clamp(0., 1.);
        } else {
            hsv.h = match key {
                Key::Left | Key::Down => (hsv.h - step).max(0.),
                Key::Right | Key::Up => (hsv.h + step).min(360.),
                Key::Home => 0.,
                Key::End => 360.,
                _ => return false,
            };
        }
        self.write_picker(index, hsv, Instant::now());
        self.keyboard = true;
        true
    }
    pub(super) fn accent_pointer(&mut self, index: usize, point: [f32; 2]) -> bool {
        let box_part = matches!(self.page().controls[index].kind, Kind::ColorBox(_));
        if !box_part && !matches!(self.page().controls[index].kind, Kind::Hue(_)) {
            return false;
        }
        let r = if box_part {
            box_rect(self.card_rect(index))
        } else {
            hue_rect(self.card_rect(index))
        };
        self.accent_step(
            if box_part { "box" } else { "hue" },
            f64::from((point[0] - r[0]) / (r[2] - r[0]).max(1.)),
            f64::from((point[1] - r[1]) / (r[3] - r[1]).max(1.)),
        );
        true
    }
    pub(super) fn seed_accent(&mut self) {
        if self
            .store
            .snapshot()
            .get_string("CustomAccentColor")
            .is_none_or(|s| s.is_empty())
        {
            let _ = self.store.set(
                "CustomAccentColor",
                format_hex(appearance::unoverridden_accent().rgb).into(),
            );
        }
    }
}

#[cfg(test)]
mod geometry_tests {
    use super::*;
    #[test]
    fn sv_marker_stays_a_complete_ring_at_all_edges() {
        let r = box_rect([20., 40., 740., 278.]);
        for s in [0., 0.1, 0.5, 1.] {
            for v in [0., 0.02, 0.5, 1.] {
                let xy = marker(r, Hsv::new(210., s, v));
                assert!(xy[0] - 7.5 >= r[0] && xy[0] + 7.5 <= r[2]);
                assert!(xy[1] - 7.5 >= r[1] && xy[1] + 7.5 <= r[3]);
            }
        }
    }
}
