use oriel_ui::details::{
    breadcrumb::{fit, segments, title},
    navigation::{address_input, Navigation, NavigationKind as Kind, ViewState},
};
use std::path::{Path, PathBuf};

fn visit(n: &mut Navigation, path: &str) {
    assert!(n.request(path.into(), Kind::New, None));
    assert!(n.commit(path.into()).is_some());
}
fn committed(path: &str) -> Navigation {
    let mut navigation = Navigation::new(path.into());
    navigation.commit(path.into()).unwrap();
    navigation
}

#[test]
fn startup_target_superseded_before_any_result_never_enters_history() {
    let mut n = Navigation::new("C:\\slow-start".into());
    assert!(n.entries().is_empty());
    assert!(n.request("C:\\next".into(), Kind::New, None));
    assert!(n.commit("C:\\slow-start".into()).is_none());
    n.commit("C:\\next".into()).unwrap();
    assert_eq!(n.entries().len(), 1);
    assert!(!n.can_back());
}

#[test]
fn history_commits_results_truncates_forward_and_deduplicates_keys() {
    let mut n = committed("C:\\a");
    assert!(!n.request("c:/A/".into(), Kind::New, None));
    visit(&mut n, "C:\\b");
    visit(&mut n, "C:\\c");
    assert!(n.step(Kind::Back));
    assert_eq!(n.current, Path::new("C:\\c"));
    assert!(!n.step(Kind::Back)); // committed-index policy; same pending target
    assert!(n.commit("C:\\b".into()).is_some());
    assert!(n.can_forward());
    visit(&mut n, "C:\\d");
    assert!(!n.can_forward());
    assert_eq!(n.entries().len(), 3);
    assert!(n.step(Kind::Back));
    n.commit("C:\\b".into()).unwrap();
    assert!(n.step(Kind::Forward));
    n.commit("C:\\d".into()).unwrap();
    assert_eq!(n.index(), 2);
}

#[test]
fn superseded_results_never_commit_and_history_is_capped_at_100() {
    let mut n = committed("C:\\start");
    assert!(n.request("C:\\old".into(), Kind::New, None));
    assert!(n.request("C:\\new".into(), Kind::New, None));
    assert!(n.commit("C:\\old".into()).is_none());
    assert_eq!(n.entries().len(), 1);
    n.commit("C:\\new".into()).unwrap();
    for i in 0..110 {
        visit(&mut n, &format!("C:\\{i}"));
    }
    assert_eq!(n.entries().len(), 100);
    assert_eq!(n.index(), 99);
    assert_eq!(n.entries()[0].path, PathBuf::from("C:\\10"));
}

#[test]
fn each_entry_keeps_dip_scroll_and_utf16_focus_refresh_does_not_append() {
    let mut n = committed("C:\\a");
    let a = ViewState {
        scroll_y: 140.0,
        focus: Some(vec![0x4e2d, 0xd800]),
    };
    n.save_view(a.clone());
    visit(&mut n, "C:\\b");
    n.save_view(ViewState {
        scroll_y: 28.0,
        focus: Some(vec![98]),
    });
    assert!(n.step(Kind::Back));
    assert_eq!(n.commit("C:\\a".into()).unwrap().view, a);
    assert!(n.request("C:\\a".into(), Kind::Refresh, None));
    assert_eq!(n.commit("C:\\a".into()).unwrap().kind, Kind::Refresh);
    assert_eq!(n.entries().len(), 2);
    assert!(n.step(Kind::Forward));
    assert_eq!(n.commit("C:\\b".into()).unwrap().view.scroll_y, 28.0);
}

#[test]
fn drive_and_unc_share_roots_have_no_up_and_failure_keeps_history() {
    for path in ["C:\\", "\\\\server\\share", "\\\\server\\share\\"] {
        let n = Navigation::new(path.into());
        assert!(!n.can_up(), "{path}");
        assert!(!n.can_back());
        assert!(!n.can_forward());
    }
    let mut n = committed("\\\\server\\share\\child");
    assert!(n.can_up());
    let (parent, child) = n.parent_target().unwrap();
    assert!(n.request(parent, Kind::Up, Some(child)));
    n.fail();
    assert_eq!(n.entries().len(), 1);
    assert!(n.loading.is_none());
}

