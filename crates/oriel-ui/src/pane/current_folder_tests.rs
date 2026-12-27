use super::*;
use crate::views::ViewMode;
use std::path::Path;

pub(super) fn pane(mode: ViewMode, double_click: bool) -> parts::OwnedPane {
    let (tx, results) = mpsc::channel();
    let wake = browse::Wake::default();
    let load = browse::StartupLoad {
        loader: oriel_fs::FolderLoader::new(move |r| {
            let _ = tx.send(r);
        })
        .unwrap(),
        results,
        wake: wake.clone(),
        generation: 0,
        path: r"D:\".into(),
        initial_error: None,
        fallback: None,
    };
    let mut settings = Settings::default();
    if double_click {
        settings.set_json("millerClickBehavior", "double".into());
    }
    parts::OwnedPane::new(
        &Cli {
            view: Some(mode),
            ..Cli::default()
        },
        &settings,
        load,
        wake.window,
        oriel_core::test_root::runs("m810-tmp").join("unused-action-log.json"),
    )
}

fn listing(entries: &[(&str, u32)]) -> Arc<oriel_fs::FolderListing> {
    Arc::new(oriel_fs::FolderListing {
        entries: entries
            .iter()
            .map(|(name, attrs)| {
                oriel_fs::Entry::new(name.encode_utf16().collect(), *attrs, 0, 0).unwrap()
            })
            .collect(),
        directory_mtime: 0,
        timings: Default::default(),
    })
}

fn miller(double_click: bool, child_open: bool, child_entries: &[(&str, u32)]) -> parts::OwnedPane {
    let mut p = pane(ViewMode::MillerColumns, double_click);
    p.s.model.root = r"D:\".into();
    p.s.model
        .set_listing(listing(&[("folder", 16), ("file.zip", 0)]));
    p.s.model
        .selection
        .click(&p.s.model.indices, 0, false, false);
    p.s.views
        .miller
        .show_path(Path::new(r"D:\"), &mut p.s.model, None, true, false);
    if child_open {
        p.s.views
            .miller
            .take_current_model(Path::new(r"D:\"), &mut p.s.model);
        p.s.model.root = r"D:\folder".into();
        p.s.model.set_listing(listing(child_entries));
        p.s.views.miller.show_path(
            Path::new(r"D:\folder"),
            &mut p.s.model,
            Some(Path::new(r"D:\")),
            false,
            false,
        );
        p.s.navigation.current = r"D:\folder".into();
    }
    p
}

#[test]
fn folder_views_return_the_current_folder_without_following_selection() {
    for mode in [
        ViewMode::Details,
        ViewMode::List,
        ViewMode::IconSmall,
        ViewMode::IconMedium,
        ViewMode::IconLarge,
        ViewMode::IconExtraLarge,
    ] {
        let mut p = pane(mode, false);
        p.s.navigation.current = r"D:\current".into();
        p.s.model.set_listing(listing(&[("selected-folder", 16)]));
        p.s.model
            .selection
            .click(&p.s.model.indices, 0, false, false);
        assert_eq!(p.as_pane().reported_folder_path(), Path::new(r"D:\current"));
        assert_eq!(p.as_pane().folder_for_commands(), Path::new(r"D:\current"));
    }
}

#[test]
fn miller_parent_follows_an_open_child_even_in_double_click_mode() {
    let mut p = miller(true, true, &[]);
    assert_eq!(p.s.views.miller.active_index(), 0);
    assert_eq!(p.as_pane().reported_folder_path(), Path::new(r"D:\folder"));
}

#[test]
fn miller_follows_single_click_selection_but_not_double_click_or_rename() {
    let mut p = miller(false, false, &[]);
    assert_eq!(p.as_pane().reported_folder_path(), Path::new(r"D:\folder"));
    let target = rename::capture_target(
        ViewMode::MillerColumns,
        Some((0, &p.s.views.miller.paths())),
        &p.s.model,
        false,
    )
    .unwrap();
    p.s.rename.editor = Some(rename::Editor {
        serial: 1,
        target,
        generation: 1,
        text: "folder".into(),
        cycle: 0,
        box_: crate::views::RenameBox {
            rect: [0.; 4],
            multiline: false,
            centred: false,
            font: 13.,
            padding: 2.,
        },
        initial: true,
        select: true,
        keyboard_cues: false,
    });
    assert_eq!(p.as_pane().reported_folder_path(), Path::new(r"D:\"));
    let mut double = miller(true, false, &[]);
    assert_eq!(double.as_pane().reported_folder_path(), Path::new(r"D:\"));
}

#[test]
fn miller_explicit_empty_or_file_selected_child_uses_that_column() {
    for entries in [&[][..], &[("file.zip", 0)][..]] {
        let mut p = miller(false, true, entries);
        p.s.views.miller.activate_column(1, &mut p.s.model);
        if !entries.is_empty() {
            p.s.model
                .selection
                .click(&p.s.model.indices, 0, false, false);
        }
        assert_eq!(p.as_pane().reported_folder_path(), Path::new(r"D:\folder"));
    }
}

#[test]
fn miller_multiple_or_invalid_selections_stay_on_the_active_column() {
    let mut p = miller(false, false, &[]);
    p.s.model.selection.selected.insert(1);
    assert_eq!(p.as_pane().reported_folder_path(), Path::new(r"D:\"));
    p.s.model.selection.selected.clear();
    p.s.model.selection.selected.insert(99);
    assert_eq!(p.as_pane().reported_folder_path(), Path::new(r"D:\"));
    for (name, attrs) in [("file.zip", 0), (".", 16), ("..", 16)] {
        p.s.model.set_listing(listing(&[(name, attrs)]));
        p.s.model
            .selection
            .click(&p.s.model.indices, 0, false, false);
        assert_eq!(p.as_pane().reported_folder_path(), Path::new(r"D:\"));
    }
    p.s.views.miller = Default::default();
    assert!(p.as_pane().reported_folder_path().as_os_str().is_empty());
}

#[test]
fn special_views_logs_and_virtual_locations_offer_no_reported_folder() {
    let mut p = pane(ViewMode::Details, false);
    for location in [special::Location::Home, special::Location::RecycleBin] {
        p.s.location = location;
        assert!(p.as_pane().reported_folder_path().as_os_str().is_empty());
    }
    p.s.location = special::Location::Folder;
    p.s.log_page.open = true;
    assert!(p.as_pane().reported_folder_path().as_os_str().is_empty());
    p.s.log_page.open = false;
    for mode in [
        ViewMode::Home,
        ViewMode::RecycleBin,
        ViewMode::Settings,
        ViewMode::ActionLog,
    ] {
        p.s.views.set_mode(mode);
        assert!(p.as_pane().reported_folder_path().as_os_str().is_empty());
        assert!(p.as_pane().folder_for_commands().as_os_str().is_empty());
    }
    p.s.views.set_mode(ViewMode::Details);
    for path in [
        "labels://Red",
        r"archive://D:\a.zip/sub",
        "ftp://host/",
        "ftps://host/",
        "sftp://host/",
        "devfake://one",
        r"\\192.0.2.1",
        r"\\wsl$",
        r"\\wsl.localhost",
    ] {
        p.s.navigation.current = path.into();
        assert_eq!(
            oriel_core::ipc::normalize(&p.as_pane().reported_folder_path().to_string_lossy()),
            "",
            "{path}"
        );
    }
    p.s.navigation.current = r"\\server\share\sub".into();
    assert_eq!(
        oriel_core::ipc::normalize(&p.as_pane().reported_folder_path().to_string_lossy()),
        r"\\server\share\sub"
    );
}
