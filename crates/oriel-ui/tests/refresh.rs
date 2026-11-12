use oriel_fs::{Entry, ErrorKind, FolderListing};
use oriel_ui::{
    details::state::{error_icon, page, Delay, Page},
    strings::{EN, ZH},
};
use std::{path::Path, sync::Arc};
fn listing(names: &[&str]) -> Arc<FolderListing> {
    Arc::new(FolderListing {
        entries: names
            .iter()
            .map(|n| Entry::new(n.encode_utf16().collect(), 0, 1, 0).unwrap())
            .collect(),
        directory_mtime: 0,
        timings: Default::default(),
    })
}
#[test]
fn loading_policy_keeps_shown_list_refresh_interactive_but_delays_navigation_and_retry() {
    use oriel_ui::details::navigation::NavigationKind as Kind;
    let mut delay = Delay::default();
    delay.request(Kind::Refresh, true, 100);
    assert!(!delay.waiting());
    assert!(!delay.visible(10_000));
    assert_eq!(page(delay.visible(10_000), None, 7), Page::Rows);
    // All real navigations start a fresh delay even when replacing a refresh.
    for kind in [Kind::New, Kind::Up, Kind::Back, Kind::Forward] {
        delay.request(Kind::Refresh, true, 200);
        delay.request(kind, true, 300);
        assert!(delay.waiting());
        assert!(!delay.visible(449));
        assert!(delay.visible(450));
    }
    // F5/Retry of an error page has no shown listing and retains the spinner.
    delay.request(Kind::Refresh, false, 500);
    assert!(!delay.visible(649));
    assert!(delay.visible(650));
    // A refresh of a shown listing also cancels an older navigation delay.
    delay.request(Kind::Refresh, true, 700);
    assert!(!delay.waiting());
    assert!(!delay.visible(10_000));
}

#[test]
fn loading_delay_fast_slow_superseded_and_completed() {
    let mut d = Delay::default();
    d.begin(100);
    assert!(!d.visible(249));
    assert!(d.visible(250));
    d.begin(230);
    assert!(!d.visible(379));
    assert!(d.visible(380));
    d.finish();
    assert!(!d.visible(1000));
    d.begin(1000);
    d.finish();
    assert!(!d.visible(1150));
    assert_eq!(page(false, None, 0), Page::Empty);
    assert_eq!(page(true, None, 10), Page::Loading);
    assert_eq!(page(false, None, 1), Page::Rows);
    for kind in [
        ErrorKind::AccessDenied,
        ErrorKind::PathTooLong,
        ErrorKind::FolderNotFound,
        ErrorKind::NetworkPathNotFound,
        ErrorKind::NetworkDisconnected,
        ErrorKind::LoadFailed,
    ] {
        assert_eq!(page(false, Some(kind), 0), Page::Error(kind));
        assert!(!EN.folder_error(kind).is_empty());
        assert!(!ZH.folder_error(kind).is_empty());
        assert_ne!(EN.folder_error(kind), ZH.folder_error(kind));
        assert_ne!(error_icon(kind), 0);
    }
    assert_eq!(EN.retry, "Retry");
    assert_eq!(ZH.retry, "重试");
}
#[test]
fn diff_sync_preserves_renamed_selection_anchor_focus_scroll_and_typeahead() {
    let mut d = oriel_ui::views::testing::Harness::details(&EN);
    d.layout([0., 0., 1000., 150.], 96);
    let old = listing(&[
        "a.exe", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt", "g.txt",
    ]);
    d.set_listing(old);
    d.m.selection.click(&d.m.indices, 0, false, false);
    d.v.y.jump(70., d.max_y());
    d.m.typeahead.input('a', 1, |a, b| a == b);
    let p = Path::new("C:\\test");
    let report = d.sync_listing(
        listing(&[
            "renamed.exe",
            "b.txt",
            "c.txt",
            "d.txt",
            "e.txt",
            "f.txt",
            "g.txt",
        ]),
        p,
        p,
    );
    assert_eq!(report.renamed, 1);
    assert_eq!(d.m.selection.focus, Some(0));
    assert_eq!(d.m.selection.anchor, Some(0));
    assert!(d.m.selection.selected.contains(&0));
    assert_eq!(d.v.y.position, 70.);
    assert_eq!(d.m.typeahead.buffer(), "a");
    let report = d.sync_listing(
        listing(&[
            "new.txt",
            "renamed.exe",
            "c.txt",
            "d.txt",
            "e.txt",
            "f.txt",
            "g.txt",
        ]),
        p,
        p,
    );
    assert_eq!(d.m.selection.focus, Some(1));
    assert!(d.m.selection.selected.contains(&1));
    assert_eq!(report.entries, 7);
    d.sync_listing(listing(&["renamed.exe", "only.txt"]), p, p);
    assert_eq!(d.m.selection.focus, Some(0));
    assert_eq!(d.m.selection.selected.len(), 1);
    d.sync_listing(listing(&["only.txt"]), p, p);
    assert!(d.m.selection.selected.is_empty());
}
#[test]
fn remap_keeps_ready_per_file_icons_and_requests_only_new_rows() {
    use oriel_shell::{IconBitmap, IconSize};
    use oriel_ui::details::icons::{IconStore, FILE_KEY};
    let mut store = IconStore::default();
    let old = listing(&["a.exe"]);
    let _ = store.plan(&old.entries, &[0], 0..1, Path::new("C:\\test"));
    let bitmap = IconBitmap {
        width: 16,
        height: 16,
        stride: 64,
        pixels: vec![255; 1024].into(),
    };
    store.accept(store.generation, FILE_KEY, Ok(bitmap));
    let generation = store.generation;
    store.remap(&[Some(1)]);
    assert!(store.generation > generation);
    assert_eq!(store.size(), IconSize::new(16));
    let new = listing(&["b.exe", "a.exe"]);
    let batch = store
        .plan(&new.entries, &[0, 1], 0..2, Path::new("C:\\test"))
        .unwrap();
    assert_eq!(
        batch
            .iter()
            .filter(|r| r.key & FILE_KEY != 0)
            .map(|r| r.key)
            .collect::<Vec<_>>(),
        [FILE_KEY]
    );
}

