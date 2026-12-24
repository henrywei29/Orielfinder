use oriel_ui::{
    pane::selection::Move,
    views::{icon::IconGeometry, Metrics, ViewMode},
};

#[test]
fn cells_follow_size_density_zoom_and_dpi() {
    for dpi in [96, 144, 192] {
        let scale = dpi as f32 / 96.0;
        for spacing in [0.0, 2.0, 4.0, 12.0] {
            for zoom in [0.0, 2.5, 5.0] {
                let m = Metrics::new(spacing, zoom);
                for (mode, w, h, lines) in [
                    (ViewMode::IconSmall, 140.0, m.row, 1),
                    (ViewMode::IconMedium, 160.0, 52.0, 2),
                    (ViewMode::IconLarge, 110.0, 120.0, 2),
                    (ViewMode::IconExtraLarge, 240.0, 260.0, 3),
                ] {
                    let g = IconGeometry::new(31, 1000.0 * scale, mode, m, dpi);
                    assert_eq!(g.cell, [w * scale, h * scale]);
                    assert_eq!(g.margin, (2.0 + spacing) * scale);
                    assert_eq!(g.lines, lines);
                    assert_eq!(
                        g.columns,
                        ((1000.0 - 32.0) / (w + 2.0 * (2.0 + spacing))).floor() as usize
                    );
                    let r = g.rect(0);
                    assert_eq!(g.hit(r[0], r[1]), Some(0));
                    assert_eq!(g.hit(r[2], r[1]), None);
                    assert_eq!(g.hit(r[0] - 1.0, r[1]), None);
                    assert_eq!(g.hit(0.0, 0.0), None);
                }
            }
        }
    }
    assert_eq!(
        IconGeometry::new(1, 1.0, ViewMode::IconSmall, Metrics::default(), 96).columns,
        1
    );
}

#[test]
fn rows_hit_visibility_and_keep_visible() {
    let g = IconGeometry::new(10, 400.0, ViewMode::IconMedium, Metrics::default(), 96);
    assert_eq!(g.columns, 2);
    assert_eq!(g.visible(0.0, 76.0), 0..2);
    assert_eq!(g.visible(76.0, 60.0), 2..4);
    assert_eq!(g.visible(0.0, 0.0), 0..0);
    assert_eq!(g.keep_visible(0.0, 100.0, 9), 212.0);
    assert_eq!(g.keep_visible(212.0, 100.0, 0), 20.0);
    let short = IconGeometry::new(3, 400.0, ViewMode::IconMedium, Metrics::default(), 96);
    let r = short.rect(3);
    assert_eq!(short.hit(r[0] + 1.0, r[1] + 1.0), None);
}

#[test]
fn grid_keyboard_short_last_row_and_one_row_pages() {
    let g = IconGeometry::new(7, 550.0, ViewMode::IconMedium, Metrics::default(), 96);
    assert_eq!(g.columns, 3);
    let t = |i, m| g.target(Some(i), m, 52.0);
    assert_eq!(t(0, Move::Left), Some(0));
    assert_eq!(t(6, Move::Right), Some(6));
    assert_eq!(t(2, Move::Right), Some(3));
    assert_eq!(t(5, Move::Down), Some(6));
    assert_eq!(t(6, Move::Down), Some(6));
    assert_eq!(t(4, Move::Up), Some(1));
    assert_eq!(t(1, Move::Up), Some(1));
    assert_eq!(t(1, Move::PageDown), Some(4));
    assert_eq!(t(4, Move::PageUp), Some(1));
    assert_eq!(t(4, Move::Home), Some(0));
    assert_eq!(t(4, Move::End), Some(6));
}

