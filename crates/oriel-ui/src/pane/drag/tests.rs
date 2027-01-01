use super::*;
use crate::views::{testing::Harness, Metrics, View, ViewMode};
use oriel_fs::{Entry, FolderListing, Timings};
use std::sync::Arc;

fn listing(rows: &[(&str, bool)]) -> Arc<FolderListing> {
    Arc::new(FolderListing {
        entries: rows
            .iter()
            .map(|(n, dir)| {
                Entry::new(
                    n.encode_utf16().collect(),
                    if *dir { 0x10 } else { 0 },
                    3,
                    0,
                )
                .unwrap()
            })
            .collect(),
        directory_mtime: 0,
        timings: Timings::default(),
    })
}
fn p(s: &str) -> PathBuf {
    PathBuf::from(s)
}

#[test]
fn details_groups_hide_nested_selection_from_delete_and_drag() {
    use crate::views::checkbox::{header_state, Header};
    let mut owned = current_folder_tests::pane(ViewMode::Details, false);
    let mut pane = owned.as_pane();
    pane.s.views.details.prefs().borrow_mut().prefs.group_by = group::GroupBy::Size;
    pane.apply_grouping();
    let m = &mut pane.s.model;
    m.set_listing(listing(&[
        ("dir", true),
        ("a.txt", false),
        ("b.txt", false),
    ]));
    let path = m.toggle_expanded(0).unwrap();
    assert!(m.tree_loaded(&path, Ok(listing(&[("child.txt", false)]))));
    assert_eq!(m.indices.len(), 4);
    let child = m.indices[1];
    assert_eq!(m.depth(1), 1);
    m.selection.click(&m.indices, 1, false, false);
    m.selection.click(&m.indices, child, true, false);
    assert!(m.toggle_group(0));
    assert_eq!(m.indices, [1, 2]);
    assert_eq!(m.selection.focus, Some(1));
    assert_ne!(m.selection.anchor, Some(child));
    assert_eq!(m.selection.selected.len(), 1);
    assert_eq!(header_state(&m.selection, &m.indices), Header::Some);
    let delete = pane.toolbar_target().unwrap();
    assert_eq!(delete.items.len(), 1);
    assert_eq!(delete.items[0].id, 1);
    assert_eq!(pane.drag_capture().unwrap(), delete);

    let m = &mut pane.s.model;
    let v = &mut pane.s.views.details;
    v.layout(m, [0., 0., 600., 300.], 96, Metrics::default());
    v.select_all(m);
    assert_eq!(header_state(&m.selection, &m.indices), Header::All);
    assert_eq!(m.selection.selected.len(), 2);
    m.selection.selected.clear();
    let mut marquee = crate::views::marquee::Marquee::default();
    assert!(marquee.press_in_view(v, m, [500., 240.], false, false));
    assert!(marquee.update_view(v, m, [5., v.body()[1]], 1.));
    marquee.release_in_view(m);
    assert_eq!(m.selection.selected, [1, 2].into());
    v.key_move(m, selection::Move::End, false, false);
    assert_eq!(m.selection.focus, Some(2));
    v.key_move(m, selection::Move::Home, false, true);
    assert_eq!(m.selection.selected.len(), 2);
    assert!(m.toggle_group(1));
    assert_eq!(header_state(&m.selection, &m.indices), Header::None);
    assert!(m.selection.selected.is_empty());
    assert!(m.selection.focus.is_none());
    assert!(pane.toolbar_target().unwrap().items.is_empty());
    assert!(pane.drag_capture().unwrap().items.is_empty());
    let m = &mut pane.s.model;
    assert!(m.toggle_group(0));
    assert_eq!(m.indices, [0, child]);
    assert_eq!(m.depth(1), 1);
    assert!(m.selection.selected.is_empty());
}

/// Client centre of the item at `position` of a laid-out view.
fn centre(v: &dyn View, m: &FolderModel, position: usize) -> [f32; 2] {
    let c = v.cell_rect(m, position).unwrap();
    let (b, s) = (v.body(), v.scroll_offset());
    [
        b[0] + (c[0] + c[2]) * 0.5 - s[0],
        b[1] + (c[1] + c[3]) * 0.5 - s[1],
    ]
}
fn position_of(m: &FolderModel, name: &str) -> usize {
    m.indices
        .iter()
        .position(|&id| m.entry(id).unwrap().name_string() == name)
        .unwrap()
}