#[test]
fn breadcrumbs_carry_full_paths_drive_unc_and_extended_prefixes() {
    for (input, labels) in [
        ("C:\\Windows\\System32", vec!["C:\\", "Windows", "System32"]),
        (
            "\\\\server\\share\\a\\b",
            vec!["\\\\server\\share", "a", "b"],
        ),
        ("\\\\?\\C:\\Windows", vec!["C:\\", "Windows"]),
        (
            "\\\\?\\UNC\\server\\share\\a",
            vec!["\\\\server\\share", "a"],
        ),
    ] {
        let s = segments(Path::new(input));
        assert_eq!(
            s.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
            labels
        );
        assert_eq!(
            s.last().unwrap().path,
            address_input(input, Path::new("C:\\")).unwrap()
        );
    }
}

#[test]
fn fitting_uses_full_widths_keeps_last_and_reserves_empty_edit_target() {
    let widths = [40.0, 80.0, 100.0];
    let wide = fit(&widths, 284.0);
    assert_eq!(
        wide.iter().map(|p| p.index).collect::<Vec<_>>(),
        [Some(0), Some(1), Some(2)]
    );
    assert_eq!(
        wide.iter().map(|p| p.width).sum::<f32>() + 24.0 + 40.0,
        284.0
    );
    let narrow = fit(&widths, 180.0);
    assert_eq!(
        narrow.iter().map(|p| p.index).collect::<Vec<_>>(),
        [None, Some(2)]
    );
    assert!(!narrow.last().unwrap().ellipsized);
    let tiny = fit(&widths, 50.0);
    assert_eq!(tiny.last().unwrap().index, Some(2));
    assert!(tiny.last().unwrap().ellipsized);
    assert_eq!(fit(&widths, 180.0), narrow);
    assert_eq!(fit(&widths, 284.0), wide);
    assert!(fit(&[], 100.0).is_empty());
    // The optional 40-DIP edit target must never force needless ellipsis of
    // the current folder when collapse + its complete label still fits.
    let tight = fit(&[50.0, 100.0], 140.0);
    assert_eq!(tight.last().unwrap().width, 100.0);
    assert!(!tight.last().unwrap().ellipsized);
    let tighter = fit(&[50.0, 100.0], 120.0);
    assert_eq!(tighter.len(), 1);
    assert_eq!(tighter[0].width, 100.0);
}

#[test]
fn title_and_submit_outcomes_use_the_same_lexical_path_policy() {
    for (path, expected) in [
        ("C:\\Windows\\System32", "System32 - OrielFolder Dev"),
        ("C:\\", "C:\\ - OrielFolder Dev"),
        ("\\\\server\\share\\", "\\\\server\\share - OrielFolder Dev"),
    ] {
        assert_eq!(title(Path::new(path), "OrielFolder Dev"), expected);
    }
    assert_eq!(title(Path::new("C:\\a"), "OrielFolder"), "a - OrielFolder");
    assert_eq!(
        address_input("\"..\\中文\\\"", Path::new("C:\\base\\child")).unwrap(),
        PathBuf::from("C:\\base\\中文")
    );
    assert_eq!(
        address_input("%SystemRoot%", Path::new("C:\\")).unwrap(),
        oriel_fs::resolve_path("%SystemRoot%", Path::new("C:\\")).unwrap()
    );
    for input in [
        "",
        "C:relative",
        "shell:RecycleBinFolder",
        "bad|name",
        "\\\\server",
    ] {
        assert!(address_input(input, Path::new("C:\\")).is_err(), "{input}");
    }
}

fn listing(names: &[String]) -> std::sync::Arc<oriel_fs::FolderListing> {
    std::sync::Arc::new(oriel_fs::FolderListing {
        entries: names
            .iter()
            .map(|n| oriel_fs::Entry::new(n.encode_utf16().collect(), 0, 0, 0).unwrap())
            .collect(),
        directory_mtime: 0,
        timings: Default::default(),
    })
}

#[test]
fn history_restores_file_focus_and_dip_scroll_clamped_across_dpi() {
    use oriel_ui::strings;
    let names: Vec<_> = (0..100).map(|i| format!("item{i:03}.txt")).collect();
    let mut d = oriel_ui::views::testing::Harness::details(&strings::EN);
    d.layout([0.0, 0.0, 1000.0, 300.0], 96);
    d.set_listing(listing(&names));
    d.m.selection.click(&d.m.indices, 40, false, false);
    d.v.y.jump(560.0, d.max_y());
    let state = d.view_state();
    d.set_listing(listing(&names));
    d.layout([0.0, 0.0, 1500.0, 450.0], 144);
    d.restore_view(&state);
    assert_eq!(d.m.selection.focus, Some(40));
    assert_eq!(
        d.m.selection.selected.iter().copied().collect::<Vec<_>>(),
        [40]
    );
    assert_eq!(d.v.y.position, 840.0);
    // Restoring the rows must also update the cached thumb used for drawing
    // and pointer capture (144 DPI: 21px bar, 42px header, 36px minimum thumb).
    let bar = oriel_ui::details::scroll::Bar::new(
        [1479.0, 42.0, 1500.0, 450.0],
        false,
        d.height(),
        4200.0,
        840.0,
        36.0,
    );
    assert!(d.pointer_down(1490.0, (bar.thumb[1] + bar.thumb[3]) * 0.5));
    d.release();
    d.restore_view(&ViewState {
        scroll_y: 1e6,
        ..state
    });
    assert_eq!(d.v.y.position, d.max_y());
    d.restore_view(&ViewState {
        scroll_y: 100.0,
        focus: Some("gone".encode_utf16().collect()),
    });
    assert_eq!(d.m.selection.focus, d.m.indices.first().copied());
    assert_eq!(d.v.y.position, 0.0);
    assert!(d.m.selection.selected.is_empty());
}

