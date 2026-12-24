//! Paint-only overlay, independent of indentation, hit testing and selection.
use crate::{
    pane::model::FolderModel,
    theme::{badges, metrics::*},
};
use oriel_core::tags::FolderTagColor;
use oriel_render::Frame;

enum Shape {
    Bar,
    Dot,
}

fn marker(
    [left, top, _, bottom]: [f32; 4],
    scale: f32,
    enabled: bool,
    lookup: impl FnOnce() -> Option<FolderTagColor>,
    shape: Shape,
) -> Option<([f32; 4], u32)> {
    if !enabled {
        return None;
    }
    let tag = lookup().filter(|c| *c != FolderTagColor::None)?;
    let px = |dip: f32| (dip * scale).round();
    let rect = match shape {
        Shape::Bar => {
            let x = px(left + TAG_LEFT);
            let height = px(TAG_HEIGHT);
            let y = (((top + bottom) * scale - height) * 0.5).round();
            [x, y, x + px(TAG_WIDTH), y + height]
        }
        Shape::Dot => {
            let x = px(left - TAG_DOT_OFFSET);
            let y = px(top - TAG_DOT_OFFSET);
            let size = px(TAG_DOT_SIZE);
            [x, y, x + size, y + size]
        }
    };
    Some((rect.map(|p| p / scale), badges::tag(tag)))
}

fn cached_marker(
    bounds: [f32; 4],
    scale: f32,
    model: &FolderModel,
    id: u32,
    shape: Shape,
) -> Option<([f32; 4], u32)> {
    marker(
        bounds,
        scale,
        model.tags_enabled,
        || crate::window::tags::get_cached_tag(&model.path_of(id)?),
        shape,
    )
}

pub(super) fn draw(frame: &Frame<'_>, row: [f32; 4], model: &FolderModel, id: u32) {
    if let Some((rect, color)) = cached_marker(row, frame.dpi_scale(), model, id, Shape::Bar) {
        frame.rounded_fill(rect, TAG_RADIUS, color);
    }
}

pub(super) fn draw_dot(frame: &Frame<'_>, image: [f32; 4], model: &FolderModel, id: u32, bg: u32) {
    if let Some((rect, color)) = cached_marker(image, frame.dpi_scale(), model, id, Shape::Dot) {
        let [l, t, r, b] = rect;
        let radius = (r - l) * 0.5;
        // Keep the 1 DIP rim entirely outside the snapped colour dot.
        frame.rounded_fill([l - 1., t - 1., r + 1., b + 1.], radius + 1., bg);
        frame.rounded_fill(rect, radius, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_snaps_the_image_corner_and_diameter_and_requires_a_visible_tag() {
        let image = [20., 10., 68., 58.];
        let red = Some(FolderTagColor::Red);
        let dot = |scale, enabled, tag| marker(image, scale, enabled, || tag, Shape::Dot);
        assert_eq!(
            dot(1., true, red),
            Some(([17., 7., 26., 16.], FolderTagColor::Red.rgb()))
        );
        for scale in [1.25, 1.5, 1.75, 2.] {
            let (rect, _) = dot(scale, true, red).unwrap();
            let [x, y, right, bottom] = rect.map(|v| v * scale);
            let size = (9. * scale).round();
            assert_eq!([x, y], [(17. * scale).round(), (7. * scale).round()]);
            assert_eq!([right - x, bottom - y], [size, size]);
        }
        assert_eq!(dot(1., false, red), None);
        assert_eq!(dot(1., true, None), None);
        assert_eq!(dot(1., true, Some(FolderTagColor::None)), None);
    }

    #[test]
    fn marker_requires_an_enabled_nonempty_tag_and_snaps_to_pixels() {
        let row = [10., 5., 110., 31.];
        let red = FolderTagColor::Red;
        let bar = |scale, enabled, tag| marker(row, scale, enabled, || tag, Shape::Bar);
        assert_eq!(
            bar(1., true, Some(red)),
            Some(([12., 11., 15., 25.], red.rgb()))
        );
        assert_eq!(bar(1., false, Some(red)), None);
        assert_eq!(bar(1., true, None), None);
        assert_eq!(bar(1., true, Some(FolderTagColor::None)), None);
        let (rect, _) = bar(1.25, true, Some(red)).unwrap();
        assert!(rect.iter().all(|v| (v * 1.25).fract() == 0.));
    }
}
