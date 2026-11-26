//! Coordinate mapping and the export / mosaic size formulas.
use crate::pdf::{MAX_PIXELS, MAX_SIDE};

/// A PDF page as PDFium displays it: the effective box (crop box ∩ media box, user
/// space `[left, bottom, right, top]`) and the page's `/Rotate` (clockwise degrees).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageFrame {
    bbox: [f64; 4],
    rotation: u16,
}

impl PageFrame {
    pub fn new(bbox: [f32; 4], rotation: u16) -> Option<Self> {
        let [l, b, r, t] = bbox.map(f64::from);
        let valid = [l, b, r, t].into_iter().all(f64::is_finite) && r > l && t > b;
        (valid && matches!(rotation, 0 | 90 | 180 | 270)).then_some(Self {
            bbox: [l, b, r, t],
            rotation,
        })
    }

    fn extent(&self) -> [f64; 2] {
        let [l, b, r, t] = self.bbox;
        [r - l, t - b]
    }

    /// Displayed size in points (width and height swap for 90 / 270).
    pub fn display_size(&self) -> [f32; 2] {
        let [w, h] = self.extent();
        let size = if self.rotation.is_multiple_of(180) {
            [w, h]
        } else {
            [h, w]
        };
        size.map(|v| v as f32)
    }

    /// Displayed fraction (top-left origin) → user-space point.
    pub fn to_page(&self, [u, v]: [f32; 2]) -> [f32; 2] {
        let [l, b, r, t] = self.bbox;
        let [w, h] = self.extent();
        let (u, v) = (f64::from(u), f64::from(v));
        let point = match self.rotation {
            0 => [l + u * w, t - v * h],
            90 => [l + v * w, b + u * h],
            180 => [r - u * w, b + v * h],
            _ => [r - v * w, t - u * h],
        };
        point.map(|c| c as f32)
    }

    /// User-space point → displayed fraction.
    pub fn to_display(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let [l, b, r, t] = self.bbox;
        let [w, h] = self.extent();
        let (x, y) = (f64::from(x), f64::from(y));
        let point = match self.rotation {
            0 => [(x - l) / w, (t - y) / h],
            90 => [(y - b) / h, (x - l) / w],
            180 => [(r - x) / w, (y - b) / h],
            _ => [(t - y) / h, (r - x) / w],
        };
        point.map(|c| c as f32)
    }

    /// PDFium char box `[l, b, r, t]` (user space) → displayed points `[l, t, r, b]`
    /// from the top-left corner of the displayed page.
    pub fn char_box(&self, [l, b, r, t]: [f32; 4]) -> [f32; 4] {
        let [w, h] = self.display_size();
        let corners = [[l, b], [r, t]].map(|p| self.to_display(p));
        let (x0, x1) = (
            corners[0][0].min(corners[1][0]),
            corners[0][0].max(corners[1][0]),
        );
        let (y0, y1) = (
            corners[0][1].min(corners[1][1]),
            corners[0][1].max(corners[1][1]),
        );
        [x0 * w, y0 * h, x1 * w, y1 * h]
    }
}

/// Unrotated fraction → fraction shown after `turns` clockwise quarter turns.
pub fn rotate_point([u, v]: [f32; 2], turns: u8) -> [f32; 2] {
    match turns % 4 {
        0 => [u, v],
        1 => [1.0 - v, u],
        2 => [1.0 - u, 1.0 - v],
        _ => [v, 1.0 - u],
    }
}

/// Inverse of [`rotate_point`] (pointer on the rotated view → annotation space).
pub fn unrotate_point(point: [f32; 2], turns: u8) -> [f32; 2] {
    rotate_point(point, (4 - turns % 4) % 4)
}

/// Displayed size of an image whose stored pixels are `raw` with EXIF `orientation`.
pub fn oriented_size(raw: [u32; 2], orientation: u16) -> [u32; 2] {
    if (5..=8).contains(&orientation) {
        [raw[1], raw[0]]
    } else {
        raw
    }
}

/// Displayed fraction of an EXIF-oriented image → fraction of the stored pixels.
pub fn oriented_to_raw([u, v]: [f32; 2], orientation: u16) -> [f32; 2] {
    match orientation {
        2 => [1.0 - u, v],
        3 => [1.0 - u, 1.0 - v],
        4 => [u, 1.0 - v],
        5 => [v, u],
        6 => [v, 1.0 - u],
        7 => [1.0 - v, 1.0 - u],
        8 => [1.0 - v, u],
        _ => [u, v],
    }
}

/// Legacy mosaic block edge in pixels for a page bitmap `width` pixels wide.
pub fn mosaic_block(width: u32) -> u32 {
    (f64::from(width) * 0.012).ceil().max(8.0) as u32
}

/// Pixels per point for a rasterised (masked) page: legacy `min(2, 32768 / long edge,
/// sqrt(16 MP / area))`, further limited so both sides stay within the host's 16 384 px.
pub fn raster_scale(size: [f32; 2]) -> f64 {
    let [w, h] = size.map(|v| f64::from(v).max(f64::MIN_POSITIVE));
    let long = w.max(h);
    2f64.min(32768.0 / long)
        .min((f64::from(MAX_PIXELS) / (w * h)).sqrt())
        .min(f64::from(MAX_SIDE) / long)
}

/// Raster bitmap size for a page of `size` points.
pub fn raster_size(size: [f32; 2]) -> [u32; 2] {
    let scale = raster_scale(size);
    size.map(|v| ((f64::from(v) * scale).floor() as u32).clamp(1, MAX_SIDE))
}

/// PDF page size in points for an exported image: pixels × `min(0.75, 14400 / long)`.
pub fn image_page_size(pixels: [u32; 2]) -> [f32; 2] {
    let long = f64::from(pixels[0].max(pixels[1]).max(1));
    let scale = 0.75f64.min(14400.0 / long);
    pixels.map(|v| (f64::from(v) * scale) as f32)
}

/// Mask brush radius in pixels for a page `page_width` pixels wide.
pub fn brush_radius(width: f32, page_width: f32) -> f32 {
    width * page_width * 4.0
}

/// Text annotation font size (pixels / points) on a page `page_width` wide.
pub fn text_size(width: f32, page_width: f32) -> f32 {
    width * 6.0 * page_width
}
