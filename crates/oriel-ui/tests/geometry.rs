use oriel_ui::geometry::{caption_geometry, caption_geometry_with, hit_test, Hit, Rect};

#[test]
fn fullscreen_caption_has_no_system_buttons_or_resize_edges() {
    for dpi in [96, 144, 192] {
        let g = caption_geometry_with(1000, 700, dpi, 206, true);
        assert_eq!(g.buttons, [Rect::new(1000, 0, 1000, 0); 3]);
        assert_eq!((g.border, g.corner), (0, 0));
        let tabs = [Rect::new(210, 0, 360, g.caption.bottom)];
        for zoomed in [false, true] {
            for (x, y, hit) in [
                (0, 0, Hit::Client),
                (250, 0, Hit::Client),
                (500, 0, Hit::Caption),
                (860, 20, Hit::Caption),
                (930, 20, Hit::Caption),
                (999, 0, Hit::Caption),
                (0, 699, Hit::Client),
                (500, 699, Hit::Client),
                (999, 699, Hit::Client),
                (999, 500, Hit::Client),
            ] {
                assert_eq!(hit_test(&g, x, y, zoomed, &tabs), hit, "{x}, {y} at {dpi}");
            }
        }
    }
}

#[test]
fn caption_scales_with_dpi_and_stays_anchored_right() {
    let g = caption_geometry(1200, 800, 144, 0);
    assert_eq!(g.caption, Rect::new(0, 0, 1200, 60));
    assert_eq!(g.buttons[0], Rect::new(993, 0, 1062, 60));
    assert_eq!(g.buttons[1], Rect::new(1062, 0, 1131, 60));
    assert_eq!(g.buttons[2], Rect::new(1131, 0, 1200, 60));
}

#[test]
fn hit_test_classifies_caption_buttons_content_and_resize_edges() {
    let g = caption_geometry(1000, 700, 96, 0);
    for (point, expected) in [
        ((100, 20), Hit::Caption),
        ((870, 20), Hit::Minimize),
        ((930, 20), Hit::Maximize),
        ((980, 20), Hit::Close),
        ((100, 40), Hit::Client),
        ((100, 1), Hit::Top),
        ((1, 1), Hit::TopLeft),
        ((999, 1), Hit::TopRight),
        ((0, 100), Hit::Left),
        ((999, 100), Hit::Right),
        ((100, 699), Hit::Bottom),
        ((0, 699), Hit::BottomLeft),
        ((999, 699), Hit::BottomRight),
        ((-1, 30), Hit::Outside),
    ] {
        assert_eq!(
            hit_test(&g, point.0, point.1, false, &[]),
            expected,
            "{point:?}"
        );
    }
    assert_eq!(hit_test(&g, 930, 1, false, &[]), Hit::Maximize);
    assert_eq!(hit_test(&g, 1, 1, true, &[]), Hit::Caption);
    assert_eq!(hit_test(&g, 999, 1, true, &[]), Hit::Close);
}

#[test]
fn tiny_windows_and_fractional_dpi_have_bounded_nonoverlapping_buttons() {
    for dpi in [0, 96, 120, 144, 192, 240] {
        for width in [0, 1, 60, 137, 1000] {
            let g = caption_geometry(width, 10, dpi, 0);
            let mut right = 0;
            for r in g.buttons {
                assert!(r.left >= right && r.right >= r.left && r.right <= width);
                assert!(r.top == 0 && r.bottom <= 10);
                right = r.right;
            }
            assert_eq!(right, width);
            assert_eq!(hit_test(&g, width, 0, false, &[]), Hit::Outside);
        }
    }
}

#[test]
fn sidebar_top_is_client_and_resize_and_snap_keep_priority() {
    for dpi in [96, 144, 192] {
        let left = 206 * dpi as i32 / 96;
        let g = caption_geometry(1200, 800, dpi, left);
        let full = caption_geometry(1200, 800, dpi, 0);
        assert_eq!(g.caption.left, left);
        assert_eq!(g.buttons, full.buttons);
        assert_eq!((g.border, g.corner), (full.border, full.corner));
        let y = g.caption.bottom / 2;
        for maximized in [false, true] {
            assert_eq!(hit_test(&g, left - 1, y, maximized, &[]), Hit::Client);
            assert_eq!(hit_test(&g, left, y, maximized, &[]), Hit::Caption);
            assert_eq!(
                hit_test(&g, g.buttons[1].left, 0, maximized, &[]),
                Hit::Maximize
            );
        }
        assert_eq!(hit_test(&g, 1, y, false, &[]), Hit::Left);
        assert_eq!(hit_test(&g, 1, y, true, &[]), Hit::Client);
        assert_eq!(hit_test(&g, 1, 1, false, &[]), Hit::TopLeft);
        assert_eq!(hit_test(&g, left - 1, 1, false, &[]), Hit::Top);
    }
}