#[test]
fn refresh_preserves_names_even_when_entry_ids_change_and_drops_deleted_names() {
    use oriel_ui::strings;
    let names: Vec<_> = (0..100).map(|i| format!("item{i:03}.txt")).collect();
    let mut d = oriel_ui::views::testing::Harness::details(&strings::EN);
    d.layout([0.0, 0.0, 1000.0, 300.0], 96);
    d.set_listing(listing(&names));
    d.m.selection.click(&d.m.indices, 40, false, false);
    d.m.selection.click(&d.m.indices, 70, true, false);
    d.v.y.jump(560.0, d.max_y());
    let mut changed = names.clone();
    changed.reverse();
    changed.retain(|n| n != "item040.txt");
    d.refresh_listing(listing(&changed));
    let focused = d.m.selection.focus.unwrap();
    assert_eq!(
        d.m.listing.as_ref().unwrap().entries[focused as usize].name_string(),
        "item070.txt"
    );
    assert_eq!(d.m.selection.selected.len(), 1);
    assert_eq!(d.v.y.position, 560.0);
    let bar = oriel_ui::details::scroll::Bar::new(
        [986.0, 28.0, 1000.0, 300.0],
        false,
        d.height(),
        99.0 * 28.0,
        560.0,
        24.0,
    );
    assert!(d.pointer_down(990.0, (bar.thumb[1] + bar.thumb[3]) * 0.5));
}

#[test]
fn toolbar_buttons_and_bindings_skip_disabled_and_keep_the_list_origin() {
    use oriel_ui::{command::Command, demo::Demo, input::focus_order};
    let mut d = Demo::new((900, 600), 96);
    d.set_navigation(false, false, true, true);
    // M9.12: the main-bar copy-path button follows the address bar in Tab order.
    let copy = d.current().copy.expect("main-bar copy-path button");
    assert_eq!(
        focus_order(&d.tree),
        [d.up, d.refresh, d.path, copy, d.content]
    );
    assert_eq!(d.rects.get(d.content).unwrap().top, 110);
    d.set_command_bar(false);
    d.resize((900, 600), 96);
    assert_eq!(d.rects.get(d.content).unwrap().top, 76);
    for id in [d.back, d.forward, d.up, d.refresh] {
        let r = d.rects.get(id).unwrap();
        assert_eq!((r.right - r.left, r.bottom - r.top), (28, 28));
    }
    let shortcuts = oriel_ui::command::ShortcutIndex::new(
        &oriel_ui::command::Bindings::default(),
        |_, _, _| {},
    );
    for (key, command) in [
        ("Alt+Left", Command::Back),
        ("Alt+Right", Command::Forward),
        ("F5", Command::Refresh),
        ("F11", Command::ToggleFullscreen),
        ("F4", Command::FocusPath),
        ("Ctrl+1", Command::SwitchView(1)),
        ("Ctrl+4", Command::SwitchView(4)),
    ] {
        assert_eq!(
            shortcuts
                .resolve(key.parse().unwrap(), 0)
                .map(|entry| &entry.command),
            Some(&command)
        );
    }
    d.input.focus(&d.tree, Some(d.up), true);
    d.set_navigation(false, false, false, true);
    assert_eq!(d.input.focused, Some(d.content));
    assert_eq!(d.button_command(d.back), None);
    for key in ["Left", "Right", "Up", "Down", "Back"] {
        assert_eq!(
            key.parse::<oriel_ui::command::KeyChord>()
                .unwrap()
                .to_string(),
            key
        );
    }
    assert_eq!(oriel_core::identity::DEV.display_name, "OrielFolder Dev");
    assert_eq!(oriel_core::identity::RELEASE.display_name, "OrielFolder");
}
