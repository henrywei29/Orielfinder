use super::*;
use crate::{demo::Demo, layout};

const ALL: Show = Show {
    sections: Section::ALL,
    labels: [0, 1, 2, 3, 4, 5, 6],
    dots: false,
    color_labels: false,
    labels_expanded: true,
    favorites: None,
    home: true,
    drives: true,
    cloud: None,
    cloud_expanded: true,
    network: None,
    network_expanded: true,
    bin: true,
};

#[test]
fn network_group_collapses_without_hittable_hidden_rows() {
    let show = Show {
        network: Some(2),
        ..ALL
    };
    let expanded = SidebarLayout::compute(200., 600., 0., true, show, 2);
    let collapsed = SidebarLayout::compute(
        200.,
        600.,
        0.,
        true,
        Show {
            network_expanded: false,
            ..show
        },
        2,
    );
    assert!(collapsed.visible_rect(SideHit::NetworkCaption).is_some());
    assert!(collapsed.rect(SideHit::Network(0)).is_none());
    assert!(collapsed.rect(SideHit::Network(1)).is_none());
    assert_eq!(
        expanded.rect(SideHit::Bin).unwrap()[1] - collapsed.rect(SideHit::Bin).unwrap()[1],
        52.
    );
}

#[test]
fn cloud_group_sits_between_local_and_network_and_has_no_hidden_rows_when_collapsed() {
    let show = Show {
        cloud: Some(2),
        network: Some(1),
        ..ALL
    };
    let layout = SidebarLayout::compute(200., 600., 0., true, show, 2);
    let sequence = [
        SideHit::Drive(1),
        SideHit::CloudToggle,
        SideHit::Cloud(0),
        SideHit::Cloud(1),
        SideHit::NetworkCaption,
        SideHit::Network(0),
        SideHit::Bin,
    ];
    let mut bottom = 0.;
    for hit in sequence {
        let r = layout.visible_rect(hit).unwrap();
        assert!(r[1] >= bottom, "{hit:?}");
        assert_eq!(layout.hit(20., (r[1] + r[3]) * 0.5), Some(hit));
        bottom = r[3];
    }
    let collapsed = SidebarLayout::compute(
        200.,
        600.,
        0.,
        true,
        Show {
            cloud_expanded: false,
            ..show
        },
        2,
    );
    assert!(collapsed.rect(SideHit::CloudToggle).is_some());
    assert!(collapsed.rect(SideHit::Cloud(0)).is_none());
    assert_eq!(
        layout.rect(SideHit::NetworkCaption).unwrap()[1]
            - collapsed.rect(SideHit::NetworkCaption).unwrap()[1],
        52.
    );
    for cloud in [None, Some(0)] {
        let hidden = SidebarLayout::compute(200., 600., 0., true, Show { cloud, ..show }, 2);
        assert!(hidden.rect(SideHit::CloudToggle).is_none());
        assert!(hidden.rect(SideHit::Cloud(0)).is_none());
    }
    let scrolled = SidebarLayout::compute(200., 210., 10000., true, show, 12);
    assert!(scrolled.max_scroll > 0.);
    for hit in [SideHit::CloudToggle, SideHit::Cloud(0), SideHit::Network(0)] {
        if let Some(r) = scrolled.visible_rect(hit) {
            assert_eq!(scrolled.hit(20., (r[1] + r[3]) / 2.), Some(hit));
        }
    }
}

#[test]
fn clamps_settings_width() {
    for input in [None, Some(f64::NAN), Some(f64::INFINITY)] {
        assert_eq!(clamp_width(input.unwrap_or(f64::NAN)), DEFAULT_WIDTH);
    }
    assert_eq!(clamp_width(120.0), MIN_WIDTH);
    assert_eq!(clamp_width(500.0), MAX_WIDTH);
    assert_eq!(clamp_width(213.25), 213.25);
}

