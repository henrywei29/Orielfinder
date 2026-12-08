use super::*;

#[test]
fn hsv_rgb_round_trips_edges_grey_black_and_preserves_undefined_hue() {
    for h in [0., 1., 60., 120., 180., 240., 359., 360.] {
        for s in [0., 0.25, 1.] {
            for v in [0., 0.5, 1.] {
                let hsv = Hsv::new(h, s, v);
                let rgb = hsv.rgb();
                let read = Hsv::from_rgb(rgb, hsv.h);
                let channel_error = |shift: u32| {
                    (((rgb >> shift) & 255u32) as i32 - ((read.rgb() >> shift) & 255u32) as i32)
                        .abs()
                };
                assert!([0, 8, 16]
                    .into_iter()
                    .all(|shift| channel_error(shift) <= 1));
                if s == 0. || v == 0. {
                    assert_eq!(read.h, hsv.h);
                }
            }
        }
    }
    assert_eq!(Hsv::new(360., 1., 1.).rgb(), Hsv::new(0., 1., 1.).rgb());
    assert_eq!(Hsv::new(-1., 2., -1.), Hsv::new(359., 1., 0.));
    assert_eq!(Hsv::new(f64::NAN, f64::NAN, f64::INFINITY), Hsv::default());
    let mut picker = Hsv::new(210., 1., 1.);
    picker.set_box(0., 1.);
    picker.sync_rgb(picker.rgb());
    assert_eq!(picker.h, 210.);
    picker.set_box(1., 1.);
    picker.sync_rgb(picker.rgb());
    assert_eq!(picker.h, 210.);
}

#[test]
fn hex_accepts_opaque_and_legacy_alpha_ignoring_alpha_and_formats_uppercase() {
    let rgb = parse_hex("#aBcD12").unwrap();
    assert_eq!(format_hex(rgb), "#ABCD12");
    assert_eq!(parse_hex("aBcD12"), Some(rgb));
    assert_eq!(parse_hex("#00aBcD12"), Some(rgb));
    assert_eq!(parse_hex("#ffaBcD12"), Some(rgb));
    for bad in ["", "#abc", "#1234567", "#XX3344", "#１２３４５６"] {
        assert_eq!(parse_hex(bad), None, "{bad}");
    }
}

#[test]
fn a_frame_coalesces_a_burst_and_finishes_on_the_last_value_without_idle_work() {
    let mut frame = FrameCoalescer::default();
    assert_eq!(frame.take(), None);
    assert!(frame.push(0));
    for i in 1..100 {
        assert!(!frame.push(i));
    }
    assert_eq!(frame.take(), Some(99));
    assert_eq!(frame.take(), None);
    assert!(frame.push(100));
    assert_eq!(frame.take(), Some(100));
}
