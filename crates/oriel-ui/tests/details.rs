use oriel_fs::{sort_entries, Entry, FolderListing, SortColumn, SortDirection, SortOrder};
use oriel_ui::details::{
    columns::{Column, Preferences},
    format, permutation,
    scroll::{visible_range, wheel_target, Axis},
    toggle_sort,
};

#[path = "../../oriel-core/tests/support/language.rs"]
mod test_language;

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
        let c = Preferences::default().layout(1000.0 * scale, dpi, 28.0);
        assert_eq!(
            c.widths[1..4],
            [200.0 * scale, 150.0 * scale, 100.0 * scale]
        );
        assert_eq!(c.total, 1000.0 * scale);
        assert_eq!(c.row_height, (28.0 * scale).round());
        let mut narrow = Preferences::default();
        for column in [Column::Modified, Column::Type, Column::Size] {
            narrow.set_width(column, 1.0);
        }
        let small = narrow.layout(250.0 * scale, dpi, 28.0);
        assert_eq!(
            small.widths[..4],
            [140.0 * scale, 80.0 * scale, 50.0 * scale, 50.0 * scale]
        );
        assert!(small.total > 250.0 * scale);
        assert_eq!(small.gap, 2.0 * scale);
    }
}

#[test]
fn explorer_sizes_round_up_without_overflow_and_dates_use_locale_output() {
    let _language = test_language::ProcessLanguage::set(oriel_core::language::Lang::En, false);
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

#[test]
fn details_resize_freezes_name_and_keeps_right_columns_the_same_width() {
    use oriel_ui::details::columns::{Column, Preferences};
    let mut prefs = Preferences::default();
    let before = prefs.layout(1200.0, 144, 28.0);
    prefs.freeze_name(&before, 1.5);
    prefs.set_width(Column::Modified, 230.0);
    let after = prefs.layout(1500.0, 144, 28.0);
    assert_eq!(after.widths[0], before.widths[0]);
    assert_eq!(after.widths[2..4], before.widths[2..4]);
    assert_eq!(after.starts[2] - before.starts[2], 45.0);
    assert_eq!(after.starts[3] - before.starts[3], 45.0);
    assert!(after.total < 1500.0, "the filler takes the spare space");
    prefs.set_width(Column::Modified, 5.0);
    assert_eq!(prefs.layout(1500.0, 144, 28.0).widths[1], 120.0);
}

#[test]
fn details_reorder_visibility_and_width_round_trip_legacy_settings() {
    use oriel_core::settings::Settings;
    use oriel_ui::details::columns::{Column, Preferences};
    let mut settings = Settings::default();
    settings.set_object_string("DetailsViewSort", "ColumnOrder", "Size,Unknown,Name,Name");
    settings.set_object_string(
        "DetailsViewSort",
        "ColumnWidths",
        "Size=94.5;Location=300;Name=NaN",
    );
    let mut prefs = Preferences::load(&settings);
    assert_eq!(
        prefs.layout(900.0, 96, 28.0).visible[..2],
        [Column::Size, Column::Name]
    );
    assert_eq!(prefs.layout(900.0, 96, 28.0).widths[3], 94.0);
    assert!(prefs.move_column(Column::Name, Column::Size, false));
    assert!(prefs.toggle(Column::Modified));
    assert!(prefs.toggle(Column::Type));
    assert!(prefs.toggle(Column::Size));
    assert!(prefs.toggle(Column::ColorTag));
    assert!(prefs.toggle(Column::CloudStatus));
    assert!(!prefs.toggle(Column::Name));
    assert!(!prefs.toggle(Column::Location));
    prefs.save(&mut settings);
    let mut restored = Preferences::load(&settings);
    assert_eq!(restored, prefs);
    assert!(restored.toggle(Column::Size));
    assert_eq!(restored.layout(900.0, 96, 28.0).widths[3], 94.0);
}

#[test]
fn downloads_mixes_files_and_folders_without_overwriting_preferred_order() {
    use oriel_ui::pane::model::FolderModel;
    use std::{path::Path, sync::Arc};
    let entries = [("folder", 16, 10), ("latest.txt", 0, 20)]
        .into_iter()
        .map(|(name, attrs, time)| {
            Entry::new(name.encode_utf16().collect(), attrs, 0, time).unwrap()
        })
        .collect();
    let listing = Arc::new(FolderListing {
        entries,
        directory_mtime: 0,
        timings: Default::default(),
    });
    let mut model = FolderModel::new(oriel_ui::strings::for_language(
        oriel_core::language::Lang::En,
    ));
    let downloads = Some(Path::new(r"D:\Redirected\My Files"));
    model.set_downloads(Path::new(r"d:\redirected\my files"), downloads);
    model.set_listing(listing);
    assert_eq!(model.indices, [1, 0]);
    assert_eq!(model.order, SortOrder::default());
    assert_eq!(model.effective_order().column, SortColumn::Modified);
    model.set_downloads(Path::new(r"D:\Redirected\My Files\subfolder"), downloads);
    assert_eq!(model.indices, [0, 1]);
    assert_eq!(model.effective_order(), SortOrder::default());
}