#[test]
fn icon_routes_preserve_shared_selection_and_support_pointer_and_history() {
    use oriel_fs::{Entry, FolderListing};
    use oriel_ui::{
        strings::EN,
        views::{testing::Harness, View, Views},
    };
    use std::sync::Arc;
    let mut h = Harness::icon(&EN, ViewMode::IconMedium);
    h.layout([0.0, 0.0, 600.0, 240.0], 144);
    h.set_listing(Arc::new(FolderListing {
        entries: (0..100)
            .map(|i| Entry::new(format!("{i:03}.jpg").encode_utf16().collect(), 0, 1, 2).unwrap())
            .collect(),
        directory_mtime: 0,
        timings: Default::default(),
    }));
    h.click(40, false, false);
    h.click(44, true, false);
    let selected = h.m.selection.selected.clone();
    let focus = h.m.selection.focus;
    let anchor = h.m.selection.anchor;
    let mut views = Views::new(ViewMode::Details, &EN);
    for mode in [
        ViewMode::Details,
        ViewMode::List,
        ViewMode::IconSmall,
        ViewMode::IconMedium,
        ViewMode::IconLarge,
        ViewMode::IconExtraLarge,
    ] {
        views.set_mode(mode);
        views
            .active_mut()
            .layout(&h.m, [0.0, 0.0, 600.0, 240.0], 144, Metrics::default());
        views.active_mut().ensure_focus_visible(&h.m);
        assert_eq!(h.m.selection.selected, selected);
        assert_eq!(h.m.selection.focus, focus);
        assert_eq!(h.m.selection.anchor, anchor);
        assert!(views.active().visible_range(&h.m).contains(&44));
        if mode.is_icon() {
            assert!(views
                .active_mut()
                .key_move(&mut h.m, Move::Down, true, false));
            h.m.selection.focus = focus;
        }
    }
    h.ensure_focus_visible();
    assert!(h.v.scroll() > 0.0);
    let state = h.view_state();
    h.v.set_scroll(&h.m, 0.0);
    h.restore_view(&state);
    assert_eq!(h.v.scroll(), state.scroll_y);
    h.v.set_scroll(&h.m, 0.0);
    let r = h.v.geometry.rect(0);
    assert_eq!(
        h.v.select_pointer(&mut h.m, r[0] + 1.0, r[1] + 1.0, false, false),
        Some(oriel_ui::views::Item::Entry(0))
    );
    h.v.select_pointer(&mut h.m, 1.0, 1.0, true, false);
    assert!(!h.m.selection.selected.is_empty());
    h.v.select_pointer(&mut h.m, 1.0, 1.0, false, false);
    assert!(h.m.selection.selected.is_empty());
}

#[test]
fn icon_two_size_cache_resumes_without_reloading_and_rejects_old_results() {
    use oriel_shell::{IconBitmap, IconSize};
    use oriel_ui::pane::icons::{IconStore, FOLDER_KEY};
    let b = || IconBitmap {
        width: 1,
        height: 1,
        stride: 4,
        pixels: vec![255; 4].into(),
    };
    let mut store = IconStore::default();
    store.set_size(IconSize::new(30));
    let old = store.generation;
    store.accept(old, FOLDER_KEY, Ok(b()));
    store.set_size(IconSize::new(126));
    assert!(store.folder_icon().is_none());
    store.accept(store.generation, FOLDER_KEY, Ok(b()));
    store.set_size(IconSize::new(30));
    assert!(store.folder_icon().is_some());
    assert!(!store.accept(old, FOLDER_KEY, Ok(b())));
    store.new_listing();
    store.set_size(IconSize::new(126));
    assert!(store.folder_icon().is_some());
    store.set_size(IconSize::new(256));
    store.set_size(IconSize::new(30));
    assert!(store.folder_icon().is_none());
}

#[test]
fn menu_offers_all_four_icon_sizes_largest_first() {
    use oriel_ui::pane::menu::{MenuAction, MenuState, ViewMenu};
    let mut m = ViewMenu::default();
    m.open(
        [0.0, 0.0, 280.0, 28.0],
        [800.0, 800.0],
        MenuState {
            mode: ViewMode::IconExtraLarge,
            density: None,
            zoom: 0.0,
        },
    );
    for mode in [
        ViewMode::IconExtraLarge,
        ViewMode::IconLarge,
        ViewMode::IconMedium,
        ViewMode::IconSmall,
    ] {
        assert_eq!(m.current(), Some(MenuAction::View(mode)));
        m.step(1);
    }
}

