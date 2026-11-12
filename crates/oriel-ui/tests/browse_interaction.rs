use oriel_ui::details::{
    double_click::{ClickConfig, DoubleClick},
    navigation::{parent_focus_child, Navigation},
    scroll::keep_visible,
    selection::{Move, Selection},
    typeahead::{TypeAhead, Utf16Input},
};
use std::path::{Path, PathBuf};
fn selected(s: &Selection) -> Vec<u32> {
    s.selected.iter().copied().collect()
}
fn eq(a: &[u16], b: &[u16]) -> bool {
    String::from_utf16_lossy(a).to_lowercase() == String::from_utf16_lossy(b).to_lowercase()
}

#[test]
fn extended_clicks_anchor_and_ctrl_shift_ranges() {
    let view = [5, 2, 9, 7, 1];
    let mut s = Selection::default();
    s.click(&view, 2, false, false);
    assert_eq!(selected(&s), [2]);
    assert_eq!((s.anchor, s.focus), (Some(2), Some(2)));
    s.click(&view, 7, false, true);
    assert_eq!(selected(&s), [2, 7, 9]);
    assert_eq!((s.anchor, s.focus), (Some(2), Some(7)));
    s.click(&view, 5, true, true);
    assert_eq!(selected(&s), [2, 5, 7, 9]);
    assert_eq!(s.anchor, Some(2));
    s.click(&view, 9, true, false);
    assert_eq!(selected(&s), [2, 5, 7]);
    assert_eq!((s.anchor, s.focus), (Some(9), Some(9)));
    s.click(&view, 1, false, true);
    assert_eq!(selected(&s), [1, 7, 9]);
    assert_eq!(s.anchor, Some(9));
    s.click(&view, 99, false, false);
    assert_eq!(selected(&s), [1, 7, 9]);
}
#[test]
fn keyboard_edges_paging_shift_and_control_focus_only() {
    let view = [8, 3, 6, 1, 9];
    let mut s = Selection::default();
    s.move_focus(&view, Move::Down, 2, false, false);
    assert_eq!(s.focus, Some(8));
    s.move_focus(&view, Move::Up, 2, false, false);
    assert_eq!(selected(&s), [8]);
    s.move_focus(&view, Move::PageDown, 2, false, false);
    assert_eq!((s.focus, s.anchor), (Some(6), Some(6)));
    s.move_focus(&view, Move::End, 2, false, true);
    assert_eq!(selected(&s), [1, 6, 9]);
    assert_eq!(s.anchor, Some(6));
    s.move_focus(&view, Move::Home, 2, true, false);
    assert_eq!(s.focus, Some(8));
    assert_eq!(selected(&s), [1, 6, 9]);
    assert_eq!(s.anchor, Some(6));
    s.move_focus(&view, Move::Down, 2, true, true);
    assert_eq!(selected(&s), [1, 3, 6, 9]);
    s.move_focus(&view, Move::PageUp, 20, false, false);
    assert_eq!(selected(&s), [8]);
    s.move_focus(&view, Move::End, 0, false, false);
    s.move_focus(&view, Move::Down, 1, false, false);
    assert_eq!(s.focus, Some(9));
    s.move_focus(&[], Move::Down, 1, false, false);
    assert!(s.selected.is_empty());
    assert_eq!(s.focus, None);
}
#[test]
fn space_select_all_empty_click_and_reordered_or_disappearing_rows() {
    let view = [4, 1, 8];
    let mut s = Selection {
        focus: Some(1),
        ..Default::default()
    };
    s.space(false);
    assert_eq!(selected(&s), [1]);
    s.space(true);
    assert!(s.selected.is_empty());
    s.select_all(&view);
    assert_eq!(selected(&s), [1, 4, 8]);
    s.retain(&[8, 4, 1]);
    assert_eq!(selected(&s), [1, 4, 8]);
    assert_eq!(s.focus, Some(1));
    assert_eq!(s.anchor, Some(1));
    s.empty_click(true);
    assert_eq!(selected(&s), [1, 4, 8]);
    s.empty_click(false);
    assert!(s.selected.is_empty());
    assert_eq!(s.focus, Some(1));
    s.select_all(&view);
    s.retain(&[8, 4]);
    assert_eq!(selected(&s), [4, 8]);
    assert_eq!(s.focus, None);
    assert_eq!(s.anchor, None);
    s.click(&[8, 4], 4, false, true);
    assert_eq!(selected(&s), [4]);
    assert_eq!(s.anchor, Some(4));
}
#[test]
fn focused_row_scrolls_minimally_into_view() {
    assert_eq!(keep_visible(28.0, 84.0, 28.0, 2, 10), 28.0);
    assert_eq!(keep_visible(56.0, 84.0, 28.0, 0, 10), 0.0);
    assert_eq!(keep_visible(0.0, 84.0, 28.0, 4, 10), 56.0);
    assert_eq!(keep_visible(0.0, 84.0, 28.0, 9, 10), 196.0);
    assert_eq!(keep_visible(100.0, 84.0, 28.0, 0, 0), 0.0);
}
#[test]
fn double_click_requires_same_row_time_and_position_and_resets_after_pair() {
    let c = ClickConfig {
        time_ms: 500,
        width: 8,
        height: 8,
    };
    let mut d = DoubleClick::default();
    assert!(!d.press(Some(2), 100, [10, 10], c));
    assert!(d.press(Some(2), 500, [13, 12], c));
    assert!(!d.press(Some(2), 600, [10, 10], c));
    assert!(!d.press(Some(3), 700, [10, 10], c));
    assert!(!d.press(Some(3), 800, [30, 10], c));
    assert!(!d.press(Some(3), 1400, [30, 10], c));
    d.press(None, 1500, [30, 10], c);
    assert!(!d.press(Some(3), 1600, [30, 10], c));
    let mut d = DoubleClick::default();
    d.press(Some(1), u32::MAX - 10, [0, 0], c);
    assert!(d.press(Some(1), 10, [0, 0], c));
}
#[test]
fn typeahead_cycles_wraps_matches_cjk_and_preserves_space_in_a_live_buffer() {
    let names: Vec<Vec<u16>> = ["Alpha", "ALPINE", "Beta", "中文", "中文名", "a b"]
        .map(|s| s.encode_utf16().collect())
        .into();
    let view = [0, 1, 2, 3, 4, 5];
    let mut t = TypeAhead::default();
    assert!(t.input('a', 0, eq));
    assert_eq!(
        t.find(&view, Some(0), |id| names[id as usize].as_slice(), eq),
        Some(1)
    );
    t.input('A', 100, eq);
    assert_eq!(t.buffer(), "a");
    assert_eq!(
        t.find(&view, Some(1), |id| names[id as usize].as_slice(), eq),
        Some(5)
    );
    assert_eq!(
        t.find(&view, Some(5), |id| names[id as usize].as_slice(), eq),
        Some(0)
    );
    t.input(' ', 200, eq);
    t.input('b', 300, eq);
    assert_eq!(t.buffer(), "a b");
    assert_eq!(
        t.find(&view, None, |id| names[id as usize].as_slice(), eq),
        Some(5)
    );
    t.input('中', 1100, eq);
    assert_eq!(t.buffer(), "中");
    assert_eq!(
        t.find(&view, Some(3), |id| names[id as usize].as_slice(), eq),
        Some(4)
    );
    t.input('文', 1101, eq);
    // An extended buffer keeps the focused row while it still matches.
    assert_eq!(
        t.find(&view, Some(4), |id| names[id as usize].as_slice(), eq),
        Some(4)
    );
    assert_eq!(
        t.find(&view, Some(2), |id| names[id as usize].as_slice(), eq),
        Some(3)
    );
    let mut extend = TypeAhead::default();
    extend.input('a', 5000, eq);
    assert_eq!(
        extend.find(&view, Some(5), |id| names[id as usize].as_slice(), eq),
        Some(0)
    );
    extend.input('l', 5100, eq);
    assert_eq!(
        extend.find(&view, Some(0), |id| names[id as usize].as_slice(), eq),
        Some(0)
    );
    assert!(!t.input(' ', 1901, eq));
    assert_eq!(t.buffer(), "");
    assert!(!t.input('\n', 1902, eq));
    t.input('z', 1903, eq);
    assert_eq!(
        t.find(&view, None, |id| names[id as usize].as_slice(), eq),
        None
    );
}
#[test]
fn utf16_commits_handle_surrogate_pairs_and_single_unit_cjk() {
    let mut input = Utf16Input::default();
    assert_eq!(input.feed(0xd83d), None);
    assert_eq!(input.feed(0xde00), Some('😀'));
    assert_eq!(input.feed('中' as u16), Some('中'));
    assert_eq!(input.feed(0xdc00), None);
    assert_eq!(input.feed(0xd800), None);
    assert_eq!(input.feed('a' as u16), Some('a'));
}
#[test]
fn navigate_current_or_loading_is_noop_and_parent_remembers_child() {
    let mut n = Navigation::new(PathBuf::from("D:\\Folder"));
    assert!(!n.begin(PathBuf::from("d:/FOLDER/"), None));
    assert!(n.begin(PathBuf::from("D:\\Folder\\子目录"), None));
    assert!(!n.begin(PathBuf::from("d:\\folder\\子目录"), None));
    assert_eq!(n.current, Path::new("D:\\Folder"));
    n.finish(PathBuf::from("D:\\Folder\\子目录"));
    let (parent, child) = n.parent_target().unwrap();
    assert_eq!(parent, PathBuf::from("D:\\Folder"));
    assert_eq!(String::from_utf16_lossy(&child), "子目录");
    assert!(n.begin(parent.clone(), Some(child.clone())));
    assert_eq!(n.finish(parent), Some(child));
    assert!(Navigation::new(PathBuf::from("C:\\"))
        .parent_target()
        .is_none());
    let listing = oriel_fs::FolderListing {
        entries: vec![oriel_fs::Entry::new("子目录".encode_utf16().collect(), 16, 0, 0).unwrap()],
        directory_mtime: 0,
        timings: Default::default(),
    };
    assert_eq!(
        parent_focus_child(&listing, &[0], &"子目录".encode_utf16().collect::<Vec<_>>()),
        Some(0)
    );
    assert_eq!(
        parent_focus_child(&listing, &[], &"子目录".encode_utf16().collect::<Vec<_>>()),
        None
    );
}

