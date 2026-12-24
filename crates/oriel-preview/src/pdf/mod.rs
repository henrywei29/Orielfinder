//! Platform-independent PDF preview wire format and cache/render rules.
mod reader;
mod wire;
pub use reader::*;
pub use wire::{ErrorCode, Frame, Message, TextChar, MAX_TEXT_CHARS};

use std::{ops::Range, path::Path, time::Duration};

pub const MAX_PDF_BYTES: u32 = 100 * 1024 * 1024;
pub const MAX_PAGES: u32 = 100_000;
pub const MAX_SIDE: u32 = 16_384;
pub const MAX_PIXELS: u32 = 16_000_000;
pub const MAX_SLOT_BYTES: u32 = MAX_PIXELS * 4;
pub const STALE_AFTER: Duration = Duration::from_secs(600);
pub const OPEN_TIMEOUT: Duration = Duration::from_secs(20);
pub const PAGE_TIMEOUT: Duration = Duration::from_secs(10);
pub const CONTROL_TIMEOUT: Duration = Duration::from_secs(2);
/// Export steps (open / annotate / render / replace / save / read one document).
pub const EXPORT_TIMEOUT: Duration = Duration::from_secs(60);
/// Exported image pages (`ExportImage`): larger than a render, still bounded.
pub const MAX_IMAGE_SIDE: u32 = 32_768;
pub const MAX_IMAGE_PIXELS: u32 = 64_000_000;
/// Largest saved export the host hands back (`ExportSaved` / `ExportRead`).
pub const MAX_EXPORT_BYTES: u32 = 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum Rotation {
    R0 = 0,
    R90 = 90,
    R180 = 180,
    R270 = 270,
}

pub fn pixel_bytes([w, h]: [u32; 2]) -> Option<u32> {
    if !(1..=MAX_SIDE).contains(&w) || !(1..=MAX_SIDE).contains(&h) {
        return None;
    }
    let pixels = w * h;
    (pixels <= MAX_PIXELS).then_some(pixels * 4)
}

/// Straight-alpha BGRA bytes of an exported image page.
pub fn image_bytes([w, h]: [u32; 2]) -> Option<u32> {
    if !(1..=MAX_IMAGE_SIDE).contains(&w) || !(1..=MAX_IMAGE_SIDE).contains(&h) {
        return None;
    }
    let pixels = u64::from(w) * u64::from(h);
    (pixels <= u64::from(MAX_IMAGE_PIXELS)).then_some(pixels as u32 * 4)
}

pub fn slot_range(slot: u8, capacity: u32, bytes: u32) -> Option<Range<usize>> {
    if slot > 1 || !(1..=MAX_SLOT_BYTES).contains(&capacity) || bytes == 0 || bytes > capacity {
        return None;
    }
    let offset = usize::from(slot) * capacity as usize;
    Some(offset..offset + bytes as usize)
}

fn valid_page_size(size: [f32; 2]) -> bool {
    size.into_iter().all(|v| v.is_finite() && v > 0.0)
}

/// Fits the rotated page into a pixel box, limited by side and area budgets.
pub fn fit_page(size: [f32; 2], bound: [u32; 2], rotation: Rotation) -> Option<[u32; 2]> {
    if !valid_page_size(size) || bound.contains(&0) {
        return None;
    }
    let [mut w, mut h] = size.map(f64::from);
    if matches!(rotation, Rotation::R90 | Rotation::R270) {
        std::mem::swap(&mut w, &mut h);
    }
    let scale = (f64::from(bound[0].min(MAX_SIDE)) / w)
        .min(f64::from(bound[1].min(MAX_SIDE)) / h)
        .min((f64::from(MAX_PIXELS) / (w * h)).sqrt());
    let fitted = [
        (w * scale).floor().max(1.0) as u32,
        (h * scale).floor().max(1.0) as u32,
    ];
    pixel_bytes(fitted).map(|_| fitted)
}

/// Only plain 32-digit GUIDs directly below the v2 cache are eligible.
pub fn cache_child(root: &Path, path: &Path) -> bool {
    root.file_name().is_some_and(|s| s == "preview-cache-v2")
        && path.parent() == Some(root)
        && path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Expand this exact allowlist when another snapshot producer is added.
pub fn cache_leaf(name: &str, directory: bool, reparse: bool) -> bool {
    !directory
        && !reparse
        && matches!(
            name,
            "source.pdf"
                | "source.doc"
                | "source.docx"
                | "source.xls"
                | "source.xlsx"
                | "source.ppt"
                | "source.pptx"
                | "preview.pending.pdf"
                | "preview.pdf"
        )
}

pub fn stale_snapshot(live: bool, age: Option<Duration>) -> bool {
    !live && age.is_some_and(|age| age >= STALE_AFTER)
}

#[cfg(test)]
mod tests;
