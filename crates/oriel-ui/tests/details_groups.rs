//! M3.5 grouping (03 §8) and filter (03 §3.4) through the model + Details view.
use oriel_fs::{Entry, FolderListing};
use oriel_ui::{
    pane::{group::GroupBy, selection::Move},
    strings::EN,
    views::{
        details::{Details, RowKind},
        testing::Harness,
        View,
    },
};
use std::sync::Arc;

fn listing(names: &[&str]) -> Arc<FolderListing> {
    Arc::new(FolderListing {
        entries: names
            .iter()
            .map(|n| Entry::new(n.encode_utf16().collect(), 0, 10, 0).unwrap())
            .collect(),
        directory_mtime: 0,
        timings: Default::default(),
    })
}
fn grouped() -> Harness<Details> {
    let mut d = Harness::details(&EN);
    d.layout([0.0, 0.0, 800.0, 600.0], 96);
    d.set_listing(listing(&["b2.txt", "a1.txt", "b1.txt", "9.txt", "a2.txt"]));
    d.m.set_group_by(GroupBy::Name);
    d.v.refresh(&d.m);
    d
}

#[test]
fn group_headers_take_rows_and_never_target_files() {
    let mut d = grouped();
    // Groups: "#" (9.txt), "A" (a1, a2), "B" (b1, b2).
    assert_eq!(d.m.indices, [3, 1, 4, 2, 0]);
    assert_eq!(
        d.m.groups.iter().map(|g| g.header()).collect::<Vec<_>>(),
        ["# (1)", "A (2)", "B (2)"]
    );
    let kinds: Vec<RowKind> = (0..8).map(|r| d.v.row_kind(r)).collect();
    use RowKind::{Header as H, Item as I};
    assert_eq!(kinds, [H(0), I(0), H(1), I(1), I(2), H(2), I(3), I(4)]);
    assert_eq!(d.v.row_of(3), 6);
    let row = d.v.columns.row_height;
    let y = |r: usize| 28.0 + r as f32 * row + 5.0;
    assert_eq!(d.v.row_at(&d.m, 50.0, y(0)), None, "group header");
    assert_eq!(d.v.row_at(&d.m, 50.0, y(3)), Some(1));
    assert_eq!(d.v.max_y(), 0.0);
    // Keyboard moves item to item, across headers.
    d.v.select_pointer(&mut d.m, 50.0, y(4), false, false);
    assert_eq!(d.m.selection.focus, Some(4));
    d.v.key_move(&mut d.m, Move::Down, false, false);
    assert_eq!(d.m.selection.focus, Some(2), "skips the B header");
    // The pane routes a header press before file selection.
    assert_eq!(d.v.group_header_at(50.0, y(5)), Some(2));
    assert_eq!(d.v.item_at(&d.m, 50.0, y(5)), None);
    assert_eq!(d.v.visible_range(&d.m), 0..5);
    let cell = d.v.cell_rect(&d.m, 3).unwrap();
    assert_eq!(cell[1], 6.0 * row);
}

#[test]
fn grouping_keeps_selection_and_ungrouping_restores_the_plain_order() {
    let mut d = grouped();
    d.m.selection.click(&d.m.indices.clone(), 2, false, false);
    assert!(d.m.set_group_by(GroupBy::None));
    d.v.refresh(&d.m);
    assert!(d.m.groups.is_empty());
    assert_eq!(d.m.indices, [3, 1, 4, 2, 0]);
    assert_eq!(d.m.selection.focus, Some(2));
    assert!(d.m.selection.selected.contains(&2));
    assert_eq!(d.v.row_kind(0), RowKind::Item(0));
    assert!(!d.m.set_group_by(GroupBy::None));
}

#[test]
fn filter_counts_visible_of_total_and_regroups() {
    let mut d = grouped();
    assert!(d.m.set_filter("a"));
    d.v.refresh(&d.m);
    assert_eq!((d.m.indices.len(), d.m.unfiltered), (2, 5));
    assert_eq!(d.m.groups.len(), 1);
    assert!(d.m.set_filter("*1.TXT"));
    assert_eq!(d.m.indices, [1, 2]);
    assert_eq!(d.m.filter_text(), "*1.TXT");
    // Focus falls back to the first visible row when the focus was filtered out.
    d.m.selection.click(&d.m.indices.clone(), 2, false, false);
    d.m.set_filter("a");
    assert_eq!(d.m.selection.focus, Some(1));
    assert!(d.m.set_filter(""));
    assert!(!d.m.filtered());
    assert_eq!(d.m.indices.len(), 5);
}
