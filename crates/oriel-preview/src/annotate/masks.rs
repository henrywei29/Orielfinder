//! Masked text: character / OCR word boxes under a mosaic or redaction shape are never
//! selectable or copyable (08 §6.2, legacy `intersectsMask`, conservative per segment).
use super::Annotation;

#[derive(Clone, Debug, PartialEq)]
pub enum Mask {
    /// `[l, t, r, b]` fractions.
    Rect([f32; 4]),
    /// Brush segments as fraction bounds already grown by the brush radius.
    Brush(Vec<[f32; 4]>),
}

/// Masks of one page; `aspect` = displayed width / height (the brush radius is a
/// fraction of the width).
pub fn page_masks<'a>(items: impl Iterator<Item = &'a Annotation>, aspect: f32) -> Vec<Mask> {
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else {
        1.0
    };
    items
        .filter(|item| item.tool.mask())
        .filter_map(|item| {
            if item.tool.rectangle() {
                return item.rect().map(Mask::Rect);
            }
            let rx = item.width * 4.0;
            let ry = rx * aspect;
            let points = &item.points;
            let segments = (0..points.len())
                .map(|i| {
                    let p = points[i];
                    let q = points[i.saturating_sub(1)];
                    [
                        p[0].min(q[0]) - rx,
                        p[1].min(q[1]) - ry,
                        p[0].max(q[0]) + rx,
                        p[1].max(q[1]) + ry,
                    ]
                })
                .collect::<Vec<_>>();
            (!segments.is_empty()).then_some(Mask::Brush(segments))
        })
        .collect()
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[2] >= b[0] && a[0] <= b[2] && a[3] >= b[1] && a[1] <= b[3]
}

/// True when the fraction box `[l, t, r, b]` touches any mask.
pub fn hidden(masks: &[Mask], bounds: [f32; 4]) -> bool {
    masks.iter().any(|mask| match mask {
        Mask::Rect(rect) => overlaps(*rect, bounds),
        Mask::Brush(segments) => segments.iter().any(|s| overlaps(*s, bounds)),
    })
}

/// Characters (PDFium or OCR, boxes in displayed-page points of a `page`-sized page)
/// with every character under a mask blanked: it keeps its index but loses its text and
/// box, so it can be neither hit, selected nor copied.
pub fn mask_chars(
    chars: &[crate::pdf::TextChar],
    page: [f32; 2],
    masks: &[Mask],
) -> Vec<crate::pdf::TextChar> {
    let mut out = chars.to_vec();
    if masks.is_empty() {
        return out;
    }
    let [w, h] = page.map(|v| if v > 0.0 { v } else { 1.0 });
    for ch in &mut out {
        if ch
            .bounds
            .is_some_and(|[l, t, r, b]| hidden(masks, [l / w, t / h, r / w, b / h]))
        {
            ch.unicode = None;
            ch.bounds = None;
        }
    }
    out
}
