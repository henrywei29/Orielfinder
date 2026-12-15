//! Shared thumbnail → system-icon drawing, with a cached icon while upload waits.
use oriel_render::Frame;
use oriel_shell::{thumbs::ThumbBitmap, IconBitmap};

pub fn small_icon_dip(metrics: crate::views::Metrics) -> f32 {
    16.0 * metrics.icon_font / 20.0
}
/// System icons may shrink, but never grow beyond their native physical pixels.
pub fn icon_placement(r: [f32; 4], size: [u32; 2], scale: f32) -> [f32; 4] {
    let [w, h] = size.map(|v| v as f32 / scale);
    let factor = ((r[2] - r[0]) / w).min((r[3] - r[1]) / h).min(1.0);
    let (w, h) = (w * factor, h * factor);
    let (x, y) = ((r[0] + r[2] - w) * 0.5, (r[1] + r[3] - h) * 0.5);
    [x, y, x + w, y + h]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Fill,
    Fit,
}

/// Destination and source rectangles for centre crop / aspect-preserving fit.
pub fn placement(r: [f32; 4], size: [u32; 2], fit: Fit) -> ([f32; 4], Option<[f32; 4]>) {
    let [w, h] = size.map(|n| n.max(1) as f32);
    let dw = (r[2] - r[0]).max(1.0);
    let dh = (r[3] - r[1]).max(1.0);
    if fit == Fit::Fill {
        let scale = (dw / w).max(dh / h);
        let (sw, sh) = (dw / scale, dh / scale);
        (
            r,
            Some([
                (w - sw) * 0.5,
                (h - sh) * 0.5,
                (w + sw) * 0.5,
                (h + sh) * 0.5,
            ]),
        )
    } else {
        let scale = (dw / w).min(dh / h);
        let (x, y) = (
            (r[0] + r[2] - w * scale) * 0.5,
            (r[1] + r[3] - h * scale) * 0.5,
        );
        ([x, y, x + w * scale, y + h * scale], None)
    }
}
pub fn draw_thumb_or_icon(
    frame: &Frame<'_>,
    r: [f32; 4],
    fit: Fit,
    thumb: Option<&ThumbBitmap>,
    icon: Option<&IconBitmap>,
    generic: Option<&IconBitmap>,
    opacity: f32,
) -> bool {
    if let Some(t) = thumb {
        let (dest, src) = placement(r, [t.width, t.height], fit);
        if frame.bitmap_region(dest, [t.width, t.height, t.stride], &t.pixels, opacity, src) {
            return true;
        }
    }
    if let Some(i) = icon {
        let dest = icon_placement(r, [i.width, i.height], frame.dpi_scale());
        if frame.bitmap(dest, i.width, i.height, i.stride, &i.pixels, opacity) {
            return true;
        }
    }
    if let Some(i) = generic {
        let dest = icon_placement(r, [i.width, i.height], frame.dpi_scale());
        return frame.bitmap(dest, i.width, i.height, i.stride, &i.pixels, opacity);
    }
    false
}

