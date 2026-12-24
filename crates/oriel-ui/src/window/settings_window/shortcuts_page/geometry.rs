//! Text bounds are ink/line metrics relative to a DirectWrite origin, not a cell.
pub(super) fn text_rect(owner: [f32; 4], bounds: [f32; 4], center: bool) -> [f32; 4] {
    [
        if center {
            (owner[0] + owner[2] - bounds[0] - bounds[2]) * 0.5
        } else {
            owner[0] - bounds[0]
        },
        (owner[1] + owner[3] - bounds[1] - bounds[3]) * 0.5,
        owner[2],
        owner[3],
    ]
}
pub(super) fn badge_width(text: f32, available: f32) -> f32 {
    // 8 left + 4 gap + 18 remove target + 4 right. No character-count estimate.
    (text + 34.).min(available.max(1.))
}
pub(super) fn badge_parts(badge: [f32; 4]) -> ([f32; 4], [f32; 4]) {
    let right = (badge[2] - 4.).max(badge[0]);
    let left = (right - 18.).max(badge[0]);
    let label_left = (badge[0] + 8.).min(badge[2]);
    let remove = [left, badge[1] + 4., right, badge[3] - 4.];
    (
        [
            label_left,
            badge[1],
            (remove[0] - 4.).max(label_left).min(badge[2]),
            badge[3],
        ],
        remove,
    )
}
pub(super) fn confirmation(width: f32, message_height: f32, level: f32) -> ([f32; 4], f32) {
    let buttons_top = 12. + message_height + 12.;
    (
        [0., 0., width, buttons_top + 32. + level + 12.],
        buttons_top,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ink(origin: [f32; 4], bounds: [f32; 4]) -> [f32; 4] {
        [
            origin[0] + bounds[0],
            origin[1] + bounds[1],
            origin[0] + bounds[2],
            origin[1] + bounds[3],
        ]
    }
    #[test]
    fn every_text_kind_centres_its_shaped_bounds_in_its_own_cell() {
        for (owner, bounds) in [
            ([20., 100., 220., 136.], [0., 16., 140., 32.]), // command
            ([40., 50., 320., 90.], [0., 14., 70., 34.]),    // header
            ([230., 104., 300., 130.], [0., 17., 50., 31.]), // key / (None)
            ([28., 150., 600., 194.], [0., 0., 400., 36.]),  // wrapped warning
            ([12., 220., 112., 252.], [0., 16., 34., 32.]),  // button / glyph
        ] {
            for center in [false, true] {
                let drawn = ink(text_rect(owner, bounds, center), bounds);
                assert!(drawn[0] >= owner[0] && drawn[2] <= owner[2]);
                assert!(drawn[1] >= owner[1] && drawn[3] <= owner[3]);
                assert!(((drawn[1] + drawn[3]) - (owner[1] + owner[3])).abs() < 0.01);
                if center {
                    assert!(((drawn[0] + drawn[2]) - (owner[0] + owner[2])).abs() < 0.01);
                }
            }
        }
    }
    #[test]
    fn measured_badge_text_and_neutral_remove_target_have_a_fixed_gap_inside_the_badge() {
        for text in [14., 42., 118.] {
            let width = badge_width(text, 400.);
            assert_eq!(width, text + 34.);
            let badge = [10., 20., 10. + width, 46.];
            let (label, remove) = badge_parts(badge);
            assert_eq!(label[2] - label[0], text);
            assert_eq!(remove[0] - label[2], 4.);
            assert!(remove[0] >= badge[0] && remove[2] <= badge[2]);
            assert!(remove[1] >= badge[1] && remove[3] <= badge[3]);
        }
        assert_eq!(badge_width(500., 120.), 120.);
    }
    #[test]
    fn confirmation_height_tracks_message_instead_of_a_fixed_empty_gap() {
        let (one, buttons) = confirmation(700., 20., 0.);
        assert_eq!(buttons, 44.);
        assert_eq!(one[3], 88.);
        let (three, _) = confirmation(700., 60., 0.);
        assert_eq!(three[3] - one[3], 40.);
    }
}