#[test]
fn columns_match_demo_at_all_dpis_with_and_without_sidebar() {
    for dpi in [96, 144, 192] {
        let size = (1200, 800);
        let mut demo = Demo::new(size, dpi);
        let hidden = ShellColumns::compute(size.0, size.1, dpi, None);
        demo.set_sidebar(None);
        let baseline = layout::layout(&demo.tree, size, dpi);
        assert_eq!(hidden.main_left_px, 0);
        assert_eq!(hidden.sidebar, Rect::new(0, 0, 0, 0));
        assert_eq!(hidden.splitter, hidden.sidebar);
        assert!(baseline.get(demo.sidebar).is_none());
        assert!(baseline.get(demo.splitter).is_none());
        assert_eq!(baseline.get(demo.content).unwrap().left, 0);
        assert_eq!(baseline.get(demo.status).unwrap().left, 0);
        assert_eq!(baseline.get(demo.toolbar).unwrap().left, 0);
        for width in [DEFAULT_WIDTH, 213.25, MAX_WIDTH] {
            demo.set_sidebar(Some(width));
            let rects = layout::layout(&demo.tree, size, dpi);
            let columns = ShellColumns::compute(size.0, size.1, dpi, Some(width));
            assert_eq!(rects.get(demo.sidebar), Some(columns.sidebar));
            assert_eq!(rects.get(demo.splitter), Some(columns.splitter));
            for id in [demo.content, demo.status, demo.toolbar] {
                let rect = rects.get(id).unwrap();
                assert_eq!(rect.left, columns.main_left_px);
                assert_eq!(rect.right, baseline.get(id).unwrap().right);
            }
            assert_eq!(
                rects.get(demo.back).unwrap().left,
                ((width + SPLITTER + 8.0) * dpi as f32 / 96.0).round() as i32,
            );
        }
        demo.set_sidebar(None);
        demo.resize(size, dpi);
        for id in [demo.content, demo.status, demo.toolbar] {
            assert_eq!(demo.rects.get(id), baseline.get(id));
        }
    }
}

#[test]
fn fixed_bars_and_groups_hit_only_when_shown() {
    use SideHit::*;
    let open = SidebarLayout::compute(200.0, 240.0, 0.0, true, ALL, 2);
    assert_eq!(open.hit(5.0, 12.0), Some(Home));
    assert_eq!(open.hit(3.0, 12.0), None);
    assert_eq!(open.hit(10.0, 48.0), None);
    assert_eq!(open.hit(10.0, 49.0), Some(GroupToggle));
    assert_eq!(open.hit(10.0, 73.0), Some(Drive(0)));
    assert_eq!(open.hit(10.0, 99.0), Some(Drive(1)));
    assert_eq!(open.hit(10.0, 125.0), None);
    assert_eq!(open.hit(10.0, 150.0), Some(Bin));
    assert_eq!(open.hit(10.0, 212.0), Some(Help));
    assert_eq!(open.hit(42.0, 212.0), Some(Log));
    assert_eq!(open.hit(74.0, 212.0), Some(Workspace));

    let closed = SidebarLayout::compute(200.0, 240.0, 0.0, false, ALL, 2);
    assert_eq!(closed.hit(10.0, 73.0), None);
    assert_eq!(closed.hit(10.0, 98.0), Some(Bin));
    for show in [
        Show { home: false, ..ALL },
        Show {
            home: false,
            drives: false,
            ..ALL
        },
        Show {
            home: false,
            bin: false,
            ..ALL
        },
    ] {
        let layout = SidebarLayout::compute(200.0, 240.0, 0.0, true, show, 1);
        assert_eq!(layout.header_line, None);
        assert_eq!(
            layout.hit(10.0, 0.0),
            Some(if show.drives { GroupToggle } else { Bin })
        );
        assert_eq!(
            layout.hit(10.0, 76.0),
            show.bin.then_some(Bin).filter(|_| show.drives)
        );
    }
}

#[test]
fn viewport_clips_hit_and_scroll_survives_drive_changes() {
    use SideHit::*;
    let layout = |scroll, count| SidebarLayout::compute(200.0, 160.0, scroll, true, ALL, count);
    let old = layout(70.0, 6);
    assert_eq!(old.scroll, 70.0);
    assert_eq!(old.hit(10.0, 48.0), None);
    assert_eq!(old.hit(10.0, 49.0), Some(Drive(1)));
    assert_eq!(old.hit(10.0, 127.0), None);
    assert_eq!(old.hit(10.0, 132.0), Some(Help));
    assert_eq!(old.hit(42.0, 132.0), Some(Log));
    assert_eq!(keep_scroll(old.scroll, &layout(0.0, 7)), 70.0);
    let removed = layout(0.0, 1);
    assert_eq!(keep_scroll(old.scroll, &removed), 33.0);
    assert_eq!(layout(999.0, 1).scroll, removed.max_scroll);
}

#[test]
fn device_debounce_restarts_and_window_timer_can_fire_early_once() {
    let mut debounce = Debounce::default();
    assert!(!debounce.fire(1000));
    assert_eq!(debounce.signal(100), 1100);
    assert_eq!(debounce.signal(200), 1200);
    assert!(!debounce.fire(1199));
    assert!(debounce.fire(1200));
    assert!(!debounce.fire(1300));
    debounce.signal(1500);
    assert!(!debounce.fire(2499));
    assert!(debounce.fire_timer());
    assert!(!debounce.fire_timer());
}