#[test]
fn listing_shrink_refreshes_geometry_before_planning_the_visible_rows() {
    use oriel_fs::{Entry, FolderListing};
    use oriel_shell::thumbs::{ThumbPriority, ThumbRequest};
    use oriel_ui::{
        pane::thumbs::ThumbStore,
        strings::EN,
        views::{testing::Harness, View},
    };
    use std::{path::Path, sync::Arc};
    let listing = |n| {
        Arc::new(FolderListing {
            entries: (0..n)
                .map(|i| {
                    Entry::new(format!("{i:03}.jpg").encode_utf16().collect(), 0, 1, 2).unwrap()
                })
                .collect(),
            directory_mtime: 0,
            timings: Default::default(),
        })
    };
    let mut h = Harness::icon(&EN, ViewMode::IconMedium);
    h.layout([0.0, 0.0, 500.0, 240.0], 96);
    h.set_listing(listing(1000));
    h.v.set_scroll(&h.m, 100000.0);
    h.m.sync_listing(listing(5), Path::new("D:/test"), Path::new("D:/test"));
    // Same ordering as the pane's prepare: refresh before either service plans.
    h.v.refresh(&h.m);
    let mut store = ThumbStore::default();
    let batch = store
        .plan(&h.m.indices, h.v.visible_range(&h.m), [0, 0], |id| {
            Some(ThumbRequest {
                key: u64::from(id),
                path: format!("{id}.jpg").into(),
                file_size: 1,
                modified: 2,
                attributes: 0,
                priority: ThumbPriority::Visible,
            })
        })
        .unwrap();
    assert_eq!(
        batch.iter().map(|r| r.key).collect::<Vec<_>>(),
        vec![0, 1, 2, 3, 4]
    );
    assert_eq!(h.v.scroll(), 0.0);
}

#[test]
fn diff_sync_keeps_only_thumbnail_slots_with_unchanged_size_and_mtime() {
    use oriel_fs::{Entry, FolderListing};
    use oriel_shell::thumbs::{ThumbBitmap, ThumbOutcome, ThumbPriority, ThumbRequest};
    use oriel_ui::{pane::model::FolderModel, strings::EN};
    use std::{path::Path, sync::Arc};
    let listing = |rows: &[(&str, u64, u64)]| {
        Arc::new(FolderListing {
            entries: rows
                .iter()
                .map(|(n, s, m)| Entry::new(n.encode_utf16().collect(), 0, *s, *m).unwrap())
                .collect(),
            directory_mtime: 0,
            timings: Default::default(),
        })
    };
    let req = |id| {
        Some(ThumbRequest {
            key: u64::from(id),
            path: format!("{id}.jpg").into(),
            file_size: 10,
            modified: 20,
            attributes: 0,
            priority: ThumbPriority::Visible,
        })
    };
    let mut m = FolderModel::new(&EN);
    m.set_listing(listing(&[
        ("a.jpg", 10, 20),
        ("b.jpg", 10, 20),
        ("c.jpg", 10, 20),
        ("d.jpg", 10, 20),
    ]));
    m.thumbs.plan(&m.indices, 0..4, [0, 0], req);
    let generation = m.thumbs.generation;
    for id in 0..3 {
        m.thumbs.accept(
            generation,
            id,
            ThumbOutcome::Bitmap(ThumbBitmap {
                width: 1,
                height: 1,
                stride: 4,
                pixels: vec![255; 4].into(),
            }),
        );
    }
    m.thumbs.accept(generation, 3, ThumbOutcome::None);
    let pixels = m.thumbs.bitmap(0).unwrap().pixels.clone();
    let path = Path::new("D:/test");
    m.sync_listing(
        listing(&[
            ("a.jpg", 10, 20),
            ("b.jpg", 10, 21),
            ("d.jpg", 10, 20),
            ("e.jpg", 11, 20),
        ]),
        path,
        path,
    );
    assert!(Arc::ptr_eq(&m.thumbs.bitmap(0).unwrap().pixels, &pixels));
    assert_eq!(m.thumbs.take_released().len(), 2);
    assert!(!m.thumbs.accept(generation, 0, ThumbOutcome::None));
    let batch = m.thumbs.plan(&m.indices, 0..4, [0, 0], req).unwrap();
    assert_eq!(batch.iter().map(|r| r.key).collect::<Vec<_>>(), vec![1, 3]);
    // A size-only change invalidates as well.
    m.thumbs.accept(
        m.thumbs.generation,
        0,
        ThumbOutcome::Bitmap(ThumbBitmap {
            width: 1,
            height: 1,
            stride: 4,
            pixels: vec![255; 4].into(),
        }),
    );
    m.sync_listing(
        listing(&[
            ("a.jpg", 11, 20),
            ("b.jpg", 10, 21),
            ("d.jpg", 10, 20),
            ("e.jpg", 11, 20),
        ]),
        path,
        path,
    );
    assert!(m.thumbs.bitmap(0).is_none());
}
