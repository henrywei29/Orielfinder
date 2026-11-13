use super::*;
use oriel_fs::{Entry, FolderListing, Timings};
use std::sync::Arc;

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
