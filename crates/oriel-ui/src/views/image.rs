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
) {
    if let Some(t) = thumb {
        let (dest, src) = placement(r, [t.width, t.height], fit);
        if frame.bitmap_region(dest, [t.width, t.height, t.stride], &t.pixels, opacity, src) {
            return;
        }
    }
    if let Some(i) = icon {
        let dest = icon_placement(r, [i.width, i.height], frame.dpi_scale());
        if frame.bitmap(dest, i.width, i.height, i.stride, &i.pixels, opacity) {
            return;
        }
    }
    if let Some(i) = generic {
        let dest = icon_placement(r, [i.width, i.height], frame.dpi_scale());
        frame.bitmap(dest, i.width, i.height, i.stride, &i.pixels, opacity);
    }
}
/// Future colour-tag strip, folder tag dot, cloud badge and folder-thumbnail
/// layers. Rectangles are supplied now; no badge data exists in this milestone.
pub fn draw_badges(_frame: &Frame<'_>, _cell: [f32; 4], _icon: [f32; 4]) {}

#[cfg(test)]
mod tests {
    use super::*;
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