#[test]
fn target_resolution_folder_file_blank_nothing() {
    let folder = Spot::Item {
        id: 3,
        position: 1,
        path: p(r"D:\w\docs"),
        is_dir: true,
        column: Some(2),
    };
    assert_eq!(
        resolve_target(&folder),
        Some(DropTo {
            folder: p(r"D:\w\docs"),
            highlight: Some(Highlight {
                column: Some(2),
                id: 3,
                position: 1
            })
        })
    );
    let file = Spot::Item {
        id: 4,
        position: 0,
        path: p(r"D:\w\docs\deep\a.txt"),
        is_dir: false,
        column: None,
    };
    let to = resolve_target(&file).unwrap();
    assert_eq!(
        to.folder,
        p(r"D:\w\docs\deep"),
        "a nested file → its own folder"
    );
    assert_eq!(to.highlight, None);
    let blank = Spot::Blank {
        folder: p(r"D:\w"),
        column: Some(0),
    };
    assert_eq!(resolve_target(&blank).unwrap().folder, p(r"D:\w"));
    assert_eq!(resolve_target(&Spot::Nothing), None);
}

#[test]
fn spots_in_details_list_icon_with_nested_rows() {
    let root = p(r"D:\codex\w");
    let mut h = Harness::details(&crate::strings::EN);
    h.m.root = root.clone();
    h.m.set_tree_enabled(true);
    h.set_listing(listing(&[("docs", true), ("b.txt", false)]));
    let docs = h.m.indices[position_of(&h.m, "docs")];
    let load = h.m.toggle_expanded(docs).unwrap();
    assert!(h
        .m
        .tree_loaded(&load, Ok(listing(&[("inner", true), ("n.txt", false)]))));
    h.v.refresh(&h.m);
    h.layout([0.0, 0.0, 800.0, 600.0], 96);
    // Folder row → that folder; nested folder row → the nested folder; nested file → docs.
    for (name, want, dir) in [
        ("docs", r"D:\codex\w\docs", true),
        ("inner", r"D:\codex\w\docs\inner", true),
        ("n.txt", r"D:\codex\w\docs\n.txt", false),
        ("b.txt", r"D:\codex\w\b.txt", false),
    ] {
        let pos = position_of(&h.m, name);
        match spot_in_view(&h.v, &h.m, centre(&h.v, &h.m, pos)) {
            Spot::Item {
                path,
                is_dir,
                position,
                ..
            } => {
                assert_eq!(path, p(want), "{name}");
                assert_eq!(is_dir, dir, "{name}");
                assert_eq!(position, pos);
            }
            other => panic!("{name}: {other:?}"),
        }
    }
    assert_eq!(
        resolve_target(&spot_in_view(
            &h.v,
            &h.m,
            centre(&h.v, &h.m, position_of(&h.m, "n.txt"))
        ))
        .unwrap()
        .folder,
        p(r"D:\codex\w\docs")
    );
    // Blank below the rows → the shown folder.
    let blank = [400.0, h.v.body()[3] - 10.0];
    assert_eq!(
        spot_in_view(&h.v, &h.m, blank),
        Spot::Blank {
            folder: root.clone(),
            column: None
        }
    );
    // Outside the body (the header strip) → nothing.
    assert_eq!(spot_in_view(&h.v, &h.m, [400.0, 2.0]), Spot::Nothing);
    // Loading page → nothing.
    h.m.panel.loading = true;
    assert_eq!(spot_in_view(&h.v, &h.m, blank), Spot::Nothing);

    let mut l = Harness::list(&crate::strings::EN);
    l.m.root = root.clone();
    l.set_listing(listing(&[("docs", true), ("b.txt", false)]));
    l.layout([0.0, 0.0, 800.0, 600.0], 96);
    let pos = position_of(&l.m, "docs");
    assert!(matches!(
        spot_in_view(&l.v, &l.m, centre(&l.v, &l.m, pos)),
        Spot::Item { is_dir: true, .. }
    ));

    let mut i = Harness::icon(&crate::strings::EN, ViewMode::IconLarge);
    i.m.root = root.clone();
    i.set_listing(listing(&[("docs", true), ("b.txt", false)]));
    i.layout([0.0, 0.0, 800.0, 600.0], 144);
    let pos = position_of(&i.m, "b.txt");
    assert!(matches!(
        spot_in_view(&i.v, &i.m, centre(&i.v, &i.m, pos)),
        Spot::Item { is_dir: false, .. }
    ));
    assert_eq!(
        spot_in_view(&i.v, &i.m, [790.0, 590.0]),
        Spot::Blank {
            folder: root,
            column: None
        }
    );
}

