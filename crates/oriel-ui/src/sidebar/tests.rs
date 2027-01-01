use super::*;
use crate::{demo::Demo, layout};

/// Groups that hold only their own entries. The tests for mixed groups list
/// their rows themselves.
#[derive(Clone, Copy)]
struct Sidebar {
    show: Show,
    order: [Section; 5],
    labels: [usize; 7],
    favorites: usize,
    drives: usize,
    cloud: usize,
    network: usize,
}

impl Sidebar {
    fn entries(&self, section: Section) -> Vec<SideHit> {
        let indices = match section {
            Section::Labels => self.labels.to_vec(),
            Section::Favorites => (0..self.favorites).collect(),
            Section::Drives => (0..self.drives).collect(),
            Section::Cloud => (0..self.cloud).collect(),
            Section::Network => (0..self.network).collect(),
        };
        let indices = indices.into_iter();
        indices.map(|i| SideHit::entry(section, i)).collect()
    }
    fn groups(&self) -> Vec<Group> {
        let shown = self.order.into_iter().filter(|&s| self.show.entries_of(s));
        shown
            .map(|section| group(section, self.show.expanded(section), &self.entries(section)))
            .collect()
    }
    fn layout(&self, height: f32, scroll: f32) -> SidebarLayout {
        SidebarLayout::compute(200., height, scroll, self.show, &self.groups())
    }
    fn rail(&self, width: f32, height: f32, scroll: f32, scale: f32) -> SidebarLayout {
        SidebarLayout::rail(width, height, scroll, self.show, &self.groups(), scale)
    }
}

fn group(section: Section, expanded: bool, entries: &[SideHit]) -> Group {
    let rows = entries.iter().map(|&hit| GroupRow { hit, nested: false });
    Group {
        section,
        expanded,
        rows: rows.collect(),
    }
}

/// Only the drives, the home row and the bin.
const DRIVES: Sidebar = Sidebar {
    show: Show {
        home: true,
        dots: false,
        bin: true,
        favorites: false,
        color_labels: false,
        drives: true,
        cloud: false,
        network: false,
        labels_expanded: true,
        drives_expanded: true,
        cloud_expanded: true,
        network_expanded: true,
    },
    order: Section::ALL,
    labels: [0, 1, 2, 3, 4, 5, 6],
    favorites: 2,
    drives: 2,
    cloud: 1,
    network: 1,
};

const FULL: Sidebar = Sidebar {
    show: Show {
        dots: true,
        favorites: true,
        color_labels: true,
        cloud: true,
        network: true,
        ..DRIVES.show
    },
    ..DRIVES
};

#[test]
fn network_group_collapses_without_hittable_hidden_rows() {
    let mut side = DRIVES;
    side.show.network = true;
    side.network = 2;
    let expanded = side.layout(600., 0.);
    side.show.network_expanded = false;
    let collapsed = side.layout(600., 0.);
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
    let mut side = DRIVES;
    side.show.cloud = true;
    side.show.network = true;
    side.cloud = 2;
    let layout = side.layout(600., 0.);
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

    let mut collapsed = side;
    collapsed.show.cloud_expanded = false;
    let collapsed = collapsed.layout(600., 0.);
    assert!(collapsed.rect(SideHit::CloudToggle).is_some());
    assert!(collapsed.rect(SideHit::Cloud(0)).is_none());
    assert_eq!(
        layout.rect(SideHit::NetworkCaption).unwrap()[1]
            - collapsed.rect(SideHit::NetworkCaption).unwrap()[1],
        52.
    );

    side.drives = 12;
    let scrolled = side.layout(210., 10000.);
    assert!(scrolled.max_scroll > 0.);
    let hits = [SideHit::CloudToggle, SideHit::Cloud(0), SideHit::Network(0)];
    let in_sight = hits.map(|hit| {
        let [_, t, _, b] = scrolled.visible_rect(hit)?;
        assert_eq!(scrolled.hit(20., (t + b) / 2.), Some(hit));
        Some(hit)
    });
    assert_eq!(in_sight, [None, None, Some(SideHit::Network(0))]);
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
    let mut side = DRIVES;
    let open = side.layout(240., 0.);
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

    side.show.drives_expanded = false;
    let closed = side.layout(240., 0.);
    assert_eq!(closed.hit(10.0, 73.0), None);
    assert_eq!(closed.hit(10.0, 98.0), Some(Bin));

    side.show.drives_expanded = true;
    side.show.home = false;
    side.drives = 1;
    for (drives, bin) in [(true, true), (false, true), (true, false)] {
        side.show.drives = drives;
        side.show.bin = bin;
        let layout = side.layout(240., 0.);
        assert_eq!(layout.header_line, None);
        assert_eq!(
            layout.hit(10.0, 0.0),
            Some(if drives { GroupToggle } else { Bin })
        );
        assert_eq!(layout.hit(10.0, 76.0), (bin && drives).then_some(Bin));
    }
}

