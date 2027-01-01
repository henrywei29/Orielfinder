//! M3.5 Details header: divider resize, header reorder (drop / cancel), sort click
//! on release, click suppression after a drag, shared preferences across instances.
use oriel_fs::{Entry, FolderListing, SortColumn};
use oriel_ui::{
    strings::EN,
    views::{
        details::{
            columns::{self, Column, Preferences},
            Details,
        },
        testing::Harness,
        View,
    },
};
use std::sync::Arc;

fn listing(n: usize) -> Arc<FolderListing> {
    Arc::new(FolderListing {
        entries: (0..n)
            .map(|i| {
                Entry::new(format!("item{i:03}.txt").encode_utf16().collect(), 0, 10, 0).unwrap()
            })
            .collect(),
        directory_mtime: 0,
        timings: Default::default(),
    })
}
fn details() -> Harness<Details> {
    let mut d = Harness::details(&EN);
    d.layout([0.0, 0.0, 1000.0, 400.0], 96);
    d.set_listing(listing(10));
    d
}
fn right_edge(d: &Harness<Details>, c: Column) -> f32 {
    d.v.columns.start(c) + d.v.columns.width(c) + 1.0
}

#[test]
fn header_click_sorts_on_release_and_divider_drag_resizes_only_the_left_column() {
    let mut d = details();
    let x = d.v.columns.start(Column::Modified) + 20.0;
    assert!(d.v.pointer_down(&mut d.m, x, 10.0).capture);
    let release = d.v.header_release(x, 10.0);
    assert_eq!(release.sort, Some(SortColumn::Modified));
    assert!(!release.changed);

    let before = d.v.columns.clone();
    let edge = right_edge(&d, Column::Modified);
    assert_eq!(d.v.divider_hit(edge, 10.0), Some(Column::Modified));
    assert!(d.v.resize_cursor(edge, 10.0));
    assert!(d.v.pointer_down(&mut d.m, edge, 10.0).capture);
    assert!(d.v.pointer_move(&mut d.m, edge + 30.0, 10.0));
    assert!(
        d.v.resize_cursor(500.0, 300.0),
        "cursor stays during the drag"
    );
    let during = &d.v.columns;
    assert_eq!(
        during.width(Column::Name),
        before.width(Column::Name),
        "Name froze"
    );
    assert_eq!(
        during.width(Column::Modified),
        before.width(Column::Modified) + 30.0
    );
    for c in [Column::Type, Column::Size] {
        assert_eq!(during.width(c), before.width(c));
        assert_eq!(during.start(c), before.start(c) + 30.0);
    }
    let release = d.v.header_release(edge + 30.0, 10.0);
    assert!(release.changed && release.sort.is_none());
    assert!(d.v.take_prefs_dirty());
    assert_eq!(
        d.v.prefs().borrow().prefs.width(Column::Name),
        Some(before.width(Column::Name))
    );
    assert_eq!(
        d.v.columns.width(Column::Name),
        before.width(Column::Name) - 30.0
    );
    assert_eq!(d.v.columns.width(Column::Modified), 230.0);
    assert_eq!(d.v.max_x(), 0.0);
    // Shrinking below the minimum clamps.
    let edge = right_edge(&d, Column::Type);
    d.v.pointer_down(&mut d.m, edge, 10.0);
    d.v.pointer_move(&mut d.m, edge - 500.0, 10.0);
    d.v.header_release(edge - 500.0, 10.0);
    assert_eq!(d.v.columns.width(Column::Type), 50.0);
}

#[test]
fn header_drag_reorders_cancels_outside_and_suppresses_the_next_click() {
    let mut d = details();
    let from = d.v.columns.start(Column::Type) + 10.0;
    let to = d.v.columns.start(Column::Size) + d.v.columns.width(Column::Size) - 5.0;
    d.v.pointer_down(&mut d.m, from, 10.0);
    // Within 6 px: still a click candidate.
    assert!(!d.v.pointer_move(&mut d.m, from + 5.0, 12.0));
    assert!(d.v.pointer_move(&mut d.m, to, 12.0));
    let release = d.v.header_release(to, 12.0);
    assert!(release.changed && release.sort.is_none());
    assert_eq!(
        d.v.columns.visible,
        [
            Column::Name,
            Column::ColorTag,
            Column::Modified,
            Column::Size,
            Column::Type
        ]
    );
    // A click right after a drag does not sort (500 ms suppression).
    let x = d.v.columns.start(Column::Size) + 10.0;
    d.v.pointer_down(&mut d.m, x, 10.0);
    assert_eq!(d.v.header_release(x, 10.0).sort, None);
    // Dropped below the header: cancelled.
    let from = d.v.columns.start(Column::Name) + 10.0;
    d.v.pointer_down(&mut d.m, from, 10.0);
    d.v.pointer_move(&mut d.m, 900.0, 10.0);
    let release = d.v.header_release(900.0, 200.0);
    assert!(!release.changed);
    assert_eq!(d.v.columns.visible[0], Column::Name);
    // Capture lost mid reorder: cancelled too.
    d.v.pointer_down(&mut d.m, from, 10.0);
    d.v.pointer_move(&mut d.m, 900.0, 10.0);
    d.v.release();
    assert_eq!(d.v.header_release(900.0, 10.0), Default::default());
    assert_eq!(d.v.columns.visible[0], Column::Name);
}

