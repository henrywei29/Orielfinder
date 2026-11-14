//! M3.5 inline tree (03 §9) through the model + Details view: projection with
//! sort / group / filter, depths and indent, button hit-testing, keyboard over
//! nested rows, collapse, reload keeps selection, failure, navigation clears.
use oriel_fs::{Entry, FolderListing, SortColumn, SortDirection, SortOrder};
use oriel_ui::{
    pane::{group::GroupBy, selection::Move, tree::BASE},
    strings::EN,
    views::{details::Details, testing::Harness, View},
};
use std::{path::Path, sync::Arc};

fn listing(items: &[(&str, bool)]) -> Arc<FolderListing> {
    Arc::new(FolderListing {
        entries: items
            .iter()
            .map(|(n, dir)| {
                Entry::new(n.encode_utf16().collect(), if *dir { 16 } else { 0 }, 10, 0).unwrap()
            })
            .collect(),
        directory_mtime: 0,
        timings: Default::default(),
    })
}
fn names(d: &Harness<Details>) -> Vec<String> {
    d.m.indices
        .iter()
        .map(|&id| {
            let depth = d.m.depth(d.m.position(id).unwrap());
            format!(
                "{}{}",
                "-".repeat(depth.into()),
                d.m.entry(id).unwrap().name_string()
            )
        })
        .collect()
}
fn tree() -> Harness<Details> {
    let mut d = Harness::details(&EN);
    d.layout([0.0, 0.0, 800.0, 600.0], 96);
    d.m.root = r"C:\root".into();
    d.m.set_tree_enabled(true);
    d.set_listing(listing(&[("b", true), ("a.txt", false), ("c", true)]));
    d
}

#[test]
fn expanding_projects_sorted_children_one_level_deeper() {
    let mut d = tree();
    assert_eq!(names(&d), ["b", "c", "a.txt"]);
    let b = 0;
    let path = d.m.toggle_expanded(b).expect("load b");
    assert_eq!(path, Path::new(r"C:\root\b"));
    assert!(d.m.is_expanded(b), "expanded state shows before the load");
    assert!(d
        .m
        .tree_loaded(&path, Ok(listing(&[("z.txt", false), ("y", true)]))));
    d.v.refresh(&d.m);
    assert_eq!(names(&d), ["b", "-y", "-z.txt", "c", "a.txt"]);
    // Nested expansion, two levels.
    let y = d.m.indices[1];
    assert!(y >= BASE);
    let ypath = d.m.toggle_expanded(y).unwrap();
    assert_eq!(ypath, Path::new(r"C:\root\b\y"));
    d.m.tree_loaded(&ypath, Ok(listing(&[("deep.txt", false)])));
    assert_eq!(names(&d), ["b", "-y", "--deep.txt", "-z.txt", "c", "a.txt"]);
    // Sort applies to every level and keeps the expansion.
    d.m.set_order(SortOrder {
        column: SortColumn::Name,
        direction: SortDirection::Descending,
    });
    assert_eq!(names(&d), ["c", "b", "-y", "--deep.txt", "-z.txt", "a.txt"]);
    // Filter applies to children too (folders stay only if they match).
    d.m.set_filter("*.txt");
    assert_eq!(names(&d), ["a.txt"]);
    d.m.set_filter("");
    // Collapse forgets the nested expansion.
    assert_eq!(d.m.toggle_expanded(0), None);
    assert_eq!(names(&d), ["c", "b", "a.txt"]);
}

#[test]
fn buttons_hit_only_folder_rows_and_keyboard_walks_nested_rows() {
    let mut d = tree();
    let path = d.m.toggle_expanded(0).unwrap();
    d.m.tree_loaded(&path, Ok(listing(&[("x.txt", false), ("w", true)])));
    d.v.refresh(&d.m);
    let row = d.v.columns.row_height;
    let y = |r: usize| 28.0 + r as f32 * row + 14.0;
    assert_eq!(d.v.tree_button_at(&d.m, 10.0, y(0)), Some(0));
    assert_eq!(
        d.v.tree_button_at(&d.m, 30.0, y(0)),
        None,
        "past the button"
    );
    // Nested folder button is indented 16 DIP.
    let w = d.m.indices[1];
    assert_eq!(d.v.tree_button_at(&d.m, 10.0, y(1)), None);
    assert_eq!(d.v.tree_button_at(&d.m, 26.0, y(1)), Some(w));
    assert_eq!(
        d.v.tree_button_at(&d.m, 26.0, y(2)),
        None,
        "file rows have none"
    );
    d.v.select_pointer(&mut d.m, 300.0, y(0), false, false);
    d.v.key_move(&mut d.m, Move::Down, false, false);
    assert_eq!(d.m.selection.focus, Some(w));
    d.v.key_move(&mut d.m, Move::Down, false, true);
    assert_eq!(d.m.selection.selected.len(), 2);
    // Icon of the level-1 row: 16 indent + 20 button + 4 gap.
    assert!(d.v.content_hit(&d.m, 16.0 + 20.0 + 4.0 + 2.0, y(1)));
    assert!(
        !d.v.content_hit(&d.m, 20.0 + 4.0 + 2.0, y(1)),
        "not indented"
    );
}

#[test]
fn reload_keeps_selection_and_failures_collapse() {
    let mut d = tree();
    let path = d.m.toggle_expanded(0).unwrap();
    d.m.tree_loaded(
        &path,
        Ok(listing(&[("keep.txt", false), ("gone.txt", false)])),
    );
    let keep = d.m.indices[2];
    d.m.selection
        .click(&d.m.indices.clone(), keep, false, false);
    // Watcher / refresh reload: identities change, the selection follows by name.
    d.m.tree_loaded(
        &path,
        Ok(listing(&[("new.txt", false), ("keep.txt", false)])),
    );
    let focus = d.m.selection.focus.unwrap();
    assert_eq!(d.m.entry(focus).unwrap().name_string(), "keep.txt");
    assert!(d.m.selection.selected.contains(&focus));
    // A failed load collapses the folder.
    let cpath = d.m.toggle_expanded(2).unwrap();
    assert!(!d.m.tree_loaded(&cpath, Err(())));
    assert!(!d.m.tree.is_expanded(&cpath));
    // Grouping keeps children inside their parent's group and counts top level.
    d.m.set_group_by(GroupBy::Type);
    d.v.refresh(&d.m);
    let folder = d.m.groups.iter().find(|g| g.label == "Folder").unwrap();
    assert_eq!((folder.count, folder.len), (2, 4));
    assert_eq!(folder.header(), "Folder (2)");
    // Navigation (a new listing) clears every expansion.
    d.set_listing(listing(&[("b", true)]));
    assert!(d.m.tree.is_empty());
    assert!(d.m.depths.is_empty());
    // List / other views never see nested rows.
    let path = d.m.toggle_expanded(0).unwrap();
    d.m.tree_loaded(&path, Ok(listing(&[("x", false)])));
    assert_eq!(d.m.indices.len(), 2);
    d.m.set_tree_enabled(false);
    assert_eq!(d.m.indices.len(), 1);
    assert_eq!(d.m.toggle_expanded(0), None);
    d.m.set_tree_enabled(true);
    assert_eq!(d.m.indices.len(), 2, "expansion survives a view switch");
}