#[test]
fn viewport_clips_hit_and_scroll_survives_drive_changes() {
    use SideHit::*;
    let layout = |scroll, drives| Sidebar { drives, ..DRIVES }.layout(160., scroll);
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
    let mut side = Sidebar {
        favorites: 1,
        drives: 1,
        ..FULL
    };
    side.show.cloud = false;
    side.show.network = false;
    let layout = side.layout(640., 0.);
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
    side.show.labels_expanded = false;
    side.show.home = false;
    let collapsed = side.layout(200., 100.);
    assert!(collapsed.rect(SideHit::TagDot(0)).is_none());
    assert!(collapsed.rect(SideHit::ColorLabel(0)).is_none());
}

#[test]
fn sidebar_order_original_rectangles() {
    use SideHit::*;
    let l = FULL.layout(800., 0.);
    assert_eq!(l.rect(Home), Some([4., 12., 164., 40.]));
    assert_eq!(l.rect(Toggle), Some([168., 12., 196., 40.]));
    for (hit, y, b) in [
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
    let [left, top, right, bottom] = l.rect(TagDot(3)).unwrap();
    assert_eq!([top, bottom], [42., 68.]);
    assert_eq!(l.hit((left + right) / 2., 55.), Some(TagDot(3)));
    assert_eq!(l.rect(Settings), Some([164., 772., 192., 796.]));
}

/// Rows follow each other without overlapping, answer clicks, and take the same
/// room in any order.
fn check_rows(side: &Sidebar, scroll: f32, scale: f32) {
    let layout = |side: &Sidebar| {
        let groups = side.groups();
        SidebarLayout::compute_scaled(200., 325., scroll, side.show, &groups, scale)
    };
    let l = layout(side);
    let default = layout(&Sidebar {
        order: Section::ALL,
        ..*side
    });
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
    for section in side.order {
        if !side.show.entries_of(section) {
            assert!(l.rect(SideHit::header(section)).is_none());
            continue;
        }
        verify(SideHit::header(section));
        for entry in side.entries(section) {
            if side.show.expanded(section) {
                verify(entry);
            } else {
                assert!(l.rect(entry).is_none());
            }
        }
    }
    verify(SideHit::Bin);
}

#[test]
fn sidebar_order_all_permutations_hit_and_extent() {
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
                    favorites: mask & 1 != 0,
                    color_labels: mask & 2 != 0,
                    drives: mask & 4 != 0,
                    cloud: mask & 8 != 0,
                    network: mask & 16 != 0,
                    labels_expanded: open,
                    drives_expanded: open,
                    cloud_expanded: open,
                    network_expanded: open,
                    ..FULL.show
                };
                let side = Sidebar {
                    show,
                    order,
                    labels: [5, 3, 1, 4, 2, 6, 0],
                    ..FULL
                };
                for scale in [1., 1.25, 29. / 26.] {
                    for scroll in [0., 57., 1000.] {
                        check_rows(&side, scroll, scale);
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
    let layout = FULL.layout(220., 0.);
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
    use SideHit::{ColorLabel, Drive};
    let l = FULL.layout(800., 0.);
    assert_eq!(l.group_rect(Labels), Some([4., 149., 196., 356.]));
    assert_eq!(l.section_slot(Cloud, 90.), Some((Some(Favorites), 73.)));
    assert_eq!(l.section_slot(Cloud, 130.), Some((Some(Labels), 149.)));
    assert_eq!(l.section_slot(Cloud, 580.), Some((None, 532.)));
    assert_eq!(l.section_slot(Cloud, 445.), None);
    assert_eq!(l.section_slot(Cloud, 46.), None);
    assert_eq!(l.section_slot(Cloud, 780.), None);
    assert_eq!(l.section_slot(Cloud, 475.), None);
    let clipped = FULL.layout(220., 0.);
    assert_eq!(clipped.entry_slot(ColorLabel(0), 300.), None);

    let slot = |section, after, line| {
        Some(EntrySlot {
            section,
            after,
            line,
        })
    };
    // The upper half of a caption still belongs to the group above it.
    let last_label = Some(ColorLabel(6));
    assert_eq!(l.entry_slot(Drive(1), 360.), slot(Labels, last_label, 356.));
    assert_eq!(l.entry_slot(Drive(1), 370.), slot(Drives, None, 380.));
    assert_eq!(
        l.entry_slot(Drive(0), 440.),
        slot(Drives, Some(Drive(1)), 432.)
    );
    for y in [370., 390., 404., 560.] {
        assert_eq!(l.entry_slot(Drive(0), y), None, "{y}");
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

#[test]
fn sidebar_button_wins_over_home_even_at_large_font_scale() {
    for home in [true, false] {
        for scale in [1., 1.5, 2.] {
            let mut side = Sidebar {
                drives: 3,
                ..DRIVES
            };
            side.show.home = home;
            let groups = side.groups();
            let l = SidebarLayout::compute_scaled(150., 520., 0., side.show, &groups, scale);
            let [x, y, _, b] = l.visible_rect(SideHit::Toggle).unwrap();
            assert_eq!(l.hit(x + 1., y + 1.), Some(SideHit::Toggle));
            assert!(b <= l.viewport[1]);
            assert!(l.rect(SideHit::Home).is_none_or(|r| r[2] <= x));
            assert!(SideHit::Toggle.section().is_none());
        }
    }
}

fn rail_sidebar() -> Sidebar {
    let mut side = Sidebar {
        order: [
            Section::Cloud,
            Section::Labels,
            Section::Network,
            Section::Favorites,
            Section::Drives,
        ],
        favorites: 3,
        network: 2,
        ..FULL
    };
    side.show.cloud_expanded = false;
    side.show.labels_expanded = false;
    side
}

fn visible(l: &SidebarLayout) -> Vec<SideHit> {
    l.visible_rows().map(|row| row.hit).collect()
}

#[test]
fn imp071_rail_buttons_follow_the_tab_and_address_rows() {
    let custom = SidebarLayout::rail_for_rows(RAIL, 600., 0., FULL.show, &[], 1., [42., 80.]);
    assert_eq!(custom.rect(SideHit::Toggle), Some([14., 7., 42., 35.]));
    assert_eq!(custom.rect(SideHit::Home), Some([14., 47., 42., 75.]));
    assert_eq!(custom.header_line, Some(80.));
    for dpi in [96, 120, 144, 192] {
        let ui = Demo::new((1400, 900), dpi);
        let address = ui.rects.get(ui.toolbar).unwrap();
        let scale = dpi as f32 / 96.;
        for font_scale in [1., 1.25] {
            let rail = FULL.rail(RAIL, 600., 0., font_scale);
            for (hit, center) in [
                (SideHit::Toggle, address.top),
                (SideHit::Home, address.top + address.bottom),
            ] {
                let [l, t, r, b] = rail.visible_rect(hit).unwrap();
                assert_eq!([r - l, b - t], [28., 28.]);
                assert_eq!(l + r, RAIL);
                assert_eq!((t + b) * scale, center as f32);
                assert_eq!(rail.hit(RAIL / 2., (t + b) / 2.), Some(hit));
            }
            assert_eq!(rail.header_line, Some(address.bottom as f32 / scale));
            assert!(rail.rail_lines().all(|y| y > rail.viewport[1]));
        }
    }
    let mut hidden = FULL;
    hidden.show.home = false;
    assert!(hidden
        .rail(RAIL, 600., 0., 1.)
        .rect(SideHit::Home)
        .is_none());
}

#[test]
fn imp071_dots_keep_the_same_outer_padding_for_different_counts() {
    for width in [MIN_WIDTH, DEFAULT_WIDTH, MAX_WIDTH] {
        for count in [0, 1, 2, 5, 7, 8] {
            assert!(dot_position(width, count, count).is_none());
            for i in 0..count {
                let (x, step) = dot_position(width, count, i).unwrap();
                let (mirror, _) = dot_position(width, count, count - 1 - i).unwrap();
                assert!((x + mirror - width - SPLITTER).abs() < 0.001);
                if count > 1 {
                    assert!((x - i as f32 * step - 6. - 12.).abs() < 0.001);
                    assert!(step > 12.);
                }
            }
        }
    }
}

#[test]
fn imp071_dots_center_on_the_visible_panel_including_the_splitter() {
    for width in [MIN_WIDTH, 201., MAX_WIDTH] {
        let layout = SidebarLayout::compute(width, 600., 0., FULL.show, &[]);
        let centers: Vec<_> = (0..oriel_core::tags::DOT_COLORS.len())
            .map(|index| {
                let hit = SideHit::TagDot(index);
                let [l, _, r, _] = layout.visible_rect(hit).unwrap();
                let center = (l + r) / 2.;
                assert_eq!(layout.hit(center, 55.), Some(hit));
                center
            })
            .collect();
        assert!((centers[0] + centers.last().unwrap() - width - SPLITTER).abs() < 0.001);
        for three in centers.windows(3) {
            assert!((three[0] + three[2] - 2. * three[1]).abs() < 0.001);
        }
    }
}

#[test]
fn rail_lists_only_its_groups_in_saved_order_even_when_collapsed() {
    use SideHit::*;
    let side = rail_sidebar();
    let mut groups = side.groups();
    // The second favorite is a folder inside the first, which the rail leaves out.
    let favorites = groups.iter_mut().find(|g| g.section == Section::Favorites);
    favorites.unwrap().rows[1].nested = true;
    let l = SidebarLayout::rail(RAIL, 600., 0., side.show, &groups, 1.);
    let rows = visible(&l);
    assert_eq!(
        rows,
        [
            Cloud(0),
            ColorLabel(0),
            ColorLabel(1),
            ColorLabel(2),
            ColorLabel(3),
            ColorLabel(4),
            ColorLabel(5),
            ColorLabel(6),
            Favorite(0),
            Favorite(2),
            Drive(0),
            Drive(1),
        ]
    );
    assert_eq!(l.rail_lines().count(), 3);
    for hit in [
        TagDot(0),
        ColorLabelsToggle,
        FavoritesCaption,
        Favorite(1),
        GroupToggle,
        CloudToggle,
        NetworkCaption,
        Network(0),
        Help,
        Log,
        Workspace,
    ] {
        assert_eq!(l.rect(hit), None, "{hit:?}");
    }
    for hit in rows.into_iter().chain([Toggle, Home, Bin, Settings]) {
        let [left, t, r, b] = l.visible_rect(hit).unwrap();
        assert!(left >= 8. && r <= RAIL);
        assert_eq!(l.hit((left + r) * 0.5, (t + b) * 0.5), Some(hit));
    }
    assert!(l.rect(Home).unwrap()[3] < l.header_line.unwrap());

    let mut hidden = side;
    hidden.show.favorites = false;
    hidden.show.color_labels = false;
    hidden.show.drives = false;
    hidden.show.bin = false;
    let l = hidden.rail(RAIL, 600., 0., 1.);
    assert_eq!(visible(&l), [Cloud(0)]);
    assert_eq!((l.rail_lines().count(), l.rect(Bin)), (0, None));
}

#[test]
fn rail_scrolls_its_rows_and_keeps_bin_and_settings_fixed() {
    use SideHit::*;
    for scale in [1., 1.25] {
        let side = Sidebar {
            drives: 8,
            ..rail_sidebar()
        };
        let layout = |scroll| side.rail(RAIL, 400., scroll, scale);
        let (top, end) = (layout(0.), layout(f32::MAX));
        assert!(top.max_scroll > 0.);
        assert_eq!(end.scroll, end.max_scroll);
        assert_eq!(top.visible_rect(Drive(7)), None);
        assert_eq!(end.visible_rect(Cloud(0)), None);
        let last = end.visible_rect(Drive(7)).unwrap();
        assert!((last[3] - end.viewport[3]).abs() < 0.01);
        for hit in [Toggle, Bin, Settings] {
            assert_eq!(top.rect(hit), end.rect(hit));
        }
        let (bin, settings) = (end.rect(Bin).unwrap(), end.rect(Settings).unwrap());
        assert!(end.viewport[3] <= bin[1] && bin[3] <= settings[1] && settings[3] <= 400.);
        // A clipped row never answers for the fixed area below it.
        assert_eq!(top.hit(28., bin[1] + 1.), Some(Bin));
    }
}

#[test]
fn rail_and_slid_out_panel_share_vertical_bounds_left_edges_and_icon_center_hits() {
    use SideHit::*;
    let side = Sidebar {
        drives: 6,
        ..rail_sidebar()
    };
    for scale in [1., 29. / 26., 31. / 26.] {
        for scroll in [0., 45., f32::MAX] {
            for panel_width in [DEFAULT_WIDTH, MAX_WIDTH] {
                let rail = side.rail(RAIL, 460., scroll, scale);
                let panel = side.rail(panel_width, 460., scroll, scale);

                let rows: Vec<_> = rail.rows().collect();
                assert!(rows.iter().any(|h| matches!(h, ColorLabel(_))));
                assert_eq!(rows, panel.rows().collect::<Vec<_>>());
                assert_eq!(
                    rail.rail_lines().collect::<Vec<_>>(),
                    panel.rail_lines().collect::<Vec<_>>(),
                );
                assert_eq!(rail.header_line, panel.header_line);
                assert_eq!(rail.group_line, panel.group_line);
                assert_eq!(rail.bottom_line, panel.bottom_line);
                assert_eq!(rail.scroll, panel.scroll);
                assert_eq!(rail.max_scroll, panel.max_scroll);

                for hit in rows.into_iter().chain([Toggle, Bin, Settings]) {
                    let [rl, rt, rr, rb] = rail.rect(hit).unwrap();
                    let [pl, pt, pr, pb] = panel.rect(hit).unwrap();
                    assert_eq!([rl, rt, rb], [pl, pt, pb], "{hit:?} at {scale}x");
                    if hit == Toggle {
                        assert_eq!(rr, pr, "top toggle button must stay fixed");
                    } else {
                        let expected = match hit {
                            ColorLabel(_) => RAIL_LABEL_ROW * scale,
                            _ => RAIL_ROW * scale,
                        };
                        assert!((rb - rt - expected).abs() < 0.01, "{hit:?} at {scale}x");
                        assert_eq!(rr, RAIL - 8.);
                        assert_eq!(pr, panel_width - 8.);
                    }

                    assert_eq!(
                        rail.visible_rect(hit).map(|[l, t, _, b]| [l, t, b]),
                        panel.visible_rect(hit).map(|[l, t, _, b]| [l, t, b]),
                        "{hit:?} visible bounds at {scale}x",
                    );
                    if let Some([_, vt, _, vb]) = rail.visible_rect(hit) {
                        let y = (vt + vb) * 0.5;
                        assert_eq!(rail.hit(RAIL * 0.5, y), Some(hit));
                        assert_eq!(panel.hit(RAIL * 0.5, y), Some(hit));
                        if hit != Toggle {
                            assert_eq!(rail.hit(RAIL + 20., y), None);
                            assert_eq!(panel.hit(RAIL + 20., y), Some(hit));
                        }
                    }
                }
            }
        }
    }
}

/// C: and the red label are listed with the favorites, one of which is open. The
/// labels are collapsed, and the only favorite among the drives comes first.
fn mixed_groups() -> Vec<Group> {
    use SideHit::*;
    let mut favorites = group(
        Section::Favorites,
        true,
        &[
            Favorite(0),
            Favorite(1),
            Favorite(2),
            Drive(0),
            ColorLabel(0),
        ],
    );
    // Two folders inside the first favorite.
    favorites.rows[1].nested = true;
    favorites.rows[2].nested = true;
    vec![
        favorites,
        group(Section::Labels, false, &[ColorLabel(1), Cloud(0)]),
        group(Section::Drives, true, &[Favorite(3), Drive(1)]),
    ]
}

#[test]
fn mixed_groups_list_every_row_once_and_hide_guests_of_a_collapsed_group() {
    use SideHit::*;
    let l = SidebarLayout::compute(200., 800., 0., FULL.show, &mixed_groups());
    let expected = [
        (FavoritesCaption, 73., Section::Favorites),
        (Favorite(0), 97., Section::Favorites),
        (Favorite(1), 123., Section::Favorites),
        (Favorite(2), 149., Section::Favorites),
        (Drive(0), 175., Section::Favorites),
        (ColorLabel(0), 201., Section::Favorites),
        (ColorLabelsToggle, 228., Section::Labels),
        (GroupToggle, 252., Section::Drives),
        (Favorite(3), 276., Section::Drives),
        (Drive(1), 302., Section::Drives),
    ];
    let rows: Vec<_> = l
        .visible_rows()
        .map(|row| (row.hit, row.rect[1], row.group))
        .collect();
    assert_eq!(rows, expected);
    for (hit, top, _) in expected {
        assert_eq!(l.hit(20., top + 12.), Some(hit));
        assert_eq!(l.rect(hit).unwrap()[1], top);
    }
    for hit in [ColorLabel(1), Cloud(0), CloudToggle] {
        assert_eq!(l.rect(hit), None, "{hit:?}");
    }
    assert_eq!(
        l.group_rect(Section::Favorites),
        Some([4., 73., 196., 227.])
    );
    assert_eq!(l.rect(Bin).unwrap()[1], 353.);
}

#[test]
fn rail_shows_guests_in_their_new_group_even_when_it_is_collapsed() {
    use SideHit::*;
    let l = SidebarLayout::rail(RAIL, 800., 0., FULL.show, &mixed_groups(), 1.);
    assert_eq!(
        visible(&l),
        [
            Favorite(0),
            Drive(0),
            ColorLabel(0),
            ColorLabel(1),
            Cloud(0),
            Favorite(3),
            Drive(1),
        ]
    );
    assert_eq!(l.rail_lines().count(), 2);
    let labels = [group(Section::Favorites, true, &[ColorLabel(0)])];
    let l = SidebarLayout::rail(RAIL, 800., 0., FULL.show, &labels, 1.);
    assert_eq!(
        (visible(&l), l.rail_lines().count()),
        (vec![ColorLabel(0)], 0)
    );
    let network = [group(Section::Network, true, &[Network(0)])];
    let l = SidebarLayout::rail(RAIL, 800., 0., FULL.show, &network, 1.);
    assert_eq!((visible(&l), l.rail_lines().count()), (Vec::new(), 0));
}

#[test]
fn rail_mixes_label_and_icon_row_heights_without_gaps_and_scrolls_to_end() {
    use SideHit::*;
    let groups = [
        group(
            Section::Favorites,
            true,
            &[Favorite(0), ColorLabel(0), Drive(0), ColorLabel(1)],
        ),
        group(
            Section::Labels,
            false,
            &[ColorLabel(2), Drive(1), ColorLabel(3), Cloud(0)],
        ),
    ];
    for scale in [1., 1.25] {
        let tall = SidebarLayout::rail(RAIL, 700., 0., FULL.show, &groups, scale);
        let rows: Vec<_> = tall.visible_rows().collect();
        assert_eq!(rows.len(), 8);
        for (i, row) in rows.iter().enumerate() {
            let expected = match row.hit {
                ColorLabel(_) => RAIL_LABEL_ROW * scale,
                _ => RAIL_ROW * scale,
            };
            let [_, top, _, bottom] = row.rect;
            assert!((bottom - top - expected).abs() < 1e-4, "{:?}", row.hit);
            for y in [top + 0.5, (top + bottom) * 0.5, bottom - 0.5] {
                assert_eq!(tall.hit(RAIL * 0.5, y), Some(row.hit));
            }
            if let Some(next) = rows.get(i + 1) {
                if row.group == next.group {
                    assert!((next.rect[1] - bottom).abs() < 1e-4, "gap or overlap");
                } else {
                    assert!((next.rect[1] - (bottom + 10.)).abs() < 1e-4);
                    assert_eq!(tall.hit(RAIL * 0.5, bottom + 5.), None);
                }
            }
        }
        let lines: Vec<_> = tall.rail_lines().collect();
        assert_eq!(lines, [rows[3].rect[3] + 5.]);

        let end = SidebarLayout::rail(RAIL, 260., f32::MAX, FULL.show, &groups, scale);
        assert!(end.max_scroll > 0. && end.scroll == end.max_scroll);
        assert_eq!(end.visible_rect(Favorite(0)), None);
        let last = end.visible_rect(Cloud(0)).unwrap();
        assert!((last[3] - end.viewport[3]).abs() < 0.01);
        assert_eq!(
            end.hit(RAIL * 0.5, (last[1] + last[3]) * 0.5),
            Some(Cloud(0))
        );
        let bin = end.visible_rect(Bin).unwrap();
        assert!(end.viewport[3] <= bin[1]);
        assert_eq!(end.hit(RAIL * 0.5, (bin[1] + bin[3]) * 0.5), Some(Bin));
    }
}

#[test]
fn entries_land_in_the_nearest_gap_but_never_in_a_subtree_or_a_collapsed_group() {
    use SideHit::*;
    const UPPER: f32 = 0.2;
    const LOWER: f32 = 0.8;
    let start = Some((Section::Favorites, None));
    let favorites = |after| Some((Section::Favorites, Some(after)));
    let drives = |after| Some((Section::Drives, after));
    // What is dragged, over which row and which half of it, and where it lands.
    let cases = [
        (Drive(1), FavoritesCaption, UPPER, None),
        (Drive(1), FavoritesCaption, LOWER, start),
        (Drive(1), Favorite(0), UPPER, start),
        (Drive(1), Favorite(0), LOWER, favorites(Favorite(0))),
        (Drive(1), Favorite(1), UPPER, favorites(Favorite(0))),
        (Drive(1), Favorite(2), LOWER, favorites(Favorite(0))),
        (Drive(1), Drive(0), UPPER, favorites(Favorite(0))),
        (Drive(1), Drive(0), LOWER, favorites(Drive(0))),
        (Drive(1), ColorLabelsToggle, UPPER, favorites(ColorLabel(0))),
        (Drive(1), ColorLabelsToggle, LOWER, None),
        (Drive(1), GroupToggle, UPPER, None),
        (Drive(1), GroupToggle, LOWER, drives(None)),
        (Drive(0), Drive(1), LOWER, drives(Some(Drive(1)))),
        // These are the places where the entry already is.
        (Drive(1), Favorite(3), LOWER, None),
        (Drive(1), Drive(1), LOWER, None),
        (Favorite(0), FavoritesCaption, LOWER, None),
        (Favorite(0), Favorite(2), LOWER, None),
        (Favorite(0), Drive(0), UPPER, None),
        (Drive(0), Favorite(1), UPPER, None),
        (Drive(0), ColorLabel(0), UPPER, None),
    ];
    for scale in [1., 1.25] {
        for scroll in [0., 40.] {
            let groups = mixed_groups();
            let l = SidebarLayout::compute_scaled(200., 330., scroll, FULL.show, &groups, scale);
            assert_eq!(l.scroll, scroll);
            for (source, over, part, expected) in cases {
                let [_, top, _, bottom] = l.rect(over).unwrap();
                let y = top + (bottom - top) * part;
                let expected = expected.filter(|_| l.in_viewport([20., y]));
                let slot = l.entry_slot(source, y);
                assert_eq!(
                    slot.map(|slot| (slot.section, slot.after)),
                    expected,
                    "{source:?} over {over:?} at {part}, {scale}x scroll {scroll}"
                );
            }
            // The line is drawn below the whole open favorite.
            let y = l.rect(Favorite(1)).unwrap()[3];
            if l.in_viewport([20., y]) {
                let line = l.entry_slot(Drive(1), y).unwrap().line;
                assert_eq!(line, l.rect(Favorite(2)).unwrap()[3]);
            }
        }
    }
}

#[test]
fn entries_can_be_dropped_just_below_the_last_row_and_on_an_empty_caption() {
    use SideHit::*;
    for scale in [1., 1.25] {
        let groups = [
            group(Section::Favorites, true, &[]),
            group(Section::Drives, true, &[Drive(0), Drive(1)]),
        ];
        let l = SidebarLayout::compute_scaled(200., 800., 0., FULL.show, &groups, scale);
        let [_, _, _, end] = l.rect(Drive(1)).unwrap();
        let expected = EntrySlot {
            section: Section::Drives,
            after: Some(Drive(1)),
            line: end,
        };
        assert_eq!(l.entry_slot(Drive(0), end + 12. * scale), Some(expected));
        assert_eq!(l.entry_slot(Drive(0), end + 14. * scale), None);
        assert_eq!(l.entry_slot(Drive(1), end + 12. * scale), None);

        let [_, top, _, bottom] = l.rect(FavoritesCaption).unwrap();
        let expected = EntrySlot {
            section: Section::Favorites,
            after: None,
            line: bottom,
        };
        assert_eq!(
            l.entry_slot(Drive(0), (top + bottom) * 0.5 + 1.),
            Some(expected)
        );
        assert_eq!(l.entry_slot(Drive(0), top + 1.), None);
    }
}

#[test]
fn the_rail_is_not_a_place_to_drop_entries() {
    let l = rail_sidebar().rail(RAIL, 800., 0., 1.);
    let [_, top, _, _] = l.rect(SideHit::Drive(1)).unwrap();
    assert_eq!(l.entry_slot(SideHit::Drive(0), top + 30.), None);
}
