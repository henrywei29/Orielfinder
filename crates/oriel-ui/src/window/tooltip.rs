//! Shared command-bar / search tooltip chrome. All coordinates are DIP.
use crate::{theme, theme::metrics::POPUP_RADIUS};
use oriel_render::{Frame, TextLayout};

/// How long the mouse has to stay before the text shows.
pub(crate) const DELAY_MS: u32 = 500;

fn rect(anchor: [f32; 4], text: [f32; 2], client: [f32; 2], right_aligned: bool) -> [f32; 4] {
    let [w, h] = client.map(|v| v.max(0.0));
    let width = (text[0] + 16.0).min(w);
    let height = (text[1] + 8.0).min(h);
    let x = if right_aligned {
        anchor[2] - width
    } else {
        anchor[0]
    }
    .clamp(0.0, w - width);
    let below = anchor[3] + 6.0;
    let y = if below + height <= h {
        below
    } else {
        anchor[1] - 6.0 - height
    }
    .clamp(0.0, h - height);
    [x, y, x + width, y + height]
}
pub(crate) fn draw(
    frame: &Frame<'_>,
    text: &TextLayout,
    anchor: [f32; 4],
    client: [f32; 2],
    right_aligned: bool,
) {
    let bounds = text.bounds();
    let rect = rect(
        anchor,
        [text.width(), bounds[3] - bounds[1]],
        client,
        right_aligned,
    );
    if rect[0] >= rect[2] || rect[1] >= rect[3] {
        return;
    }
    frame.rounded_fill(rect, POPUP_RADIUS, theme::palette().content.rgb);
    frame.rounded_outline_alpha(rect, POPUP_RADIUS, 1.0, theme::palette().border_subtle, 1.0);
    frame.clip(rect);
    frame.text_layout(
        text,
        [
            rect[0] + 8.0 - bounds[0],
            rect[1] + 4.0 - bounds[1],
            rect[2],
            rect[3],
        ],
        theme::palette().text_primary.rgb,
        1.0,
    );
    frame.unclip();
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bottom_tooltip_flips_above_its_card_instead_of_covering_its_text() {
        let anchor = [200., 650., 900., 732.];
        let r = rect(anchor, [330., 36.], [1000., 760.], true);
        assert!(r[3] <= anchor[1] - 6., "{r:?}");
        assert!(r[0] >= 0. && r[2] <= 1000. && r[1] >= 0.);
    }
    #[test]
    fn multiline_tooltip_uses_text_extent_and_stays_inside_client_at_each_dpi() {
        for dpi in [96, 144, 192] {
            let s = dpi as f32 / 96.0;
            let r = rect(
                [600.0, 44.0, 820.0, 72.0],
                [310.0, 57.0],
                [840.0, 600.0],
                true,
            );
            assert_eq!(r, [494.0, 78.0, 820.0, 143.0]);
            assert_eq!((r[2] - r[0]) * s, 326.0 * s);
            for client in [[200.0, 100.0], [12.0, 3.0], [0.0, 0.0]] {
                let r = rect([600.0, 44.0, 820.0, 72.0], [310.0, 57.0], client, true);
                assert!(r[0] >= 0.0 && r[1] >= 0.0 && r[2] <= client[0] && r[3] <= client[1]);
            }
        }
        assert_eq!(
            rect(
                [30.0, 5.0, 50.0, 25.0],
                [100.0, 18.0],
                [400.0, 200.0],
                false
            ),
            [30.0, 31.0, 146.0, 57.0]
        );
    }
}
