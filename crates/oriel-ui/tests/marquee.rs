use oriel_ui::{
    pane::selection::Selection,
    views::marquee::{auto_scroll_step, Marquee, Phase, Press},
};
fn press(item: Option<u32>, ctrl: bool) -> Press {
    Press {
        client: [10.0, 10.0],
        content: [10.0, 110.0],
        item,
        ctrl,
        shift: false,
        content_hit: false,
        selected: false,
    }
}
#[test]
fn threshold_press_exclusions_and_content_space_origin() {
    let s = Selection::default();
    let mut m = Marquee::default();
    for p in [
        Press {
            shift: true,
            ..press(None, false)
        },
        Press {
            selected: true,
            ..press(Some(1), false)
        },
        Press {
            content_hit: true,
            ..press(Some(1), false)
        },
    ] {
        assert!(!m.press(p, &s));
    }
    assert!(m.press(press(Some(1), false), &s));
    assert_eq!(m.phase(), Phase::Starting);
    m.move_to([14.9, 10.0], [14.9, 110.0], 1.0);
    assert_eq!(m.phase(), Phase::Starting);
    m.move_to([15.0, 10.0], [15.0, 110.0], 1.0);
    assert_eq!(m.phase(), Phase::Active);
    m.move_to([15.0, 10.0], [15.0, 210.0], 1.0);
    assert_eq!(m.rect(), Some([10.0, 110.0, 15.0, 210.0]));
    m.finish();
    assert_eq!(m.phase(), Phase::Inactive);
    assert!(m.press(press(None, false), &s));
    m.move_to([17.4, 10.0], [17.4, 110.0], 1.5);
    assert_eq!(m.phase(), Phase::Starting);
    m.move_to([17.5, 10.0], [17.5, 110.0], 1.5);
    assert_eq!(m.phase(), Phase::Active);
}
#[test]
fn xor_snapshot_replace_focus_anchor_and_release_without_drag() {
    let mut s = Selection::default();
    s.selected.extend([1, 2]);
    s.focus = Some(2);
    s.anchor = Some(1);
    let mut m = Marquee::default();
    assert!(m.press(press(None, true), &s));
    m.move_to([20.0, 20.0], [20.0, 120.0], 1.0);
    m.apply(&mut s, [2, 3], Some(3));
    assert_eq!(s.selected.iter().copied().collect::<Vec<_>>(), vec![1, 3]);
    assert_eq!((s.focus, s.anchor), (Some(3), Some(3)));
    m.apply(&mut s, [1, 4], Some(4));
    assert_eq!(s.selected.iter().copied().collect::<Vec<_>>(), vec![2, 4]);
    m.release(&mut s, &[0, 1, 2, 3, 4]);
    assert_eq!(s.selected.iter().copied().collect::<Vec<_>>(), vec![2, 4]);
    m.press(press(None, false), &s);
    m.move_to([20.0, 20.0], [20.0, 120.0], 1.0);
    m.apply(&mut s, [0], Some(0));
    assert_eq!(s.selected.iter().copied().collect::<Vec<_>>(), vec![0]);
    m.apply(&mut s, [], None);
    assert!(s.selected.is_empty());
    assert_eq!((s.focus, s.anchor), (Some(0), Some(0)));
    m.finish();
    s.selected.insert(2);
    m.press(press(None, true), &s);
    m.release(&mut s, &[0, 1, 2]);
    assert!(s.selected.contains(&2));
    m.press(press(None, false), &s);
    m.release(&mut s, &[0, 1, 2]);
    assert!(s.selected.is_empty());
    m.press(press(Some(1), false), &s);
    m.release(&mut s, &[0, 1, 2]);
    assert_eq!(s.selected.iter().copied().collect::<Vec<_>>(), vec![1]);
    m.press(press(Some(2), true), &s);
    m.release(&mut s, &[0, 1, 2]);
    assert_eq!(s.selected.iter().copied().collect::<Vec<_>>(), vec![1, 2]);
}
#[test]
fn edge_scroll_is_linear_and_clamped() {
    for (d, want) in [
        (-10.0, 6.0),
        (0.0, 6.0),
        (15.0, 3.0),
        (30.0, 0.0),
        (100.0, 0.0),
    ] {
        assert_eq!(auto_scroll_step(d), want);
    }
}