#[test]
fn spots_over_every_miller_column() {
    use crate::views::miller::Miller;
    let mut m = FolderModel::new(&crate::strings::EN);
    let root = p(r"D:\");
    m.root = root.clone();
    m.set_listing(listing(&[
        ("first", true),
        ("second", true),
        ("z.txt", false),
    ]));
    let mut v = Miller::default();
    v.show_path(&root, &mut m, None, true, false);
    v.take_current_model(&root, &mut m);
    let first = root.join("first");
    m.root = first.clone();
    m.set_listing(listing(&[("child", true), ("c.txt", false)]));
    v.show_path(&first, &mut m, Some(&root), false, false);
    v.layout(&m, [0.0, 0.0, 900.0, 600.0], 96, Metrics::default());
    assert_eq!(v.paths(), vec![root.clone(), first.clone()]);
    // Column 0 (not the current one): its folder item and its blank area.
    let col0 = v.column_body(0).unwrap();
    let row = Metrics::default().row;
    let at = |c: [f32; 4], i: usize| [c[0] + 20.0, c[1] + row * (i as f32 + 0.5)];
    match spot_in_miller(&v, &m, at(col0, 1)) {
        Spot::Item {
            path,
            is_dir,
            column,
            ..
        } => {
            assert_eq!(path, root.join("second"));
            assert!(is_dir);
            assert_eq!(column, Some(0));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        spot_in_miller(&v, &m, [col0[0] + 20.0, col0[3] - 5.0]),
        Spot::Blank {
            folder: root.clone(),
            column: Some(0)
        }
    );
    // Column 1 (current): a file → the column folder; blank → the column folder.
    let col1 = v.column_body(1).unwrap();
    let spot = spot_in_miller(&v, &m, at(col1, 1));
    assert!(matches!(
        &spot,
        Spot::Item {
            is_dir: false,
            column: Some(1),
            ..
        }
    ));
    assert_eq!(resolve_target(&spot).unwrap().folder, first);
    assert_eq!(
        spot_in_miller(&v, &m, [col1[0] + 20.0, col1[3] - 5.0]),
        Spot::Blank {
            folder: first.clone(),
            column: Some(1)
        }
    );
    // The highlight rect sits inside its column.
    let id = match spot_in_miller(&v, &m, at(col0, 0)) {
        Spot::Item { id, position, .. } => {
            let r = v.item_rect(&m, 0, id, position).unwrap();
            assert!(r[0] >= col0[0] && r[2] <= col0[2] && r[1] >= col0[1]);
            id
        }
        other => panic!("{other:?}"),
    };
    // A stale position still finds the item.
    assert!(v.item_rect(&m, 0, id, 99).is_some());
    // Past the last column → nothing.
    assert_eq!(spot_in_miller(&v, &m, [899.0, 300.0]), Spot::Nothing);
}

#[test]
fn refusal_rules() {
    let a = p(r"D:\w\a");
    let b = p(r"D:\w\B");
    let file = p(r"D:\w\f.txt");
    let all = [a.clone(), b.clone()];
    // Onto a source or under one — any effect, any case.
    for effect in [DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_LINK] {
        assert_eq!(refusal(&all, &a, effect), Some(Refusal::IntoSelected));
        assert_eq!(
            refusal(&all, &p(r"d:\W\b\sub"), effect),
            Some(Refusal::IntoSelected)
        );
        assert_eq!(
            refusal(&all, &p(r"D:\w\b\"), effect),
            Some(Refusal::IntoSelected)
        );
    }
    // A sibling whose name only starts like a source is fine.
    assert_eq!(refusal(&all, &p(r"D:\w\ab"), DROPEFFECT_MOVE), None);
    // Same folder: move refused, copy / link allowed.
    assert_eq!(
        refusal(std::slice::from_ref(&file), &p(r"D:\W\"), DROPEFFECT_MOVE),
        Some(Refusal::SameFolder)
    );
    assert_eq!(
        refusal(std::slice::from_ref(&file), &p(r"D:\w"), DROPEFFECT_COPY),
        None
    );
    assert_eq!(
        refusal(std::slice::from_ref(&file), &p(r"D:\w"), DROPEFFECT_LINK),
        None
    );
    // Sources from two folders → not a same-folder move.
    assert_eq!(
        refusal(
            &[file.clone(), p(r"D:\x\g.txt")],
            &p(r"D:\w"),
            DROPEFFECT_MOVE
        ),
        None
    );
    // A drive root as source covers the whole drive.
    assert_eq!(
        refusal(&[p(r"E:\")], &p(r"E:\deep"), DROPEFFECT_COPY),
        Some(Refusal::IntoSelected)
    );
    // Multi-selection released on one of its folders → toast; a single item → silent.
    assert!(toast_refusal(Some(Refusal::IntoSelected), 2));
    assert!(!toast_refusal(Some(Refusal::IntoSelected), 1));
    assert!(!toast_refusal(Some(Refusal::SameFolder), 3));
    assert!(!toast_refusal(None, 3));
}

#[test]
fn spring_timer_state_machine() {
    let k = |c: usize, s: &str| SpringKey {
        column: c,
        path: p(s),
    };
    let mut s = Spring::default();
    assert_eq!(s.hover(None, 0), SpringTimer::Keep);
    assert_eq!(
        s.hover(Some(k(0, "a")), 1000),
        SpringTimer::Start(SPRING_MS)
    );
    // Same target: the timer keeps running.
    assert_eq!(s.hover(Some(k(0, "a")), 1300), SpringTimer::Keep);
    assert_eq!(s.tick(1300), (None, SpringTimer::Start(400)));
    // A different target restarts the 700 ms.
    assert_eq!(
        s.hover(Some(k(0, "b")), 1400),
        SpringTimer::Start(SPRING_MS)
    );
    assert_eq!(s.tick(1700), (None, SpringTimer::Start(400)));
    assert_eq!(s.tick(2100), (Some(k(0, "b")), SpringTimer::Stop));
    // Fired once: still hovering it does not re-arm.
    assert_eq!(s.hover(Some(k(0, "b")), 2200), SpringTimer::Keep);
    assert_eq!(s.tick(2300), (None, SpringTimer::Stop));
    // The same folder in another column is another target.
    assert_eq!(
        s.hover(Some(k(1, "b")), 2400),
        SpringTimer::Start(SPRING_MS)
    );
    // Leaving stops; coming back re-arms.
    assert_eq!(s.hover(None, 2500), SpringTimer::Stop);
    assert_eq!(s.tick(9000), (None, SpringTimer::Stop));
    assert_eq!(
        s.hover(Some(k(0, "b")), 3000),
        SpringTimer::Start(SPRING_MS)
    );
    // Drop / leave of the session.
    assert!(s.stop());
    assert!(!s.stop());
    assert_eq!(s.tick(9999), (None, SpringTimer::Stop));
}

#[test]
fn drop_description_texts() {
    use crate::strings::{EN, ZH};
    let d = description(&ZH, DROPEFFECT_MOVE, None, "docs");
    assert_eq!(
        (d.image, d.message.as_str(), d.insert.as_str()),
        (Image::Move, "移动到 %1", "docs")
    );
    let d = description(&ZH, DROPEFFECT_COPY, None, "docs");
    assert_eq!((d.image, d.message.as_str()), (Image::Copy, "复制到 %1"));
    let d = description(&ZH, DROPEFFECT_LINK, None, "docs");
    assert_eq!(
        (d.image, d.message.as_str()),
        (Image::Link, "在 %1 创建链接")
    );
    let d = description(&ZH, DROPEFFECT_NONE, None, "docs");
    assert_eq!(
        (d.image, d.message.as_str(), d.insert.as_str()),
        (Image::None, "无法放置到此处", "")
    );
    let d = description(&ZH, DROPEFFECT_MOVE, Some(Refusal::IntoSelected), "docs");
    assert_eq!(
        (d.image, d.message.as_str()),
        (Image::None, "无法将项目放入所选的项目中")
    );
    assert_eq!(
        description(&ZH, DROPEFFECT_MOVE, Some(Refusal::SameFolder), "w"),
        Description::cleared()
    );
    assert_eq!(
        description(&EN, DROPEFFECT_MOVE, None, "x").message,
        "Move to %1"
    );
    assert_eq!(
        description(&EN, DROPEFFECT_COPY, None, "x").message,
        "Copy to %1"
    );
    assert_eq!(
        description(&EN, DROPEFFECT_LINK, None, "x").message,
        "Create link in %1"
    );
    assert_eq!(display_name(&p(r"D:\w\docs")), "docs");
    assert_eq!(display_name(&p(r"D:\")), r"D:\");
}

#[test]
fn drop_jobs_per_effect() {
    use oriel_ops::jobs::JobSpec;
    let dest = p(r"D:\w\docs");
    let a = p(r"D:\x\a.txt");
    let inside = p(r"D:\W\Docs\b.txt");
    match drop_spec(DROPEFFECT_LINK, vec![a.clone()], dest.clone()) {
        Some(JobSpec::Shortcut {
            targets,
            dest: d,
            suffix,
        }) => {
            assert_eq!(
                (targets, d, suffix.as_str()),
                (vec![a.clone()], dest.clone(), "")
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        drop_spec(DROPEFFECT_COPY, vec![a.clone(), inside.clone()], dest.clone()),
        Some(JobSpec::Copy { sources, .. }) if sources.len() == 2
    ));
    // A move skips the sources already in the destination.
    assert!(matches!(
        drop_spec(DROPEFFECT_MOVE, vec![a.clone(), inside.clone()], dest.clone()),
        Some(JobSpec::Move { sources, .. }) if sources == vec![a.clone()]
    ));
    assert!(drop_spec(DROPEFFECT_MOVE, vec![inside], dest.clone()).is_none());
    assert!(drop_spec(DROPEFFECT_NONE, vec![a], dest).is_none());
}

#[test]
fn press_on_a_selected_item_defers_its_click() {
    let mut m = FolderModel::new(&crate::strings::EN);
    m.root = p(r"D:\w");
    m.set_listing(listing(&[("a", true), ("b.txt", false), ("c.txt", false)]));
    let ids = m.indices.clone();
    let e = |i: usize| Some(Item::Entry(ids[i]));
    // Unselected item: selected at once (no deferral).
    assert!(!Pane::defer_click(&m, e(0), 0));
    m.selection.click(&ids, ids[0], false, false);
    // The only selected item, plain press: nothing to defer.
    assert!(!Pane::defer_click(&m, e(0), 0));
    // Ctrl press on it: the toggle-off waits for the release (Ctrl+drag copies it).
    assert!(Pane::defer_click(&m, e(0), 8));
    m.selection.click(&ids, ids[1], true, false);
    // Multi-selection: a plain press keeps it for the drag; Shift never defers.
    assert!(Pane::defer_click(&m, e(1), 0));
    assert!(!Pane::defer_click(&m, e(1), 4));
    assert!(!Pane::defer_click(&m, e(2), 0));
    assert!(!Pane::defer_click(&m, Some(Item::Up), 0));
    assert!(!Pane::defer_click(&m, None, 0));
}

#[test]
fn sidebar_drive_drop_respects_modifiers_archive_and_refusal() {
    let dest = Path::new(r"D:\");
    let paths = [PathBuf::from(r"D:\folder\demo.txt")];
    let effect = |paths: &[PathBuf], keys, archive| {
        drive_feedback(
            &crate::strings::EN,
            paths,
            dest,
            Keys::from_state(keys),
            DROPEFFECT_MOVE | DROPEFFECT_COPY | DROPEFFECT_LINK,
            archive,
        )
        .effect
    };
    assert_eq!(effect(&paths, 0, false), DROPEFFECT_MOVE);
    assert_eq!(effect(&paths, 8, false), DROPEFFECT_COPY);
    assert_eq!(effect(&paths, 32, false), DROPEFFECT_LINK);
    assert_eq!(effect(&paths, 4, true), DROPEFFECT_COPY);
    assert_eq!(
        effect(&[PathBuf::from(r"E:\demo.txt")], 0, false),
        DROPEFFECT_COPY
    );
    assert_eq!(
        effect(&[PathBuf::from(r"D:\demo.txt")], 4, false),
        DROPEFFECT_NONE
    );
    assert_eq!(effect(&[dest.to_owned()], 8, false), DROPEFFECT_NONE);
    assert_eq!(effect(&[], 0, false), DROPEFFECT_NONE);
}