#[test]
fn details_resort_retains_identities_and_replacement_resets_scroll_and_focus() {
    use oriel_ui::strings;
    use std::sync::Arc;
    let entries = (0..100)
        .map(|i| {
            oriel_fs::Entry::new(format!("item{i}.txt").encode_utf16().collect(), 0, i, 0).unwrap()
        })
        .collect();
    let listing = Arc::new(oriel_fs::FolderListing {
        entries,
        directory_mtime: 0,
        timings: Default::default(),
    });
    let mut view = oriel_ui::views::testing::Harness::details(&strings::EN);
    view.layout([0.0, 0.0, 1000.0, 300.0], 96);
    view.set_listing(listing.clone());
    view.m.selection.click(&view.m.indices, 40, false, false);
    view.m.selection.click(&view.m.indices, 70, true, false);
    view.ensure_focus_visible();
    let before = (
        view.m.selection.selected.clone(),
        view.m.selection.focus,
        view.m.selection.anchor,
    );
    view.pointer_down(20.0, 10.0);
    assert_eq!(
        (
            view.m.selection.selected.clone(),
            view.m.selection.focus,
            view.m.selection.anchor
        ),
        before
    );
    view.key_move(Move::End, true, false);
    assert!(view.v.y.position > 0.0);
    view.set_listing(listing);
    assert!(view.m.selection.selected.is_empty());
    assert_eq!(view.m.selection.anchor, None);
    assert_eq!(view.m.selection.focus, view.m.indices.first().copied());
    assert_eq!(view.v.y.position, 0.0);
}
#[test]
fn selection_backgrounds_distinguish_hover_selection_and_inactivity() {
    use oriel_ui::details::selection::row_background;
    let normal = row_background(0xffffff, false, false, true);
    let hover = row_background(0xffffff, true, false, true);
    let selected = row_background(0xffffff, false, true, true);
    let both = row_background(0xffffff, true, true, true);
    let inactive = row_background(0xffffff, false, true, false);
    assert_eq!(normal, 0xffffff);
    assert_ne!(normal, hover);
    assert_ne!(hover, selected);
    assert_ne!(selected, both);
    assert_ne!(selected, inactive);
}
#[test]
fn navigation_failure_drops_pending_return_and_a_new_request_can_retry() {
    let mut n = Navigation::new(PathBuf::from("D:\\one"));
    assert!(n.begin(PathBuf::from("D:\\two"), Some(vec![1])));
    n.fail();
    assert_eq!(n.current, Path::new("D:\\one"));
    assert!(n.loading.is_none());
    assert!(n.begin(PathBuf::from("D:\\two"), None));
    assert_eq!(n.finish(PathBuf::from("D:\\two")), None);
}
