use oriel_fs::{Entry, FolderListing};
use oriel_ui::{
    pane::{
        model::FolderModel,
        rename::{capture_target, selection_range, EnterGuard, QuietWindow},
    },
    strings::EN,
    views::{details::Details, icon::Icon, list::List, Metrics, View, ViewMode},
};
use std::{path::PathBuf, sync::Arc};

fn model() -> FolderModel {
    let mut m = FolderModel::new(&EN);
    m.root = PathBuf::from(r"C:\test");
    m.set_listing(Arc::new(FolderListing {
        entries: ["a.txt", "b.txt", "folder"]
            .iter()
            .enumerate()
            .map(|(i, n)| {
                Entry::new(
                    n.encode_utf16().collect(),
                    if i == 2 { 16 } else { 0 },
                    17,
                    0,
                )
                .unwrap()
            })
            .collect(),
        directory_mtime: 0,
        timings: Default::default(),
    }));
    m
}

#[test]
fn selection_cycle_uses_utf16_and_last_dot() {
    for (name, base, extension) in [
        ("😀a.txt", 3, 4),
        ("a.😀", 1, 2),
        ("中文.字", 2, 3),
        ("a.b.c", 3, 4),
    ] {
        let name: Vec<_> = name.encode_utf16().collect();
        assert_eq!(selection_range(&name, false, 0), (0, base));
        assert_eq!(selection_range(&name, false, 1), (0, name.len()));
        assert_eq!(selection_range(&name, false, 2), (extension, name.len()));
        assert_eq!(selection_range(&name, false, 3), (0, base));
    }
    for name in ["folder", ".x", "a.", ".", "..", ""] {
        let name: Vec<_> = name.encode_utf16().collect();
        for cycle in 0..4 {
            assert_eq!(selection_range(&name, false, cycle), (0, name.len()));
        }
    }
    let name: Vec<_> = "folder.ext".encode_utf16().collect();
    assert_eq!(selection_range(&name, true, 2), (0, name.len()));
}

#[test]
fn capture_is_focus_based_and_never_uses_deepest_miller_column() {
    let mut m = model();
    m.selection.click(&m.indices, 1, false, false);
    m.selection.selected.insert(0);
    for mode in [ViewMode::Details, ViewMode::List, ViewMode::IconMedium] {
        let t = capture_target(mode, None, &m, false).unwrap();
        assert_eq!(t.id, 1);
        assert_eq!(t.path, PathBuf::from(r"C:\test\b.txt"));
    }
    assert!(capture_target(ViewMode::List, None, &m, true).is_none());
    assert!(capture_target(ViewMode::Home, None, &m, false).is_none());
    let paths = [m.root.clone(), PathBuf::from(r"C:\test\folder")];
    let t = capture_target(ViewMode::MillerColumns, Some((0, &paths)), &m, false).unwrap();
    assert_eq!(t.column, Some(0));
    assert_eq!(t.folder, paths[0]);
    assert!(capture_target(ViewMode::MillerColumns, Some((9, &paths)), &m, false).is_none());
    m.selection.selected.clear();
    let t = capture_target(ViewMode::MillerColumns, Some((0, &paths)), &m, false).unwrap();
    assert_eq!(t.id, m.indices[0]);
    m.selection.focus = None;
    assert!(capture_target(ViewMode::IconMedium, None, &m, false).is_none());
}

#[test]
fn capture_nested_tree_identity_and_real_parent() {
    let mut m = model();
    m.set_tree_enabled(true);
    let p = m.toggle_expanded(2).unwrap();
    let children = model().listing.unwrap();
    m.tree_loaded(&p, Ok(children));
    let id = m
        .indices
        .iter()
        .copied()
        .find(|&i| i >= oriel_ui::pane::tree::BASE && m.entry(i).unwrap().name_string() == "a.txt")
        .unwrap();
    m.selection.click(&m.indices, id, false, false);
    let t = capture_target(ViewMode::Details, None, &m, false).unwrap();
    assert_eq!(t.id, id);
    assert_eq!(t.path, PathBuf::from(r"C:\test\folder\a.txt"));
}