fn listing(n: usize) -> std::sync::Arc<oriel_fs::FolderListing> {
    std::sync::Arc::new(oriel_fs::FolderListing {
        entries: (0..n)
            .map(|i| {
                oriel_fs::Entry::new(format!("a{i:05}.jpg").encode_utf16().collect(), 0, 10, 20)
                    .unwrap()
            })
            .collect(),
        directory_mtime: 0,
        timings: Default::default(),
    })
}
#[test]
fn every_view_intersects_only_its_grid_range_in_a_25k_listing() {
    use oriel_ui::{
        strings::EN,
        views::{testing::Harness, View, ViewMode},
    };
    let data = listing(25_000);
    let mut d = Harness::details(&EN);
    d.layout([0.0, 0.0, 900.0, 400.0], 96);
    d.set_listing(data.clone());
    let row = d.v.columns.row_height;
    let cells =
        d.v.marquee_cells(&d.m, [1.0, row * 100.0 + 1.0, 100.0, row * 102.0 - 1.0]);
    assert_eq!(cells.positions, vec![100, 101]);
    assert_eq!(cells.candidates, 2);
    assert_eq!(
        d.v.marquee_cells(&d.m, [-100.0, 0.0, -1.0, 100.0])
            .candidates,
        0
    );
    let mut l = Harness::list(&EN);
    l.layout([0.0, 0.0, 900.0, 400.0], 96);
    l.set_listing(data.clone());
    l.v.set_up(&l.m, true);
    let g = l.v.geometry;
    let cells = l.v.marquee_cells(
        &l.m,
        [
            0.1,
            0.1,
            g.item_width - 0.1,
            g.row_height * g.rows as f32 - 0.1,
        ],
    );
    assert_eq!(cells.positions, (0..g.rows - 1).collect::<Vec<_>>());
    assert_eq!(cells.candidates, g.rows);
    let p = 100 * g.rows + 2;
    let r = l.v.cell_rect(&l.m, p).unwrap();
    let cells =
        l.v.marquee_cells(&l.m, [r[0] + 1.0, r[1] + 1.0, r[2] - 1.0, r[3] - 1.0]);
    assert_eq!(cells.positions, vec![p]);
    assert_eq!(cells.candidates, 1);
    for mode in [
        ViewMode::IconSmall,
        ViewMode::IconMedium,
        ViewMode::IconLarge,
        ViewMode::IconExtraLarge,
    ] {
        let mut h = Harness::icon(&EN, mode);
        h.layout([0.0, 0.0, 1200.0, 400.0], 96);
        h.set_listing(data.clone());
        let g = h.v.geometry;
        let p = 100 * g.columns;
        let a = g.rect(p);
        let b = g.rect(p + g.columns + 1);
        let cells =
            h.v.marquee_cells(&h.m, [a[0] + 0.1, a[1] + 0.1, b[2] - 0.1, b[3] - 0.1]);
        assert_eq!(
            cells.positions,
            vec![p, p + 1, p + g.columns, p + g.columns + 1]
        );
        assert_eq!(cells.candidates, 4);
        let next = g.rect(1);
        let gap = h.v.marquee_cells(
            &h.m,
            [g.rect(0)[2] + 0.1, a[1] + 1.0, next[0] - 0.1, a[1] + 2.0],
        );
        assert!(gap.positions.is_empty());
        assert!(gap.candidates <= 2);
    }
}
#[test]
fn list_auto_scroll_is_horizontal_and_origin_stays_in_content_space() {
    use oriel_ui::views::marquee::edge_step;
    use oriel_ui::{
        strings::EN,
        views::{testing::Harness, View},
    };
    let mut h = Harness::list(&EN);
    h.layout([0.0, 0.0, 600.0, 200.0], 144);
    h.set_listing(listing(100));
    let b = h.v.body();
    let p = [b[2] - 2.0, b[3] - 4.0];
    let mut m = Marquee::default();
    assert!(m.press_in_view(&h.v, &h.m, p, false, false));
    let origin = Marquee::content_point(&h.v, p);
    m.update_view(&h.v, &mut h.m, [p[0] - 10.0, p[1] - 10.0], 1.5);
    let step = edge_step(b[2] + 10.0, b[0], b[2], 1.5);
    assert_eq!(step, 9.0);
    h.v.bench_scroll(&h.m, step / 1.5);
    m.update_view(&h.v, &mut h.m, [p[0] - 10.0, p[1] - 10.0], 1.5);
    assert_eq!(h.v.scroll_offset(), [9.0, 0.0]);
    let r = m.rect().unwrap();
    assert_eq!(r[2], origin[0]);
    assert_eq!(r[3], origin[1]);
    let selected = h.m.selection.selected.clone();
    m.finish();
    assert_eq!(h.m.selection.selected, selected);
}
#[test]
fn blank_presses_defer_click_selected_and_shift_presses_do_not_start() {
    use oriel_ui::{
        strings::EN,
        views::{testing::Harness, View, ViewMode},
    };
    let mut h = Harness::icon(&EN, ViewMode::IconMedium);
    h.layout([0.0, 0.0, 600.0, 300.0], 96);
    h.set_listing(listing(10));
    let r = h.v.geometry.rect(0);
    let p = [r[2] - 1.0, r[3] - 1.0];
    let mut m = Marquee::default();
    assert!(!h.v.content_hit(&h.m, p[0], p[1]));
    assert!(m.press_in_view(&h.v, &h.m, p, false, false));
    assert!(h.m.selection.selected.is_empty());
    m.release_in_view(&mut h.m);
    assert!(h.m.selection.selected.contains(&0));
    assert!(!m.press_in_view(&h.v, &h.m, p, false, false));
    h.m.selection.selected.clear();
    assert!(!m.press_in_view(&h.v, &h.m, p, false, true));
    let icon = [r[0] + 10.0, r[1] + 26.0];
    assert!(h.v.content_hit(&h.m, icon[0], icon[1]));
    assert!(!m.press_in_view(&h.v, &h.m, icon, false, false));
    // A geometry/listing replacement cannot apply a snapshot in the old id space.
    assert!(m.press_in_view(&h.v, &h.m, p, false, false));
    h.m.set_listing(listing(2));
    m.release_in_view(&mut h.m);
    assert!(h.m.selection.selected.is_empty());
    assert_eq!(m.phase(), Phase::Inactive);
}