#[test]
fn type_name_completion_after_sync_does_not_clear_typeahead_or_move_scroll() {
    let mut d = oriel_ui::views::testing::Harness::details(&EN);
    d.layout([0., 0., 1000., 150.], 96);
    d.set_listing(listing(&[
        "a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt", "g.txt",
    ]));
    d.m.order.column = oriel_fs::SortColumn::Type;
    d.m.typeahead.input('a', 1, |a, b| a == b);
    d.v.y.jump(70., d.max_y());
    d.type_names_changed();
    assert_eq!(d.m.typeahead.buffer(), "a");
    assert_eq!(d.v.y.position, 70.);
}
#[test]
fn sync_replacement_reapplies_sort_hidden_filter_and_name_selection() {
    let mut d = oriel_ui::views::testing::Harness::details(&EN);
    d.layout([0., 0., 900., 300.], 96);
    d.set_listing(listing(&["a.txt", "b.txt", "c.txt"]));
    d.m.selection.click(&d.m.indices, 1, false, false);
    d.m.order.direction = oriel_fs::SortDirection::Descending;
    let mut next = FolderListing {
        entries: vec![
            Entry::new("B.TXT".encode_utf16().collect(), 0, 1, 0).unwrap(),
            Entry::new("z.txt".encode_utf16().collect(), 2, 1, 0).unwrap(),
            Entry::new("d.txt".encode_utf16().collect(), 0, 1, 0).unwrap(),
        ],
        directory_mtime: 0,
        timings: Default::default(),
    };
    d.sync_listing(
        Arc::new(FolderListing {
            entries: next.entries.clone(),
            directory_mtime: 0,
            timings: Default::default(),
        }),
        Path::new("C:\\old"),
        Path::new("C:\\other"),
    );
    assert_eq!(d.m.indices, [2, 0]);
    assert_eq!(d.m.selection.focus, Some(0));
    assert!(d.m.selection.selected.contains(&0));
    d.set_show_hidden(true);
    next.entries
        .push(Entry::new("e.txt".encode_utf16().collect(), 0, 1, 0).unwrap());
    d.sync_listing(
        Arc::new(next),
        Path::new("C:\\other"),
        Path::new("C:\\other"),
    );
    assert_eq!(d.m.indices, [1, 3, 2, 0]);
}

#[test]
fn error_result_commit_retry_and_back_keep_history_and_saved_view() {
    use oriel_ui::details::navigation::{Navigation, NavigationKind as Kind, ViewState};
    let mut n = Navigation::new("C:\\old".into());
    n.commit("C:\\old".into()).unwrap();
    let view = ViewState {
        scroll_y: 56.,
        focus: Some(vec![65]),
    };
    n.save_view(view.clone());
    n.request("C:\\missing".into(), Kind::New, None);
    n.commit("C:\\missing".into()).unwrap();
    assert!(n.can_back());
    assert!(n.can_up());
    assert_eq!(n.entries().len(), 2);
    n.request(n.current.clone(), Kind::Refresh, None);
    n.commit(n.current.clone()).unwrap();
    assert_eq!(n.entries().len(), 2);
    n.step(Kind::Back);
    assert_eq!(n.commit("C:\\old".into()).unwrap().view, view);
}