#[test]
fn rename_boxes_follow_view_templates_at_both_dpis() {
    for dpi in [96, 144] {
        let s = dpi as f32 / 96.0;
        let m = model();
        let mut d = Details::new();
        d.layout(&m, [0., 0., 800. * s, 600. * s], dpi, Metrics::default());
        let r = d.rename_box(&m, 0).unwrap();
        assert!(!r.multiline && !r.centred);
        assert_eq!(r.padding, 6. * s);
        assert!(r.rect[0] >= 48. * s);
        let mut l = List::new();
        l.layout(&m, [0., 0., 800. * s, 600. * s], dpi, Metrics::default());
        let r = l.rename_box(&m, 0).unwrap();
        assert!(!r.multiline && !r.centred);
        assert_eq!(r.padding, 4. * s);
        for mode in [
            ViewMode::IconSmall,
            ViewMode::IconMedium,
            ViewMode::IconLarge,
            ViewMode::IconExtraLarge,
        ] {
            let mut v = Icon::new(mode);
            v.layout(&m, [0., 0., 800. * s, 600. * s], dpi, Metrics::default());
            let r = v.rename_box(&m, 0).unwrap();
            let large = matches!(mode, ViewMode::IconLarge | ViewMode::IconExtraLarge);
            assert_eq!(r.multiline, large);
            assert_eq!(r.centred, large);
            assert_eq!(
                r.padding,
                if mode == ViewMode::IconExtraLarge {
                    8. * s
                } else {
                    4. * s
                }
            );
            assert!(r.rect[0] >= v.body()[0] && r.rect[2] <= v.body()[2]);
            assert!(r.rect[1] >= v.body()[1] && r.rect[3] <= v.body()[3]);
        }
    }
}

#[test]
fn in_place_rename_keeps_identity_order_sizes_and_later_user_selection() {
    let mut m = model();
    m.selection.click(&m.indices, 0, false, false);
    let before = m.selection.clone();
    m.rename_item(0, "z.png", Some(&before)).unwrap();
    assert_eq!(m.indices, vec![2, 1, 0]);
    assert_eq!(m.selection.focus, Some(0));
    assert_eq!(m.entry(0).unwrap().name_string(), "z.png");
    let before = m.selection.clone();
    m.selection.click(&m.indices, 1, false, false);
    m.rename_item(0, "a.txt", Some(&before)).unwrap();
    assert_eq!(m.selection.focus, Some(1));
    m.folder_sizes.insert(2, (123, "123 B".into()));
    m.rename_item(2, "directory", None).unwrap();
    assert_eq!(m.folder_sizes[&2].0, 123);
}

#[test]
fn quiet_window_delays_events_but_requests_one_catch_up() {
    let mut q = QuietWindow::default();
    q.begin(100);
    assert!(q.defer(599));
    assert!(!q.finish(599));
    assert!(q.finish(600));
    assert!(!q.finish(601));
    assert!(!q.defer(601));
}

#[test]
fn committing_enter_swallows_repeat_until_key_up() {
    let mut g = EnterGuard::default();
    assert!(!g.key_down(13));
    g.committed();
    assert!(g.key_down(13));
    assert!(g.character(13));
    assert!(!g.key_down(65));
    assert!(g.key_down(13));
    g.key_up(13);
    assert!(!g.key_down(13));
}

#[test]
fn details_name_hidden_offscreen_and_nested_indent() {
    use oriel_ui::views::details::columns::Column;
    for dpi in [96, 144] {
        let s = dpi as f32 / 96.0;
        let mut m = model();
        m.set_tree_enabled(true);
        let p = m.toggle_expanded(2).unwrap();
        m.tree_loaded(&p, Ok(model().listing.unwrap()));
        let id = *m
            .indices
            .iter()
            .find(|&&id| id >= oriel_ui::pane::tree::BASE)
            .unwrap();
        let mut v = Details::new();
        v.layout(
            &m,
            [10. * s, 20. * s, 810. * s, 620. * s],
            dpi,
            Metrics::default(),
        );
        let root = v.rename_box(&m, 2).unwrap();
        let child = v.rename_box(&m, id).unwrap();
        assert_eq!(child.rect[0] - root.rect[0], 16. * s);
        let x = v.columns.start(Column::Name);
        let width = v.columns.width(Column::Name);
        v.x.position = x + width + 20. * s;
        let r = v.rename_box(&m, 2).unwrap();
        assert_eq!(r.rect[0], v.body()[0]);
        assert_eq!(r.rect[2], v.body()[2]);
        v.x.position = 0.;
        let shared = v.prefs().clone();
        {
            let mut prefs = shared.borrow_mut();
            assert!(prefs.prefs.toggle(Column::Name));
            prefs.generation += 1;
        }
        v.refresh(&m);
        assert_eq!(v.rename_box(&m, 2).unwrap().rect[0], v.body()[0]);
    }
}