#[test]
fn drive_poll_compares_to_the_enumerated_mask() {
    let mut mask = DriveMask::new(4);
    assert!(!mask.changed(4));
    assert!(mask.changed(12));
    assert!(!mask.changed(12));
    assert!(mask.changed(4));
}

#[test]
fn bin_badge_distinguishes_positive_counts_only() {
    for count in [None, Some(0)] {
        assert_eq!(badge_text(count), None);
        assert!(!bin_full(count));
        assert_eq!(bin_glyph(count), 0xE74D);
    }
    assert_eq!(badge_text(Some(1000)).as_deref(), Some("1000"));
    assert!(bin_full(Some(1000)));
    assert_eq!(bin_glyph(Some(1000)), 0xE74D);
}

#[test]
fn bin_drop_queues_recycle_job_only_for_nonempty_paths() {
    assert!(bin_drop_spec(Vec::new()).is_none());
    let files = vec![PathBuf::from("a"), PathBuf::from("b")];
    assert!(matches!(
        bin_drop_spec(files.clone()),
        Some(JobSpec::Delete { paths, recycle: true }) if paths == files
    ));
}

#[test]
fn colour_dots_are_fixed_and_categories_scroll_between_favorites_and_drives() {
    let show = Show {
        dots: true,
        color_labels: true,
        favorites: Some(1),
        ..ALL
    };
    let layout = SidebarLayout::compute(200., 640., 0., true, show, 1);
    for i in 0..8 {
        assert_eq!(
            layout.hit(i as f32 * 25. + 12., 55.),
            Some(SideHit::TagDot(i))
        );
    }
    let hit_center = |h| {
        let [l, t, r, b] = layout.rect(h).unwrap();
        layout.hit((l + r) / 2., (t + b) / 2.)
    };
    for h in [
        SideHit::Favorite(0),
        SideHit::ColorLabelsToggle,
        SideHit::ColorLabel(6),
        SideHit::GroupToggle,
    ] {
        assert_eq!(hit_center(h), Some(h));
    }
    assert!(
        layout.rect(SideHit::ColorLabel(6)).unwrap()[3]
            <= layout.rect(SideHit::GroupToggle).unwrap()[1]
    );
    let collapsed = SidebarLayout::compute(
        200.,
        200.,
        100.,
        true,
        Show {
            labels_expanded: false,
            home: false,
            ..show
        },
        1,
    );
    assert!(collapsed.rect(SideHit::TagDot(0)).is_none());
    assert!(collapsed.rect(SideHit::ColorLabel(0)).is_none());
}

const FULL: Show = Show {
    dots: true,
    favorites: Some(2),
    color_labels: true,
    cloud: Some(1),
    network: Some(1),
    ..ALL
};

#[test]
fn sidebar_order_original_rectangles() {
    use SideHit::*;
    let l = SidebarLayout::compute(200., 800., 0., true, FULL, 2);
    for (hit, y, b) in [
        (Home, 12., 40.),
        (FavoritesCaption, 73., 97.),
        (Favorite(0), 97., 123.),
        (Favorite(1), 123., 149.),
        (ColorLabelsToggle, 150., 174.),
        (ColorLabel(0), 174., 200.),
        (ColorLabel(6), 330., 356.),
        (GroupToggle, 356., 380.),
        (Drive(0), 380., 406.),
        (Drive(1), 406., 432.),
        (CloudToggle, 432., 456.),
        (Cloud(0), 456., 482.),
        (NetworkCaption, 482., 506.),
        (Network(0), 506., 532.),
        (Bin, 557., 593.),
    ] {
        assert_eq!(l.rect(hit), Some([4., y, 196., b]), "{hit:?}");
    }
    assert_eq!(l.rect(TagDot(3)), Some([75., 42., 100., 68.]));
    assert_eq!(l.rect(Settings), Some([164., 772., 192., 796.]));
}

