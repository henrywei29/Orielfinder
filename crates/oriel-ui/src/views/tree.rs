//! Shared inline-tree error bubble (03 §9), anchored below the folder button.
use oriel_render::{Frame, TextLayout};

pub(crate) fn error_origin(anchor: [f32; 2], size: [f32; 2], bounds: [f32; 4]) -> [f32; 2] {
    [
        anchor[0].clamp(bounds[0], (bounds[2] - size[0]).max(bounds[0])),
        anchor[1].clamp(bounds[1], (bounds[3] - size[1]).max(bounds[1])),
    ]
}

pub(crate) fn draw_error(frame: &Frame<'_>, text: &TextLayout, left: f32, top: f32) {
    let r = [
        left,
        top,
        left + text.width().max(1.0) + 16.0,
        top + text.height() + 12.0,
    ];
    frame.display_list(&oriel_render::DisplayList(vec![
        oriel_render::DrawCmd::FillRoundedRect {
            rect: r,
            radius: 6.0,
            color: crate::theme::palette().content.into(),
        },
    ]));
    frame.outline(r, crate::theme::palette().border_subtle);
    frame.text_layout(
        text,
        [r[0] + 8.0, r[1] + 6.0, r[2] - 8.0, r[3] - 6.0],
        crate::theme::palette().text_primary.rgb,
        1.0,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_error_at_bottom_or_scrolled_left_stays_inside_the_viewport() {
        let bounds = [20.0, 40.0, 520.0, 640.0];
        assert_eq!(
            error_origin([24.0, 96.0], [180.0, 50.0], bounds),
            [24.0, 96.0]
        );
        assert_eq!(
            error_origin([274.0, 640.0], [300.0, 50.0], bounds),
            [220.0, 590.0]
        );
        assert_eq!(
            error_origin([-80.0, 12.0], [180.0, 50.0], bounds),
            [20.0, 40.0]
        );
    }
}