#[test]
fn every_details_instance_follows_the_shared_preferences() {
    let shared = columns::shared(Preferences::default());
    let mut a = Harness::details(&EN);
    a.v = Details::with_prefs(shared.clone());
    let mut b = Harness::details(&EN);
    b.v = Details::with_prefs(shared.clone());
    for h in [&mut a, &mut b] {
        h.layout([0.0, 0.0, 1000.0, 400.0], 96);
        h.set_listing(listing(3));
    }
    // The last divider sits at the view's right edge; grab it just inside.
    let x = right_edge(&a, Column::Size) - 3.0;
    assert_eq!(a.v.divider_hit(x, 10.0), Some(Column::Size));
    a.v.pointer_down(&mut a.m, x, 10.0);
    a.v.pointer_move(&mut a.m, x + 40.0, 10.0);
    a.v.header_release(x + 40.0, 10.0);
    b.v.refresh(&b.m);
    assert_eq!(b.v.columns.width(Column::Size), 140.0);
    {
        let mut s = shared.borrow_mut();
        assert!(s.prefs.toggle(Column::Type));
        s.generation += 1;
    }
    a.v.refresh(&a.m);
    b.v.refresh(&b.m);
    assert!(!a.v.columns.shows(Column::Type) && !b.v.columns.shows(Column::Type));
}

#[test]
fn downloads_header_click_resorts_only_inside_downloads() {
    use oriel_fs::{SortDirection, SortOrder};
    use oriel_ui::pane::model::{FolderModel, DOWNLOADS_ORDER};
    use std::path::Path;
    let entries = [("b-folder", 16, 30), ("a.txt", 0, 10), ("c.txt", 0, 20)]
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
    let downloads = Some(Path::new(r"C:\Users\x\Downloads"));
    let mut m = FolderModel::new(&EN);
    assert!(m.mark_downloads(Path::new(r"c:/users/X/downloads/"), downloads));
    m.set_listing(listing);
    assert_eq!(m.indices, [0, 2, 1], "newest first, folder mixed in");
    let name_desc = SortOrder {
        column: SortColumn::Name,
        direction: SortDirection::Descending,
    };
    assert!(m.set_downloads_order(name_desc));
    assert_eq!(
        m.indices,
        [2, 0, 1],
        "still mixed: c.txt > b-folder > a.txt"
    );
    assert_eq!(m.order, SortOrder::default());
    assert!(!m.set_downloads(Path::new(r"C:\Users\x\Downloads"), downloads));
    assert!(m.set_downloads(Path::new(r"C:\Users\x\Downloads2"), downloads));
    assert_eq!(m.effective_order(), SortOrder::default());
    assert_eq!(m.indices, [0, 1, 2]);
    assert!(!m.set_downloads_order(DOWNLOADS_ORDER), "outside Downloads");
    assert!(!m.set_downloads(Path::new(r"C:\Users\x\Downloads"), None));
}

#[test]
fn grouped_resort_only_shapes_headers_and_keeps_pending_cell_changes() {
    use oriel_fs::{SortDirection, SortOrder};
    use oriel_ui::pane::group::GroupBy;
    let mut d = details();
    let engine = oriel_render::TextEngine::new().unwrap();
    let prepare = |d: &mut Harness<Details>| {
        d.v.prepare(&d.m, &engine, &|_| "date".into(), ",").unwrap();
        d.v.layouts_created()
    };
    assert!(d.m.set_group_by(GroupBy::Type));
    prepare(&mut d);
    assert_eq!(d.m.groups.len(), 1);
    let headers = d.v.columns.visible.len() + 1;
    d.set_order(SortOrder {
        column: SortColumn::Name,
        direction: SortDirection::Descending,
    });
    assert_eq!(d.m.indices[0], 9);
    assert_eq!(prepare(&mut d), headers);
    assert_eq!(prepare(&mut d), 0);
    d.m.type_names_changed();
    d.set_order(SortOrder::default());
    assert_eq!(prepare(&mut d), headers + d.m.indices.len());
    assert!(d.m.set_filter("item00"));
    assert!(prepare(&mut d) > headers);
    assert!(d.m.set_group_by(GroupBy::None));
    assert!(prepare(&mut d) > headers);
}

#[test]
fn divider_double_click_autofits_to_content_within_bounds() {
    use oriel_render::TextEngine;
    let engine = TextEngine::new().expect("DirectWrite");
    let mut d = Harness::details(&EN);
    d.layout([0.0, 0.0, 1000.0, 400.0], 96);
    let long = "x".repeat(400);
    let entries = ["short.txt", long.as_str()]
        .into_iter()
        .map(|n| Entry::new(n.encode_utf16().collect(), 0, 10, 0).unwrap())
        .collect();
    d.set_listing(Arc::new(FolderListing {
        entries,
        directory_mtime: 0,
        timings: Default::default(),
    }));
    let date = |_: u64| String::from("2026-11-14 10:00");
    d.v.request_autofit(Column::Name);
    d.v.prepare(&d.m, &engine, &date, ",").unwrap();
    assert!(d.v.take_prefs_dirty());
    assert_eq!(d.v.prefs().borrow().prefs.width(Column::Name), Some(800.0));
    // The other four columns and gaps need at least 248 px.
    assert_eq!(d.v.columns.width(Column::Name), 752.0);
    d.layout([0.0, 0.0, 1500.0, 400.0], 96);
    assert_eq!(d.v.columns.width(Column::Name), 800.0);
    d.v.request_autofit(Column::Size);
    d.v.prepare(&d.m, &engine, &date, ",").unwrap();
    let size = d.v.columns.width(Column::Size);
    assert!(
        (50.0..100.0).contains(&size),
        "Size fits \"1 KB\" / header: {size}"
    );
}