#[test]
fn prepared_name_bounds_distinguish_text_from_blank_and_vertical_names_start_at_top() {
    use oriel_ui::{
        strings::EN,
        views::{testing::Harness, View, ViewMode},
    };
    let engine = oriel_render::TextEngine::new().unwrap();
    let data = listing(1);
    let mut d = Harness::details(&EN);
    d.layout([0.0, 0.0, 900.0, 300.0], 96);
    d.set_listing(data.clone());
    d.v.prepare(&d.m, &engine, &|_| String::new(), ",").unwrap();
    let body = d.v.body();
    assert!(d.v.content_hit(&d.m, 34.0, body[1] + 14.0));
    assert!(!d.v.content_hit(&d.m, 800.0, body[1] + 14.0));
    let mut l = Harness::list(&EN);
    l.layout([0.0, 0.0, 900.0, 300.0], 96);
    l.set_listing(data.clone());
    l.v.prepare(&l.m, &engine, &|_| String::new(), ",").unwrap();
    assert!(l.v.content_hit(&l.m, 60.0, 14.0));
    assert!(!l.v.content_hit(&l.m, 240.0, 14.0));
    for (mode, top) in [
        (ViewMode::IconLarge, 92.0),
        (ViewMode::IconExtraLarge, 216.0),
    ] {
        let mut h = Harness::icon(&EN, mode);
        h.layout([0.0, 0.0, 900.0, 400.0], 96);
        h.set_listing(data.clone());
        h.v.prepare(&h.m, &engine, &|_| String::new(), ",").unwrap();
        let r = h.v.geometry.rect(0);
        assert!(h.v.content_hit(&h.m, (r[0] + r[2]) * 0.5, r[1] + top + 2.0));
        assert!(!h.v.content_hit(&h.m, r[2] - 1.0, r[3] - 1.0));
    }
}

#[test]
fn shared_view_update_uses_nearest_intersection_for_focus_and_anchor() {
    use oriel_ui::{
        strings::EN,
        views::{testing::Harness, View},
    };
    let mut h = Harness::details(&EN);
    h.layout([0.0, 0.0, 900.0, 300.0], 96);
    h.set_listing(listing(20));
    h.m.selection.selected.insert(10);
    let b = h.v.body();
    let row = h.v.columns.row_height;
    let mut m = Marquee::default();
    assert!(m.press_in_view(&h.v, &h.m, [800.0, b[1] + 1.0], false, false));
    assert!(h.m.selection.selected.contains(&10));
    m.update_view(&h.v, &mut h.m, [100.0, b[1] + row * 3.0 - 1.0], 1.0);
    assert_eq!(
        h.m.selection.selected.iter().copied().collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert_eq!(
        (h.m.selection.focus, h.m.selection.anchor),
        (Some(2), Some(2))
    );
}
