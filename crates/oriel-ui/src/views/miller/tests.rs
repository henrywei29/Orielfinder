use super::*;
use oriel_fs::{Entry, FolderListing, Timings};
use std::sync::Arc;

#[test]
fn rename_captures_and_places_in_non_deepest_column_and_relocates_chain() {
    for dpi in [96, 144] {
        let mut m = FolderModel::new(&crate::strings::EN);
        m.root = r"C:\".into();
        m.set_listing(listing(&[("first", 16), ("second", 16)]));
        let mut v = Miller::default();
        v.show_path(Path::new(r"C:\"), &mut m, None, true, false);
        v.take_current_model(Path::new(r"C:\"), &mut m);
        m.root = r"C:\first".into();
        m.set_listing(listing(&[("child.txt", 0)]));
        v.show_path(
            Path::new(r"C:\first"),
            &mut m,
            Some(Path::new(r"C:\")),
            false,
            false,
        );
        let s = dpi as f32 / 96.0;
        v.layout(&m, [0., 0., 900. * s, 600. * s], dpi, Metrics::default());
        assert_ne!(v.active_index(), v.current_index());
        let paths = v.paths();
        let t = crate::pane::rename::capture_target(
            crate::views::ViewMode::MillerColumns,
            Some((v.active_index(), &paths)),
            v.active_model(&m),
            false,
        )
        .unwrap();
        assert_eq!(t.path, PathBuf::from(r"C:\first"));
        let r = v.rename_box(&m, t.id).unwrap();
        assert_eq!(r.padding, 2. * s);
        assert!(r.rect[0] >= v.columns[0].bounds[0] && r.rect[2] <= v.columns[0].bounds[2]);
        assert!(r.rect[2] < v.columns[1].bounds[0]);
        v.layout(&m, [0., 0., 150. * s, 600. * s], dpi, Metrics::default());
        v.x.jump(v.max_x(), v.max_x());
        v.relayout(&m);
        assert!(v.rename_box(&m, t.id).is_none());
        v.reveal(&m, t.column.unwrap());
        assert!(v.rename_box(&m, t.id).is_some());
        v.model_at_mut(&mut m, 0)
            .unwrap()
            .rename_item(t.id, "renamed", None)
            .unwrap();
        v.relocate(&mut m, Path::new(r"C:\first"), Path::new(r"C:\renamed"));
        assert_eq!(v.path(1), Some(Path::new(r"C:\renamed")));
        assert_eq!(m.root, PathBuf::from(r"C:\renamed"));
        assert_eq!(v.active_index(), 0);
        assert_eq!(m.entry(0).unwrap().name_string(), "child.txt");
    }
}

fn listing(rows: &[(&str, u32)]) -> Arc<FolderListing> {
    Arc::new(FolderListing {
        entries: rows
            .iter()
            .map(|(name, attrs)| Entry::new(name.encode_utf16().collect(), *attrs, 0, 0).unwrap())
            .collect(),
        directory_mtime: 0,
        timings: Timings::default(),
    })
}

#[test]
fn replace_sibling_keeps_parent_and_ignores_retired_column_result() {
    let mut m = FolderModel::new(&crate::strings::EN);
    let mut view = Miller::default();
    let root = Path::new(r"C:\");
    let first = root.join("first");
    let second = root.join("second");
    m.set_listing(listing(&[("first", 0x10), ("second", 0x10)]));
    view.show_path(root, &mut m, None, true, false);
    view.layout(&m, [0.0, 0.0, 640.0, 480.0], 96, Metrics::default());
    m.selection.click(&m.indices, 0, false, false);
    view.take_current_model(root, &mut m);
    m.set_listing(listing(&[("original.txt", 0)]));
    view.show_path(&first, &mut m, Some(root), false, false);
    let generation = view.columns[1].generation;
    assert!(view.entrance.is_some());
    assert_eq!(view.active_index(), 0);
    assert_eq!(view.active_model(&m).selection.focus, Some(0));
    assert_eq!(view.adjacent_child(&first), Some(1));
    view.take_current_model(&first, &mut m);
    m.set_listing(listing(&[("replacement.txt", 0)]));
    view.show_path(&second, &mut m, Some(root), false, false);
    assert!(view.entrance.is_none());
    assert!(!view.set_column_listing(generation, Ok(listing(&[("late", 0)]))));
    assert_eq!(view.path(1), Some(second.as_path()));
    assert_eq!(m.entry(0).unwrap().name_string(), "replacement.txt");
    view.focus_column(1, &mut m, true);
    assert_eq!(view.active_index(), 1);
    assert_eq!(view.active_model(&m).selection.selected.len(), 1);
    assert!(view.key_move(&mut m, Move::Down, false, false));
    assert!(view.visible_range(&m).contains(&0));
}

#[test]
fn preserved_suffix_uses_the_clicked_ancestor_selection() {
    let mut m = FolderModel::new(&crate::strings::EN);
    let mut view = Miller::default();
    let root = Path::new(r"C:\");
    let child = root.join("folder");
    let parent_listing = listing(&[("folder", 0x10), ("outside.txt", 0)]);
    m.set_listing(parent_listing.clone());
    view.show_path(root, &mut m, None, true, false);
    view.take_current_model(root, &mut m);
    m.set_listing(listing(&[("inside.txt", 0)]));
    view.show_path(&child, &mut m, Some(root), false, false);
    let parent = view.active_model_mut(&mut m);
    parent.selection.click(&parent.indices, 1, false, false);
    view.take_current_model(&child, &mut m);
    m.set_listing(parent_listing);
    view.show_path(root, &mut m, Some(root), true, true);
    assert_eq!(view.path(1), Some(child.as_path()));
    assert_eq!(view.current_index(), 0);
    assert_eq!(m.selection.focus, Some(1));
}

#[test]
fn expanded_folder_is_gray_when_its_sibling_file_is_selected() {
    let mut model = FolderModel::new(&crate::strings::EN);
    model.set_listing(listing(&[("folder", 0x10), ("file.txt", 0)]));
    let mut column = Column::new(PathBuf::from(r"C:\"), 1);
    column.on_path = Some(0);
    column.hover = Some(0);

    model.selection.click(&model.indices, 0, false, false);
    assert_eq!(
        column.row_highlight(&model, 0, 0xFFFFFF, true),
        (
            crate::pane::selection::row_background(0xFFFFFF, true, true, true),
            Some(crate::theme::FOCUS)
        )
    );

    model.selection.click(&model.indices, 1, false, false);
    let (background, marker) = column.row_highlight(&model, 0, 0xFFFFFF, true);
    assert_eq!(
        background,
        crate::pane::selection::row_background(0xFFFFFF, false, true, false)
    );
    assert_eq!(marker, Some(0x707078));
    assert_eq!(
        column.row_highlight(&model, 1, 0xFFFFFF, true),
        (
            crate::pane::selection::row_background(0xFFFFFF, false, true, true),
            None
        )
    );
}

#[test]
fn recount_column_after_a_child_folder_changed() {
    // M4.6 manual check: a drop into the deepest column's folder left its item count
    // in the parent column stale.
    let mut m = FolderModel::new(&crate::strings::EN);
    let root = Path::new(r"C:\");
    let first = root.join("first");
    m.set_listing(listing(&[("first", 0x10), ("second", 0x10)]));
    let mut v = Miller::default();
    v.show_path(root, &mut m, None, true, false);
    v.take_current_model(root, &mut m);
    m.set_listing(listing(&[("deep", 0x10)]));
    v.show_path(&first, &mut m, Some(root), false, false);
    v.layout(&m, [0.0, 0.0, 900.0, 600.0], 96, Metrics::default());
    v.columns[0].loaded = true;
    let generation = v.columns[0].generation;
    let text = v.model_at(&m, 0).unwrap().text_generation;
    assert!(v.set_child_count(&m, generation, text, 0, false, Some(0)));
    let of = |v: &Miller, m: &FolderModel, g: u64| {
        v.count_jobs(m)
            .into_iter()
            .filter(|(t, _)| matches!(t, Target::Count(cg, ..) if *cg == g))
            .count()
    };
    assert_eq!(
        of(&v, &m, generation),
        2,
        "both folders of column 0 are counted"
    );
    // The deepest folder changed → its parent column is recounted, listing kept.
    assert!(v.recount_column(Path::new(r"c:\")));
    assert!(v.columns[0].counts.is_empty());
    assert_ne!(v.columns[0].generation, generation);
    assert!(v.columns[0].loaded);
    assert_eq!(of(&v, &m, generation), 0, "old count targets are gone");
    assert_eq!(
        of(&v, &m, v.columns[0].generation),
        2,
        "recounted under the new generation"
    );
    assert_eq!(v.model_at(&m, 0).unwrap().indices.len(), 2);
    // The current (deepest) column once loaded; an unknown folder → nothing.
    v.mark_current_loaded();
    assert!(v.recount_column(&first));
    assert!(!v.recount_column(Path::new(r"C:\elsewhere")));
}
