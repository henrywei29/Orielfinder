use oriel_fs::{sort_entries, Entry, FolderListing, SortColumn, SortDirection, SortOrder};
use oriel_ui::details::{
    columns::Columns,
    format, permutation,
    scroll::{visible_range, wheel_target, Axis},
    toggle_sort,
};

#[test]
fn visible_range_is_bounded_and_includes_partial_rows() {
    assert_eq!(visible_range(0.0, 100.0, 28.0, 100), 0..4);
    assert_eq!(visible_range(27.0, 56.0, 28.0, 100), 0..3);
    assert_eq!(visible_range(28000.0, 56.0, 28.0, 100), 100..100);
    assert_eq!(visible_range(0.0, 0.0, 28.0, 100), 0..0);
    assert_eq!(visible_range(0.0, 100.0, 28.0, 0), 0..0);
}

#[test]
fn smooth_wheel_accumulates_targets_and_clamps() {
    assert_eq!(wheel_target(84.0, 60, 3, 28.0, 200.0, 1000.0), 42.0);
    assert_eq!(wheel_target(84.0, -120, 3, 28.0, 200.0, 100.0), 100.0);
    assert_eq!(wheel_target(84.0, 120, u32::MAX, 28.0, 60.0, 1000.0), 24.0);
    assert_eq!(wheel_target(84.0, -120, 0, 28.0, 200.0, 1000.0), 84.0);
    let mut axis = Axis::default();
    axis.jump(200.0, 100.0);
    assert_eq!(axis.position, 100.0);
    axis.retarget(0.0, 0.0);
    assert!(axis.tick(60.0));
    assert!(axis.position > 0.0 && axis.position < 100.0);
    assert!(!axis.tick(120.0));
    assert_eq!(axis.position, 0.0);
    axis.retarget(90.0, 200.0);
    axis.tick(220.0);
    axis.jump(40.0, 100.0);
    assert!(!axis.tick(230.0));
    assert_eq!(axis.position, 40.0);
}

#[test]
fn scrollbar_thumb_drag_and_track_geometry_are_bounded() {
    use oriel_ui::details::scroll::Bar;
    let bar = Bar::new([10.0, 20.0, 24.0, 220.0], false, 200.0, 2000.0, 900.0, 24.0);
    assert_eq!(bar.thumb, [10.0, 108.0, 24.0, 132.0]);
    assert_eq!(bar.drag_offset(108.0, 0.0, 1800.0), 900.0);
    assert_eq!(bar.drag_offset(-100.0, 0.0, 1800.0), 0.0);
    assert_eq!(bar.drag_offset(1000.0, 0.0, 1800.0), 1800.0);
    let bar = Bar::new([0.0, 0.0, 100.0, 14.0], true, 100.0, 1000.0, 0.0, 24.0);
    assert_eq!(bar.thumb, [0.0, 0.0, 24.0, 14.0]);
}

#[test]
fn column_defaults_minimums_and_physical_rounding() {
    for dpi in [96, 144, 192] {
        let scale = dpi as f32 / 96.0;
        let c = Columns::new(1000.0 * scale, dpi, [200.0, 150.0, 100.0]);
        assert_eq!(c.widths[1..], [200.0 * scale, 150.0 * scale, 100.0 * scale]);
        assert_eq!(c.total, 1000.0 * scale);
        assert_eq!(c.row_height, (28.0 * scale).round());
        let small = Columns::new(250.0 * scale, dpi, [1.0, 1.0, 1.0]);
        assert_eq!(
            small.widths,
            [140.0 * scale, 80.0 * scale, 50.0 * scale, 50.0 * scale]
        );
        assert!(small.total > 250.0 * scale);
        assert_eq!(small.gap, 2.0 * scale);
    }
}

#[test]
fn explorer_sizes_round_up_without_overflow_and_dates_use_locale_output() {
    assert_eq!(format::size(0, false, ","), "0 KB");
    assert_eq!(format::size(1, false, ","), "1 KB");
    assert_eq!(format::size(1024, false, ","), "1 KB");
    assert_eq!(format::size(1025, false, ","), "2 KB");
    assert_eq!(format::size(1024 * 1234567, false, " "), "1 234 567 KB");
    assert_eq!(
        format::size(u64::MAX, false, ","),
        "18,014,398,509,481,984 KB"
    );
    assert_eq!(format::size(1234, true, ","), "");
    assert_eq!(
        format::date_parts("2026年11月12日", "下午 3:09"),
        "2026年11月12日 下午 3:09"
    );
    assert_eq!(format::date_parts("", ""), "");
}

#[test]
fn sorting_toggles_and_keeps_listing_entry_identity() {
    let mut sort = SortOrder::default();
    toggle_sort(&mut sort, SortColumn::Name);
    assert_eq!(sort.direction, SortDirection::Descending);
    toggle_sort(&mut sort, SortColumn::Size);
    assert_eq!(
        sort,
        SortOrder {
            column: SortColumn::Size,
            direction: SortDirection::Ascending
        }
    );
    let entries = [
        ("a10.txt", 0, 9),
        ("a2.txt", 0, 12),
        ("folder", 16, 0),
        ("中文.txt", 0, 1),
    ]
    .into_iter()
    .map(|(name, attr, size)| Entry::new(name.encode_utf16().collect(), attr, size, size).unwrap())
    .collect();
    let listing = FolderListing {
        entries,
        directory_mtime: 0,
        timings: Default::default(),
    };
    for column in [
        SortColumn::Name,
        SortColumn::Modified,
        SortColumn::Type,
        SortColumn::Size,
    ] {
        for direction in [SortDirection::Ascending, SortDirection::Descending] {
            let order = SortOrder { column, direction };
            let indices = permutation(&listing, order, false, &|e| {
                String::from_utf16_lossy(e.extension())
            });
            let mut owned = listing.entries.clone();
            sort_entries(&mut owned, order).unwrap();
            assert_eq!(
                indices
                    .iter()
                    .map(|&i| &listing.entries[i as usize])
                    .collect::<Vec<_>>(),
                owned.iter().collect::<Vec<_>>()
            );
            assert!(listing.entries[indices[0] as usize].is_dir());
        }
    }
}
