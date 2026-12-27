//! Shared thumbnail → system-icon drawing, with a cached icon while upload waits.
use crate::window::folder_icons;
use oriel_render::Frame;
use oriel_shell::{thumbs::ThumbBitmap, IconBitmap};
use std::path::PathBuf;

/// The size of an icon that grows with the text. `usual` is its size at the default text
/// size, where the font of the icons has 20 DIP.
pub fn icon_dip(usual: f32, metrics: crate::views::Metrics) -> f32 {
    usual * metrics.icon_font / 20.0
}
pub fn small_icon_dip(metrics: crate::views::Metrics) -> f32 {
    icon_dip(16.0, metrics)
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
    draw_bitmap(frame, r, fit, thumb, icon, generic, opacity).is_some()
}

/// Return only the destination actually drawn, including upload fallback.
fn draw_bitmap(
    frame: &Frame<'_>,
    r: [f32; 4],
    fit: Fit,
    thumb: Option<&ThumbBitmap>,
    icon: Option<&IconBitmap>,
    generic: Option<&IconBitmap>,
    opacity: f32,
) -> Option<[f32; 4]> {
    if let Some(t) = thumb {
        let (dest, src) = placement(r, [t.width, t.height], fit);
        if frame.bitmap_region(dest, [t.width, t.height, t.stride], &t.pixels, opacity, src) {
            return Some(dest);
        }
    }
    for i in icon.into_iter().chain(generic) {
        let dest = icon_placement(r, [i.width, i.height], frame.dpi_scale());
        if frame.bitmap(dest, i.width, i.height, i.stride, &i.pixels, opacity) {
            return Some(dest);
        }
    }
    None
}

fn draw_in_order(
    preferred: impl FnOnce() -> Option<[f32; 4]>,
    pack: impl FnOnce() -> bool,
    shell: impl FnOnce() -> Option<[f32; 4]>,
) -> Option<[f32; 4]> {
    preferred().or_else(|| if pack() { None } else { shell() })
}
/// Every picture that could stand for one file or folder.
pub(crate) struct IconChoices<'a> {
    pub extension: &'a [u16],
    pub is_dir: bool,
    pub thumb: Option<&'a ThumbBitmap>,
    /// The icon of this one item, for example of a program.
    pub own: Option<&'a IconBitmap>,
    /// The icon of its type.
    pub shell: Option<&'a IconBitmap>,
    pub generic: Option<&'a IconBitmap>,
}
/// `style` is: open folder, ink of the text beside it, opacity.
pub(crate) fn draw_entry_icon(
    frame: &Frame<'_>,
    rect: [f32; 4],
    fit: Fit,
    model: &crate::pane::model::FolderModel,
    id: u32,
    style: (bool, u32, f32),
) -> Option<[f32; 4]> {
    let entry = model.entry(id)?;
    let choices = IconChoices {
        extension: entry.extension(),
        is_dir: entry.is_dir(),
        thumb: model.thumbs.bitmap(id),
        own: model.icons.per_file_icon(id),
        shell: model.icons.icon(id, entry),
        generic: model.icons.generic_icon(entry.is_dir()),
    };
    draw_best_icon(frame, rect, fit, &choices, || model.path_of(id), style)
}
/// The icon the user chose wins over everything else. After it, a thumbnail or
/// per-file/custom folder bitmap wins over a pack glyph.
/// `path` is only asked for if some folder has a chosen icon.
pub(crate) fn draw_best_icon(
    frame: &Frame<'_>,
    rect: [f32; 4],
    fit: Fit,
    choices: &IconChoices<'_>,
    path: impl FnOnce() -> Option<PathBuf>,
    (open, ink, opacity): (bool, u32, f32),
) -> Option<[f32; 4]> {
    if choices.is_dir && folder_icons::any() {
        let chosen = folder_icons::draw(frame, &path()?, rect, ink, opacity);
        if chosen.is_some() {
            return chosen;
        }
    }
    let bitmap =
        |thumb, icon, generic| draw_bitmap(frame, rect, fit, thumb, icon, generic, opacity);
    draw_in_order(
        || bitmap(choices.thumb, choices.own, None),
        || {
            crate::window::appearance_assets::file_icon(
                frame,
                choices.extension,
                choices.is_dir,
                open,
                rect,
                ink,
                opacity,
            )
        },
        || bitmap(None, choices.shell, choices.generic),
    )
}
/// 9 DIP at small sizes; up to 18 DIP for large icon cells. The +2 DIP
/// overhang is Miller's (0,0,-2,-2) margin from spec 10 §5.3.
fn badge_rect(icon: [f32; 4], bitmap: Option<[f32; 4]>) -> [f32; 4] {
    let size = 9. * ((icon[2] - icon[0]) / 32.).sqrt().clamp(1., 2.);
    let [_, _, right, bottom] = bitmap.unwrap_or(icon);
    [
        right + 2. - size,
        bottom + 2. - size,
        right + 2.,
        bottom + 2.,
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
    draw_icon_badges(frame, icon, None, state, git, opacity);
}

pub(crate) fn draw_icon_badges(
    frame: &Frame<'_>,
    icon: [f32; 4],
    bitmap: Option<[f32; 4]>,
    state: Option<oriel_fs::cloud::CloudState>,
    git: Option<oriel_fs::git::State>,
    opacity: f32,
) {
    if let Some(state) = state {
        draw_cloud(frame, badge_rect(icon, bitmap), state, true, opacity);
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

    const CELL: [f32; 4] = [10., 20., 210., 220.];

    #[test]
    fn cloud_badge_follows_landscape_thumbnail() {
        let (dest, _) = placement(CELL, [400, 100], Fit::Fit);
        assert_eq!(badge_rect(CELL, Some(dest)), [194., 129., 212., 147.]);
    }

    #[test]
    fn cloud_badge_follows_portrait_thumbnail() {
        let (dest, _) = placement(CELL, [100, 400], Fit::Fit);
        assert_eq!(badge_rect(CELL, Some(dest)), [119., 204., 137., 222.]);
    }

    #[test]
    fn cloud_badge_follows_small_native_icon_at_high_dpi() {
        let dest = icon_placement(CELL, [48, 48], 1.5);
        assert_eq!(badge_rect(CELL, Some(dest)), [110., 120., 128., 138.]);
    }

    #[test]
    fn cloud_badge_keeps_cell_corner_without_bitmap() {
        assert_eq!(badge_rect(CELL, None), [194., 204., 212., 222.]);
    }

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
                let shell = || draw_bitmap(frame, r, Fit::Fit, None, None, Some(&cached), 1.);
                let cached_dest = Some([7.5, 7.5, 8.5, 8.5]);
                assert_eq!(shell(), cached_dest);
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
                let upload =
                    || draw_bitmap(frame, r, Fit::Fit, Some(&thumb), Some(&custom), None, 1.);
                assert_eq!(upload(), None);
                assert_eq!(draw_in_order(upload, || false, shell), cached_dest);
                assert_eq!(
                    draw_in_order(upload, || true, || panic!("pack already drawn")),
                    None
                );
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
