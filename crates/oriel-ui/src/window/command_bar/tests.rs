use super::*;
use crate::window::startup::activation_test::with_hidden_app;

fn details(app: &mut App) {
    app.win.active_mut().views.set_mode(ViewMode::Details);
    app.sync_toolbar_state();
    assert_eq!(app.command_bar.state.checked_view, Some(ViewMode::Details));
    assert!(app.win.active().model.selection.selected.is_empty());
    app.text = Some(TextEngine::new().unwrap());
    app.first_frame = true;
}

fn center(app: &App, hit: BarHit) -> POINT {
    let [l, t, r, b] = if app.command_bar.overflow {
        app.overflow_panel().unwrap().cell(hit).unwrap()
    } else {
        app.bar_layout().rect(hit).unwrap()
    };
    let scale = app.bar_scale();
    POINT {
        x: ((l + r) * 0.5 * scale).round() as i32,
        y: ((t + b) * 0.5 * scale).round() as i32,
    }
}

fn pointer(app: &mut App, msg: u32, point: POINT) -> PointerEffects {
    if app.command_bar.overflow {
        app.overflow_pointer(msg, point)
    } else {
        app.bar_pointer(msg, point, false)
    }
    .expect("the toolbar consumes the message")
}

fn fold(app: &mut App) {
    app.ui.resize((420, 600), 96);
    app.open_overflow(false);
}

fn check_extract(app: &mut App) {
    let point = center(app, BarHit::Extract);
    assert!(!app.command_bar.state.enabled(BarHit::Extract));
    pointer(app, WM_MOUSEMOVE, point);
    assert_eq!(app.command_bar.hover, Some(BarHit::Extract));
    assert!(app.command_bar.tooltip.is_none());
    app.bar_tooltip_tick();
    assert!(app.command_bar.tooltip.is_some());
    assert!(app.bar_button_rect(BarHit::Extract).is_none());
}

#[test]
fn bug088_details_without_selection_shows_extract_right_of_delete() {
    with_hidden_app(|app| {
        details(app);
        let bar = app.bar_layout();
        assert!(bar.rect(BarHit::Delete).unwrap()[2] <= bar.rect(BarHit::Extract).unwrap()[0]);
        check_extract(app);
    });
}

#[test]
fn bug088_overflow_shows_disabled_extract() {
    with_hidden_app(|app| {
        details(app);
        fold(app);
        check_extract(app);
    });
}

#[test]
fn bug088_disabled_press_is_consumed_without_capture_or_click() {
    with_hidden_app(|app| {
        details(app);
        for folded in [false, true] {
            if folded {
                fold(app);
            }
            let point = center(app, BarHit::Extract);
            for msg in [WM_LBUTTONDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONUP] {
                let effects = pointer(app, msg, point);
                assert!(!effects.capture && effects.click.is_none());
                assert!(app.command_bar.press.is_none());
            }
            assert_eq!(app.command_bar.overflow, folded);
        }
    });
}

#[test]
fn bug088_timer_allows_disabled_buttons_and_ignores_mouse_leave() {
    with_hidden_app(|app| {
        details(app);
        app.set_bar_hover(Some(BarHit::Extract));
        app.bar_tooltip_tick();
        assert!(app.command_bar.tooltip.is_some());
        app.clear_bar_hover();
        app.bar_tooltip_tick();
        assert!(app.command_bar.tooltip.is_none());
    });
}

#[test]
fn bug088_disabled_hover_has_no_highlight() {
    with_hidden_app(|app| {
        details(app);
        app.set_bar_hover(Some(BarHit::Extract));
        assert_eq!(app.command_bar.fade.fingerprint(0.).0, None);
    });
}

#[test]
fn bug088_stationary_pointer_keeps_tooltip_across_selection_changes() {
    with_hidden_app(|app| {
        details(app);
        for folded in [false, true] {
            if folded {
                fold(app);
            }
            let point = center(app, BarHit::Delete);
            pointer(app, WM_MOUSEMOVE, point);
            app.bar_tooltip_tick();
            for selected in [true, false, true] {
                let items = &mut app.win.active_mut().model.selection.selected;
                if selected {
                    items.insert(1);
                } else {
                    items.clear();
                }
                app.sync_toolbar_state();
                assert_eq!(app.command_bar.state.enabled(BarHit::Delete), selected);
                assert_eq!(app.command_bar.hover, Some(BarHit::Delete));
                assert_eq!(app.command_bar.fade.fingerprint(0.).0.is_some(), selected);
                assert!(app.command_bar.tooltip.is_some());
            }
            assert!(pointer(app, WM_LBUTTONDOWN, point).capture);
            app.win.active_mut().model.selection.selected.clear();
            app.sync_toolbar_state();
            assert!(app.command_bar.press.is_none());
            let release = pointer(app, WM_LBUTTONUP, point);
            assert!(release.release && release.click.is_none());
        }
    });
}