#[test]
fn nested_rename_rekeys_expanded_descendants_without_collapsing_or_rebasing() {
    let mut m = model();
    m.set_tree_enabled(true);
    let p = m.toggle_expanded(2).unwrap();
    m.tree_loaded(&p, Ok(model().listing.unwrap()));
    let id = m
        .indices
        .iter()
        .copied()
        .find(|&id| id >= oriel_ui::pane::tree::BASE && m.entry(id).unwrap().is_dir())
        .unwrap();
    let child = m.toggle_expanded(id).unwrap();
    m.tree_loaded(&child, Ok(model().listing.unwrap()));
    let ids = m.indices.clone();
    m.rename_item(2, "renamed", None).unwrap();
    assert_eq!(m.indices, ids);
    assert!(m.tree.is_expanded(&PathBuf::from(r"C:\test\renamed")));
    assert!(m
        .tree
        .is_expanded(&PathBuf::from(r"C:\test\renamed\folder")));
    assert_eq!(
        m.path_of(id).unwrap(),
        PathBuf::from(r"C:\test\renamed\folder")
    );
    m.rename_item(id, "inner", None).unwrap();
    assert!(m.tree.is_expanded(&PathBuf::from(r"C:\test\renamed\inner")));
    assert_eq!(m.entry(id).unwrap().name_string(), "inner");
}

#[test]
fn extension_change_stales_assets_and_refilters_regroups_the_same_identity() {
    let mut m = model();
    let (icons, thumbs, types) = (m.icons.generation, m.thumbs.generation, m.types_generation);
    m.set_filter("*.txt");
    m.rename_item(0, "new.png", None).unwrap();
    assert!(!m.indices.contains(&0));
    assert!(
        m.icons.generation > icons && m.thumbs.generation > thumbs && m.types_generation > types
    );
    let g = m.icons.generation;
    m.rename_item(1, "changed.txt", None).unwrap();
    assert_eq!(m.icons.generation, g, "unchanged extension keeps assets");
    m.set_filter("");
    m.set_group_by(oriel_ui::pane::group::GroupBy::Name);
    m.rename_item(0, "Z.png", None).unwrap();
    assert_eq!(m.entry(0).unwrap().name_string(), "Z.png");
    assert!(m
        .groups
        .iter()
        .any(|g| m.indices[g.start..g.start + g.len].contains(&0)));
}

#[test]
fn navigation_relocation_is_component_aware_and_updates_pending_and_history() {
    use oriel_ui::pane::navigation::Navigation;
    let mut n = Navigation::new(r"C:\test\old".into());
    n.commit(r"C:\test\old".into());
    n.begin(r"C:\test\old\child".into(), None);
    n.commit(r"C:\test\old\child".into());
    n.begin(r"C:\test\old\other".into(), None);
    n.relocate(
        std::path::Path::new(r"c:\TEST\OLD"),
        std::path::Path::new(r"C:\test\new"),
    );
    assert_eq!(n.current, PathBuf::from(r"C:\test\new\child"));
    assert_eq!(n.loading, Some(PathBuf::from(r"C:\test\new\other")));
    assert_eq!(n.entries()[0].path, PathBuf::from(r"C:\test\new"));
    assert!(oriel_ui::pane::rename::relocate(
        std::path::Path::new(r"C:\test\older"),
        std::path::Path::new(r"C:\test\old"),
        std::path::Path::new(r"C:\test\new")
    )
    .is_none());
}

#[test]
fn watcher_root_sync_keeps_renamed_nested_focus_anchor_and_folder_size() {
    let mut m = model();
    m.set_tree_enabled(true);
    let p = m.toggle_expanded(2).unwrap();
    m.tree_loaded(&p, Ok(model().listing.unwrap()));
    let id = m
        .indices
        .iter()
        .copied()
        .find(|&id| id >= oriel_ui::pane::tree::BASE)
        .unwrap();
    m.selection.click(&m.indices, id, false, false);
    m.folder_sizes.insert(id, (400, "400 B".into()));
    let before = m.selection.clone();
    m.rename_item(id, "renamed", Some(&before)).unwrap();
    let root = m.root.clone();
    m.sync_listing(model().listing.unwrap(), &root, &root);
    assert_eq!(m.selection.focus, Some(id));
    assert_eq!(m.selection.anchor, Some(id));
    assert!(m.selection.selected.contains(&id));
    assert_eq!(m.folder_sizes[&id].0, 400);
    let children = m.tree.children(&p).unwrap().0.clone();
    m.tree_loaded(&p, Ok(children));
    let next = m.selection.focus.unwrap();
    assert_ne!(next, id);
    assert_eq!(m.entry(next).unwrap().name_string(), "renamed");
    assert_eq!(m.folder_sizes[&next].0, 400);
}