fn draw_in_order(
    preferred: impl FnOnce() -> bool,
    pack: impl FnOnce() -> bool,
    shell: impl FnOnce() -> bool,
) -> bool {
    preferred() || pack() || shell()
}
/// A thumbnail or per-file/custom folder bitmap always wins over a pack glyph.
pub(crate) fn draw_entry_icon(
    frame: &Frame<'_>,
    rect: [f32; 4],
    fit: Fit,
    model: &crate::pane::model::FolderModel,
    id: u32,
    style: (bool, u32, f32),
) {
    let Some(entry) = model.entry(id) else {
        return;
    };
    let (open, ink, opacity) = style;
    let thumb = model.thumbs.bitmap(id);
    let custom = model.icons.per_file_icon(id);
    draw_in_order(
        || draw_thumb_or_icon(frame, rect, fit, thumb, custom, None, opacity),
        || {
            crate::window::appearance_assets::file_icon(
                frame,
                entry.extension(),
                entry.is_dir(),
                open,
                rect,
                ink,
                opacity,
            )
        },
        || {
            draw_thumb_or_icon(
                frame,
                rect,
                fit,
                None,
                model.icons.icon(id, entry),
                model.icons.generic_icon(entry.is_dir()),
                opacity,
            )
        },
    );
}
/// 9 DIP at small sizes; up to 18 DIP for large icon cells. The +2 DIP
/// overhang is Miller's (0,0,-2,-2) margin from spec 10 §5.3.
pub(crate) fn badge_rect(icon: [f32; 4]) -> [f32; 4] {
    let size = 9. * ((icon[2] - icon[0]) / 32.).sqrt().clamp(1., 2.);
    [
        icon[2] + 2. - size,
        icon[3] + 2. - size,
        icon[2] + 2.,
        icon[3] + 2.,
    ]
}
pub fn draw_badges(
    frame: &Frame<'_>,
    _cell: [f32; 4],
    icon: [f32; 4],
    state: Option<oriel_fs::cloud::CloudState>,
    git: Option<oriel_fs::git::State>,
    opacity: f32,
) {
    if let Some(state) = state {
        draw_cloud(frame, badge_rect(icon), state, true, opacity);
    }
    crate::window::git::draw_badge(frame, icon, git, opacity);
}
/// Vector glyphs avoid per-row text shaping, allocation and new font imports.
/// Details uses a 12 DIP coloured glyph; overlays have a circular background.
pub(crate) fn draw_cloud(
    frame: &Frame<'_>,
    r: [f32; 4],
    state: oriel_fs::cloud::CloudState,
    overlay: bool,
    opacity: f32,
) {
    use oriel_fs::cloud::CloudState::*;
    let size = r[2] - r[0];
    let rect = |a: [f32; 4]| {
        [
            r[0] + size * a[0],
            r[1] + size * a[1],
            r[0] + size * a[2],
            r[1] + size * a[3],
        ]
    };
    let fill = |a, radius, color| frame.rounded_fill_alpha(rect(a), size * radius, color, opacity);
    let p = crate::theme::palette();
    let green = if p.is_high_contrast {
        p.accent.rgb
    } else {
        crate::theme::badges::CLOUD_GREEN
    };
    let blue = if p.is_high_contrast {
        p.accent.rgb
    } else {
        crate::theme::badges::CLOUD_BLUE
    };
    let color = if state == CloudOnly { blue } else { green };
    if overlay || state != CloudOnly {
        if state == Synced {
            frame.rounded_fill_alpha(r, size / 2., crate::theme::palette().content.rgb, opacity);
            frame.rounded_outline_alpha(r, size / 2., 1., green, opacity);
        } else {
            frame.rounded_fill_alpha(r, size / 2., color, opacity);
        }
    }
    let glyph = if state == Synced || !overlay && state == CloudOnly {
        color
    } else {
        if p.is_high_contrast {
            p.selected_text.rgb
        } else {
            crate::theme::badges::WHITE
        }
    };
    if state == CloudOnly {
        fill([0.2, 0.45, 0.8, 0.69], 0.12, glyph);
        fill([0.34, 0.27, 0.65, 0.59], 0.155, glyph);
        fill([0.53, 0.38, 0.77, 0.64], 0.12, glyph);
    } else {
        // Two check strokes, with no per-row text layouts.
        let point = |x, y| [r[0] + size * x, r[1] + size * y];
        frame.line(point(0.24, 0.50), point(0.43, 0.68), glyph);
        frame.line(point(0.43, 0.68), point(0.77, 0.32), glyph);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exhausted_upload_budget_falls_through_to_a_resident_icon() {
        use windows::{
            core::w,
            Win32::{Foundation::*, UI::WindowsAndMessaging::*},
        };
        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                // SAFETY: test window owned by this thread, destroyed after Gfx.
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        // SAFETY: private test window, used only on this thread.
        let window = TestWindow(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                32,
                32,
                HWND::default(),
                HMENU::default(),
                HINSTANCE::default(),
                None,
            )
            .unwrap()
        });
        // SAFETY: D2D needs a visible client DC. Keep the test window inactive.
        let mut gfx = unsafe {
            let gfx = oriel_render::Gfx::new_soft(window.0, 96, |_| {}).unwrap();
            let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);
            gfx
        };
        gfx.draw(
            |frame| {
                let r = [0., 0., 16., 16.];
                let icon = || IconBitmap {
                    width: 1,
                    height: 1,
                    stride: 4,
                    pixels: vec![255; 4].into(),
                };
                let cached = icon();
                let custom = icon();
                let thumb = ThumbBitmap {
                    width: 1,
                    height: 1,
                    stride: 4,
                    pixels: vec![255; 4].into(),
                };
                let shell =
                    || draw_thumb_or_icon(frame, r, Fit::Fit, None, None, Some(&cached), 1.);
                assert!(shell());
                for _ in 1..oriel_render::UPLOADS_PER_FRAME_MAX {
                    assert!(draw_thumb_or_icon(
                        frame,
                        r,
                        Fit::Fit,
                        None,
                        Some(&icon()),
                        None,
                        1.
                    ));
                }
                let upload = || {
                    draw_thumb_or_icon(frame, r, Fit::Fit, Some(&thumb), Some(&custom), None, 1.)
                };
                assert!(!upload());
                assert!(draw_in_order(upload, || false, shell));
                assert!(draw_in_order(
                    upload,
                    || true,
                    || panic!("pack already drawn")
                ));
            },
            false,
        )
        .unwrap();
    }
    #[test]
    fn small_icons_keep_m2_size_and_native_pixels_are_never_upscaled() {
        assert_eq!(small_icon_dip(crate::views::Metrics::default()), 16.0);
        assert_eq!(small_icon_dip(crate::views::Metrics::new(2.0, 5.0)), 20.0);
        assert_eq!(
            icon_placement([0.0, 0.0, 44.0, 44.0], [24, 24], 1.5),
            [14.0, 14.0, 30.0, 30.0]
        );
        assert_eq!(
            icon_placement([0.0, 0.0, 16.0, 16.0], [256, 256], 1.5),
            [0.0, 0.0, 16.0, 16.0]
        );
    }
    #[test]
    fn fill_crops_centre_and_fit_letterboxes_including_upscale() {
        assert_eq!(
            placement([0.0, 0.0, 20.0, 20.0], [40, 20], Fit::Fill),
            ([0.0, 0.0, 20.0, 20.0], Some([10.0, 0.0, 30.0, 20.0]))
        );
        assert_eq!(
            placement([0.0, 0.0, 20.0, 20.0], [40, 20], Fit::Fit),
            ([0.0, 5.0, 20.0, 15.0], None)
        );
        assert_eq!(
            placement([0.0, 0.0, 100.0, 100.0], [20, 10], Fit::Fit),
            ([0.0, 25.0, 100.0, 75.0], None)
        );
    }
}