fn select_files(app: &mut App, root: &str) {
    let pane = app.win.active_mut();
    pane.navigation.current = root.into();
    pane.model.root = root.into();
    pane.model
        .set_listing(std::sync::Arc::new(oriel_fs::FolderListing {
            entries: ["a.zip", "b.zip"]
                .map(|name| oriel_fs::Entry::new(name.encode_utf16().collect(), 0, 0, 0).unwrap())
                .into(),
            directory_mtime: 0,
            timings: Default::default(),
        }));
    pane.model
        .selection
        .click(&pane.model.indices, 0, false, false);
    app.sync_toolbar_state();
    app.win.active_pane().w.clip.assume_system_can_paste();
    app.sync_toolbar_state();
}

#[test]
fn imp052_read_only_roots_keep_copy_sort_and_disabled_tooltips() {
    with_hidden_app(|app| {
        details(app);
        for root in [
            r"archive://D:\test.zip/sub",
            r"\\server",
            r"\\wsl.localhost",
            "sftp://host/dir",
        ] {
            select_files(app, root);
            let state = app.command_bar.state;
            assert!(state.copy && state.sort_enabled);
            assert!(!state.new_folder && !state.new_dropdown && !state.paste);
            assert!(!state.cut && !state.rename && !state.delete && !state.extract);
            let point = center(app, BarHit::Cut);
            pointer(app, WM_MOUSEMOVE, point);
            app.bar_tooltip_tick();
            assert!(app.command_bar.tooltip.is_some());
            assert!(app.bar_button_rect(BarHit::Cut).is_none());
        }
        for root in [r"\\server\share", r"D:\folder"] {
            select_files(app, root);
            let state = app.command_bar.state;
            assert!(state.new_folder && state.new_dropdown && state.paste);
            assert!(state.cut && state.copy && state.rename && state.delete);
            assert_eq!(state.extract, root == r"D:\folder");
        }
    });
}

#[test]
fn imp052_batch_rename_needs_one_parent_but_other_actions_do_not() {
    with_hidden_app(|app| {
        details(app);
        select_files(app, r"D:\folder");
        for (parent, rename) in [(r"D:\other", false), (r"D:\FOLDER", true)] {
            let model = &mut app.win.active_mut().model;
            model.search_paths = Some(std::sync::Arc::new(vec![
                r"D:\folder\a.zip".into(),
                std::path::Path::new(parent).join("b.zip"),
            ]));
            model.selection.selected = [0, 1].into();
            app.sync_toolbar_state();
            let state = app.command_bar.state;
            assert_eq!(state.rename, rename);
            assert!(state.cut && state.copy && state.delete && state.extract);
            assert!(state.new_folder && state.new_dropdown && state.paste);
            let menu = app.with_pane(|pane, ctx| pane.keyboard_menu(ctx)).unwrap();
            use crate::pane::context_menu::{Cmd, Node};
            let menu_rename = menu.nodes.iter().find_map(|node| match node {
                Node::Item {
                    cmd: Cmd::Rename,
                    enabled,
                    ..
                } => Some(*enabled),
                _ => None,
            });
            assert_eq!(menu_rename, Some(rename));
        }
    });
}

fn search_rows(app: &mut App, mixed: bool) {
    let rows = crate::pane::model::SearchRows::paged(1, vec![0, 1, 2], false, move |i| {
        let name = format!("{i}.txt");
        let entry = oriel_fs::Entry::new(name.encode_utf16().collect(), 0, 0, 0).unwrap();
        let parent = if mixed && i == 2 {
            r"D:\other"
        } else {
            r"D:\folder"
        };
        (
            entry,
            std::path::Path::new(parent).join(name),
            String::new(),
        )
    });
    let model = &mut app.win.active_mut().model;
    model.set_search_rows(rows, vec![0, 1, 2], false);
}

#[test]
fn imp052_repeated_sync_reuses_rename_check_until_selection_changes() {
    with_hidden_app(|app| {
        details(app);
        search_rows(app, true);
        app.win.active_mut().model.selection.selected = [0, 1].into();
        for _ in 0..3 {
            app.sync_toolbar_state();
            assert!(app.command_bar.state.rename);
        }
        assert_eq!(app.win.active().model.rename_scans.get(), 1);

        let model = &mut app.win.active_mut().model;
        model.selection.selected.remove(&1);
        model.selection.selected.insert(2);
        app.sync_toolbar_state();
        assert!(!app.command_bar.state.rename);
    });
}

