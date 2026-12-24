//! List inline tree: the column-major geometry includes nested rows and `..`.
use oriel_fs::{Entry, FolderListing};
use oriel_ui::{
    pane::{model::FolderModel, selection::Move, tree::BASE},
    strings::{EN, ZH},
    views::{details::Details, list::List, testing::Harness, Item, View},
};
use std::sync::Arc;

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
fn tree() -> Harness<List> {
    let mut d = Harness::list(&EN);
    d.m.root = r"C:\root".into();
    d.m.set_tree_enabled(true);
    d.set_listing(listing(&[("b", true), ("a.txt", false), ("c", true)]));
    let path = d.m.toggle_expanded(0).unwrap();
    d.m.tree_loaded(&path, Ok(listing(&[("x.txt", false), ("w", true)])));
    d.v.set_up(&d.m, true);
    d.layout([0.0, 0.0, 800.0, 600.0], 96);
    d
}

#[test]
fn list_buttons_follow_depth_parent_offset_and_dpi() {
    let mut d = tree();
    let w = d.m.indices[1];
    assert!(w >= BASE);
    assert_eq!(d.v.tree_button_at(&d.m, 10.0, 14.0), None, "parent");
    assert_eq!(d.v.tree_button_at(&d.m, 10.0, 42.0), Some(0));
    assert_eq!(d.v.tree_button_at(&d.m, 24.0, 42.0), None, "past button");
    assert_eq!(d.v.tree_button_at(&d.m, 10.0, 70.0), None, "indent");
    assert_eq!(d.v.tree_button_at(&d.m, 26.0, 70.0), Some(w));
    assert_eq!(d.v.tree_button_at(&d.m, 26.0, 98.0), None, "file");
    assert!(d.v.content_hit(&d.m, 48.0, 70.0), "indented icon");
    assert!(!d.v.content_hit(&d.m, 31.0, 70.0));
    d.layout([20.0, 40.0, 1620.0, 1240.0], 192);
    assert_eq!(d.v.tree_button_at(&d.m, 72.0, 180.0), Some(w));
    assert_eq!(d.v.tree_button_at(&d.m, 40.0, 180.0), None);
    d.m.set_tree_enabled(false);
    d.v.refresh(&d.m);
    assert_eq!(d.v.tree_button_at(&d.m, 40.0, 124.0), None);
}

#[test]
fn nested_rows_use_the_same_keyboard_flow_and_column_wrapping() {
    let mut d = tree();
    d.layout([0.0, 0.0, 499.0, 84.0], 96);
    // Six cells, two rows per column after reserving the scrollbar.
    assert_eq!(d.v.geometry.rows, 2);
    let w = d.m.indices[1];
    let x = d.m.indices[2];
    assert_eq!(d.v.item_at(&d.m, 260.0, 14.0), Some(Item::Entry(w)));
    assert_eq!(d.v.tree_button_at(&d.m, 276.0, 14.0), Some(w));
    d.key_move(Move::Home, false, false);
    assert_eq!(d.v.focused_item(&d.m), Some(Item::Up));
    assert!(d.m.selection.selected.is_empty());
    d.key_move(Move::Down, false, false);
    assert_eq!(d.m.selection.focus, Some(0));
    d.key_move(Move::Right, false, false);
    assert_eq!(d.m.selection.focus, Some(x));
    d.key_move(Move::Up, false, false);
    assert_eq!(d.m.selection.focus, Some(w));
    d.key_move(Move::Down, false, true);
    assert_eq!(d.m.selection.selected.len(), 2);
    assert_eq!(d.m.path_of(x).unwrap().to_str(), Some(r"C:\root\b\x.txt"));
    d.v.set_scroll(&d.m, 250.0);
    assert_eq!(d.v.tree_button_at(&d.m, 26.0, 14.0), Some(w));
}

#[test]
fn details_and_list_share_expansion_until_navigation() {
    let mut d = tree();
    let mut details = Details::new();
    details.layout(&d.m, [0.0, 0.0, 800.0, 600.0], 96, d.metrics);
    let before = d.m.indices.clone();
    assert_eq!(before.len(), 5);
    d.v.refresh(&d.m);
    assert_eq!(d.v.visible_range(&d.m), 0..5);
    details.refresh(&d.m);
    assert_eq!(d.m.indices, before);
    assert!(d.m.is_expanded(0));
    d.set_listing(listing(&[("b", true)]));
    assert!(d.m.tree.is_empty());
    assert_eq!(d.m.indices, [0]);
}

#[test]
fn list_prepares_nested_names_sizes_and_chevrons_without_root_indexing() {
    let mut d = tree();
    let engine = oriel_render::TextEngine::new().unwrap();
    d.v.prepare(&d.m, &engine, &|_| String::new(), ",").unwrap();
    // Five names, two file sizes, `..`, and the two chevron layouts.
    assert_eq!(d.v.layouts_created(), 10);
    assert!(d.v.content_hit(&d.m, 80.0, 70.0), "nested name");
    d.v.prepare(&d.m, &engine, &|_| String::new(), ",").unwrap();
    assert_eq!(d.v.layouts_created(), 0, "unchanged rows reuse text");
    d.v.show_tree_error(0, EN.folder_error(oriel_fs::ErrorKind::AccessDenied).into());
    d.v.prepare(&d.m, &engine, &|_| String::new(), ",").unwrap();
    assert!(d.v.clear_tree_error());
    assert!(!d.v.clear_tree_error());
}

#[test]
fn filter_no_match_message_tracks_filter_listing_and_locale() {
    for (strings, no_match, empty) in [
        (&EN, "No items match the filter", "This folder is empty"),
        (&ZH, "没有与筛选条件匹配的项目", "此文件夹为空"),
    ] {
        let mut m = FolderModel::new(strings);
        m.set_listing(listing(&[("a.txt", false)]));
        m.set_filter("missing");
        assert!(m.indices.is_empty());
        assert_eq!(m.message, no_match);
        assert_eq!(m.panel.empty_message(strings), no_match);
        m.set_listing(listing(&[("b.txt", false)]));
        assert_eq!(m.message, no_match, "filter persists on a new listing");
        m.sync_listing(
            listing(&[("c.txt", false)]),
            std::path::Path::new(r"C:\root"),
            std::path::Path::new(r"C:\root"),
        );
        assert_eq!(
            m.message, no_match,
            "refresh preserves the empty-filter state"
        );
        m.set_filter("");
        assert!(m.message.is_empty());
        m.set_filter("missing");
        m.set_listing(listing(&[]));
        assert_eq!(m.message, empty, "an empty folder stays empty");
        assert_eq!(m.panel.empty_message(strings), empty);
        m.set_filter("");
        assert_eq!(m.message, empty);
    }
}