#[test]
fn sidebar_order_all_permutations_hit_and_extent() {
    use Section::*;
    fn check(mut order: [Section; 5], start: usize) -> usize {
        if start < 5 {
            let mut n = 0;
            for i in start..5 {
                order.swap(i, start);
                n += check(order, start + 1);
                order.swap(i, start);
            }
            return n;
        }
        for mask in [31, 0, 1, 2, 4, 8, 16, 21, 10, 23, 27, 29, 30] {
            for open in [true, false] {
                let show = Show {
                    sections: order,
                    labels: [5, 3, 1, 4, 2, 6, 0],
                    favorites: (mask & 1 != 0).then_some(2),
                    color_labels: mask & 2 != 0,
                    drives: mask & 4 != 0,
                    cloud: (mask & 8 != 0).then_some(1),
                    network: (mask & 16 != 0).then_some(1),
                    labels_expanded: open,
                    cloud_expanded: open,
                    network_expanded: open,
                    ..FULL
                };
                for scale in [1., 1.25, 29. / 26.] {
                    for scroll in [0., 57., 1000.] {
                        let layout = |sections| {
                            SidebarLayout::compute_scaled(
                                200.,
                                325.,
                                scroll,
                                open,
                                Show { sections, ..show },
                                2,
                                scale,
                            )
                        };
                        let l = layout(order);
                        let default = layout(Section::ALL);
                        assert_eq!(l.max_scroll, default.max_scroll);
                        assert_eq!(l.rect(SideHit::Bin), default.rect(SideHit::Bin));
                        let mut bottom = l.viewport[1] - l.scroll;
                        let mut verify = |h| {
                            let r = l.rect(h).unwrap();
                            assert!(
                                r[1] >= bottom,
                                "{h:?} {r:?} after {bottom} at {scale}x scroll {scroll}"
                            );
                            bottom = r[3];
                            if let Some([_, t, _, b]) = l.visible_rect(h) {
                                assert_eq!(l.hit(20., (t + b) * 0.5), Some(h));
                            }
                        };
                        for s in order {
                            let (bit, count) = match s {
                                Favorites => (1, 2),
                                Labels => (2, 7),
                                Drives => (4, 2),
                                Cloud => (8, 1),
                                Network => (16, 1),
                            };
                            if mask & bit == 0 {
                                assert!(l.rect(s.header()).is_none());
                                continue;
                            }
                            verify(s.header());
                            for i in 0..count {
                                let h = s.item(if s == Labels {
                                    show.labels[i] as usize
                                } else {
                                    i
                                });
                                if open || s == Favorites {
                                    verify(h);
                                } else {
                                    assert!(l.rect(h).is_none());
                                }
                            }
                        }
                        verify(SideHit::Bin);
                    }
                }
            }
        }
        1
    }
    assert_eq!(check(Section::ALL, 0), 120);
}

#[test]
fn sidebar_insertion_line_stays_visible_at_viewport_edges() {
    let layout = SidebarLayout::compute(200., 220., 0., true, FULL, 2);
    let [_, top, _, bottom] = layout.viewport;
    let y = |line| layout.insertion_line_y(line);
    for offset in [-0.5, 0., 0.5] {
        assert_eq!(y(top + offset), top + 1.);
        assert_eq!(y(bottom - offset), bottom - 1.);
    }
    let middle = (top + bottom) * 0.5;
    assert_eq!(y(middle), middle);
    for line in [top - 1., bottom + 1., top - 20., bottom + 20.] {
        assert_eq!(y(line), line);
    }
}

#[test]
fn sidebar_order_drop_slots_and_dead_zones() {
    use Section::*;
    let l = SidebarLayout::compute(200., 800., 0., true, FULL, 2);
    assert_eq!(l.block(Labels), Some([4., 149., 196., 356.]));
    assert_eq!(l.section_slot(Cloud, 90.), Some((0, 73.)));
    assert_eq!(l.section_slot(Cloud, 130.), Some((1, 149.)));
    assert_eq!(l.section_slot(Cloud, 580.), Some((5, 532.)));
    assert_eq!(l.section_slot(Cloud, 445.), None);
    assert_eq!(l.section_slot(Cloud, 46.), None);
    assert_eq!(l.section_slot(Cloud, 780.), None);
    let clipped = SidebarLayout::compute(200., 220., 0., true, FULL, 2);
    assert_eq!(clipped.item_slot(Labels, 7, 0, 300.), None);
    assert_eq!(l.section_slot(Cloud, 475.), None);
    assert_eq!(l.item_slot(Drives, 2, 1, 360.), Some((0, 380.)));
    assert_eq!(l.item_slot(Drives, 2, 0, 444.), Some((2, 432.)));
    for y in [350., 390., 404., 446., 560.] {
        assert_eq!(l.item_slot(Drives, 2, 0, y), None);
    }
    for p in [
        [-1., 150.],
        [200., 150.],
        [50., 30.],
        [50., 60.],
        [50., 780.],
    ] {
        assert!(!l.in_viewport(p));
    }
}