#[test]
fn imp052_restored_selection_checks_new_search_results() {
    with_hidden_app(|app| {
        details(app);
        search_rows(app, true);
        app.win.active_mut().model.selection.selected = [0, 2].into();
        app.sync_toolbar_state();
        assert!(!app.command_bar.state.rename);
        let saved = app.win.active().model.selection.clone();
        search_rows(app, false);
        app.win.active_mut().model.selection = saved;
        app.sync_toolbar_state();
        assert!(app.command_bar.state.rename);
    });
}

#[test]
fn imp052_restored_selection_checks_new_listing() {
    with_hidden_app(|app| {
        details(app);
        search_rows(app, true);
        app.win.active_mut().model.selection.selected = [0, 2].into();
        app.sync_toolbar_state();
        assert!(!app.command_bar.state.rename);
        let model = &mut app.win.active_mut().model;
        let saved = model.selection.clone();
        model.set_listing(model.listing.clone().unwrap());
        model.selection = saved;
        app.sync_toolbar_state();
        assert!(app.command_bar.state.rename);
    });
}

#[test]
fn imp052_same_selection_checks_remote_scope() {
    with_hidden_app(|app| {
        details(app);
        select_files(app, r"D:\folder");
        app.win.active_mut().model.selection.selected = [0, 1].into();
        app.sync_toolbar_state();
        assert!(app.command_bar.state.rename);
        app.win.active_mut().model.root = "sftp://host/dir".into();
        app.sync_toolbar_state();
        assert!(!app.command_bar.state.rename);
    });
}

#[test]
fn imp052_expanded_rows_reuse_check_until_tree_changes() {
    with_hidden_app(|app| {
        details(app);
        select_files(app, r"D:\folder");
        let model = &mut app.win.active_mut().model;
        let child = model.root.join("child");
        model.tree.expand(&child);
        model
            .tree
            .loaded(&child, Ok(model.listing.clone().unwrap()));
        let (_, base) = model.tree.children(&child).unwrap();
        model.selection.selected = [base, base + 1].into();
        for _ in 0..2 {
            app.sync_toolbar_state();
            assert!(app.command_bar.state.rename);
        }
        let model = &mut app.win.active_mut().model;
        assert_eq!(model.rename_scans.get(), 1);
        model.tree.relocate(&child, &model.root.join("renamed"));
        app.sync_toolbar_state();
        assert_eq!(app.win.active().model.rename_scans.get(), 2);
    });
}

#[test]
fn imp052_select_all_does_not_build_unseen_search_pages_for_rename() {
    with_hidden_app(|app| {
        details(app);
        let rows = crate::pane::model::SearchRows::paged(1, (0..256).collect(), false, |i| {
            let name = format!("{i}.txt");
            let entry = oriel_fs::Entry::new(name.encode_utf16().collect(), 0, 0, 0).unwrap();
            let parent = if i == 255 { r"D:\other" } else { r"D:\folder" };
            (
                entry,
                std::path::Path::new(parent).join(name),
                String::new(),
            )
        });
        let model = &mut app.win.active_mut().model;
        model.set_search_rows(rows.clone(), rows.order.clone(), true);
        model.selection.selected = model.indices.iter().copied().collect();
        app.sync_toolbar_state();
        assert!(app.command_bar.state.rename);
        let model = &app.win.active().model;
        assert!(model.loaded_search_path(255).is_none());
        assert!(model.path_of(255).is_some());
        app.sync_toolbar_state();
        assert!(!app.command_bar.state.rename);
        assert!(app.win.active().model.path_of(255).is_some());
        app.sync_toolbar_state();
        assert!(!app.command_bar.state.rename);
        assert_eq!(app.win.active().model.rename_scans.get(), 2);
    });
}

#[test]
fn imp052_no_destination_does_not_disable_actions_on_real_files() {
    with_hidden_app(|app| {
        details(app);
        select_files(app, "labels://red");
        let model = &mut app.win.active_mut().model;
        model.search_paths = Some(std::sync::Arc::new(vec![r"D:\folder\a.zip".into()]));
        app.sync_toolbar_state();
        let state = app.command_bar.state;
        assert!(!state.new_folder && !state.new_dropdown && !state.paste);
        assert!(state.cut && state.copy && state.delete && state.rename && state.extract);
    });
}
