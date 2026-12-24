use oriel_core::{
    cli::Cli,
    settings::Settings,
    view_mode::{
        density_spacing, list_column_width, zoom_level, Density, Metrics, ViewMode, ViewPrefs,
        KEY_ICON_SIZE, KEY_LAST_FOLDER_VIEW, KEY_VIEW_MODE, STARTUP_DEFAULT, WHEEL_SEQUENCE,
    },
};
use std::ffi::OsString;
use ViewMode::*;

#[test]
fn legacy_integers_and_helpers() {
    let values: Vec<_> = ViewMode::ALL.iter().map(|m| m.value()).collect();
    assert_eq!(values, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    for m in ViewMode::ALL {
        assert_eq!(ViewMode::from_i64(m.value()), Some(m));
    }
    assert_eq!(ViewMode::from_i64(-1), None);
    assert_eq!(ViewMode::from_i64(11), None);
    assert_eq!(List.value(), 8);
    let icons: Vec<_> = ViewMode::ALL.into_iter().filter(|m| m.is_icon()).collect();
    assert_eq!(icons, [IconSmall, IconMedium, IconLarge, IconExtraLarge]);
    assert_eq!(
        [IconSmall, IconMedium, IconLarge, IconExtraLarge, Details].map(ViewMode::icon_pixel_size),
        [16, 48, 96, 256, 48]
    );
    let folder: Vec<_> = ViewMode::ALL
        .into_iter()
        .filter(|m| m.is_folder_view())
        .map(ViewMode::value)
        .collect();
    assert_eq!(folder, [0, 1, 2, 3, 4, 5, 8]);
    for m in [Home, Settings, ActionLog, RecycleBin] {
        assert!(!m.is_startup_persistable());
        assert_eq!(m.shortcut_text(), "");
    }
    assert_eq!(MillerColumns.shortcut_text(), "Ctrl+1");
    assert_eq!(Details.shortcut_text(), "Ctrl+2");
    assert_eq!(List.shortcut_text(), "Ctrl+3");
    assert_eq!(IconExtraLarge.shortcut_text(), "Ctrl+4");
}

#[test]
fn ctrl_wheel_steps_once_with_end_caps() {
    assert_eq!(
        WHEEL_SEQUENCE,
        [
            MillerColumns,
            Details,
            List,
            IconSmall,
            IconMedium,
            IconLarge,
            IconExtraLarge
        ]
    );
    assert_eq!(MillerColumns.wheel_step(true), Details);
    assert_eq!(Details.wheel_step(true), List);
    assert_eq!(List.wheel_step(true), IconSmall);
    assert_eq!(IconLarge.wheel_step(true), IconExtraLarge);
    assert_eq!(IconExtraLarge.wheel_step(true), IconExtraLarge);
    assert_eq!(MillerColumns.wheel_step(false), MillerColumns);
    assert_eq!(List.wheel_step(false), Details);
    assert_eq!(IconSmall.wheel_step(false), List);
    // Not in the sequence: counts as Miller.
    assert_eq!(Home.wheel_step(true), Details);
    assert_eq!(RecycleBin.wheel_step(false), MillerColumns);
}

#[test]
fn preferences_load_validate_and_store_by_the_persistence_rules() {
    let mut settings = Settings::default();
    let prefs = ViewPrefs::load(&settings);
    assert_eq!(prefs.mode, ViewMode::MillerColumns);
    assert_eq!(prefs.icon_size, IconMedium);
    assert_eq!(prefs.last_folder_view, None);

    // Invalid / special / wrong-type values are ignored.
    settings.set_number(KEY_VIEW_MODE, 42.0);
    settings.set_number(KEY_ICON_SIZE, 1.0);
    settings.set_string(KEY_LAST_FOLDER_VIEW, "8");
    assert_eq!(ViewPrefs::load(&settings), ViewPrefs::default());
    settings.set_number(KEY_VIEW_MODE, 6.0);
    assert_eq!(ViewPrefs::load(&settings).mode, STARTUP_DEFAULT);
    settings.set_number(KEY_VIEW_MODE, 8.5);
    assert_eq!(ViewPrefs::load(&settings).mode, STARTUP_DEFAULT);

    settings.set_number(KEY_VIEW_MODE, 8.0);
    settings.set_number(KEY_ICON_SIZE, 5.0);
    settings.set_number(KEY_LAST_FOLDER_VIEW, 1.0);
    let mut prefs = ViewPrefs::load(&settings);
    assert_eq!(
        prefs,
        ViewPrefs {
            mode: List,
            icon_size: IconExtraLarge,
            last_folder_view: Some(Details),
        }
    );
    assert_eq!(prefs.shortcut(1), Some(MillerColumns));
    assert_eq!(prefs.shortcut(2), Some(Details));
    assert_eq!(prefs.shortcut(3), Some(List));
    assert_eq!(prefs.shortcut(4), Some(IconExtraLarge));
    assert_eq!(prefs.shortcut(5), None);

    // Same mode is a no-op; explicit switches update the "follow last" value.
    assert!(!prefs.switch(List, true));
    assert!(prefs.switch(IconSmall, true));
    assert_eq!(prefs.icon_size, IconSmall);
    assert_eq!(prefs.last_folder_view, Some(IconSmall));
    assert!(prefs.switch(Details, false));
    assert_eq!(prefs.last_folder_view, Some(IconSmall));
    prefs.store(&mut settings);
    assert_eq!(settings.number_value(KEY_VIEW_MODE), Some(1.0));
    assert_eq!(settings.number_value(KEY_ICON_SIZE), Some(2.0));
    assert_eq!(settings.number_value(KEY_LAST_FOLDER_VIEW), Some(2.0));

    // A special view is never written as the startup view.
    assert!(prefs.switch(Home, true));
    assert_eq!(prefs.last_folder_view, Some(IconSmall));
    prefs.store(&mut settings);
    assert_eq!(settings.number_value(KEY_VIEW_MODE), Some(1.0));
    assert_eq!(ViewPrefs::load(&settings).mode, Details);
}

#[test]
fn density_zoom_and_row_heights() {
    assert_eq!(density_spacing(None), 2.0);
    assert_eq!(density_spacing(Some("compact")), 0.0);
    assert_eq!(density_spacing(Some("comfortable")), 2.0);
    assert_eq!(density_spacing(Some("spacious")), 4.0);
    assert_eq!(density_spacing(Some("7")), 7.0);
    assert_eq!(density_spacing(Some("40")), 12.0);
    assert_eq!(density_spacing(Some("-3")), 0.0);
    assert_eq!(density_spacing(Some("dense")), 2.0);
    assert_eq!(density_spacing(Some("NaN")), 2.0);
    assert_eq!(zoom_level(None), 0.0);
    assert_eq!(zoom_level(Some(f64::NAN)), 0.0);
    assert_eq!(zoom_level(Some(9.0)), 5.0);
    assert_eq!(zoom_level(Some(-1.0)), 0.0);
    assert_eq!(zoom_level(Some(2.5)), 2.5);
    assert_eq!(list_column_width(None), 250.0);
    assert_eq!(list_column_width(Some(100.0)), 150.0);
    assert_eq!(list_column_width(Some(f64::INFINITY)), 250.0);
    assert_eq!(list_column_width(Some(320.0)), 320.0);

    let rows: Vec<_> = Density::ALL
        .iter()
        .map(|d| Metrics::new(d.spacing(), 0.0).row)
        .collect();
    assert_eq!(rows, [24.0, 28.0, 32.0]);
    let m = Metrics::new(2.0, 3.0);
    assert_eq!(
        (m.row, m.item_font, m.secondary_font, m.icon_font),
        (31.0, 16.0, 15.0, 23.0)
    );
    assert_eq!(Metrics::new(4.0, 5.0).row, 37.0);
    assert_eq!(Metrics::default(), Metrics::new(2.0, 0.0));
    assert_eq!(Metrics::default().density(), Some(Density::Comfortable));
    assert_eq!(Metrics::new(7.0, 0.0).density(), None);
    let mut settings = Settings::default();
    settings.set_string("density", "spacious");
    settings.set_number("iconFontScale", 1.0);
    assert_eq!(Metrics::from_settings(&settings), Metrics::new(4.0, 1.0));
}

#[test]
fn view_flag_is_parsed_for_folder_views_only() {
    let parse = |args: &[&str]| Cli::parse(args.iter().map(OsString::from));
    let cli = parse(&[
        "--scroll-bench",
        "C:\\",
        "--out",
        "o.jsonl",
        "--view",
        "list",
    ])
    .unwrap();
    assert_eq!(cli.view, Some(List));
    assert_eq!(parse(&["--view", "Details"]).unwrap().view, Some(Details));
    assert_eq!(parse(&["--view", "3"]).unwrap().view, Some(IconMedium));
    for (name, mode) in [
        ("small", IconSmall),
        ("medium", IconMedium),
        ("large", IconLarge),
        ("xlarge", IconExtraLarge),
    ] {
        assert_eq!(parse(&["--view", name]).unwrap().view, Some(mode));
        assert_eq!(
            parse(&["--view", &mode.value().to_string()]).unwrap().view,
            Some(mode)
        );
    }
    assert!(parse(&["--view", "6"]).is_err());
    assert!(parse(&["--view", "grid"]).is_err());
    assert!(parse(&["--view"]).is_err());
    assert!(parse(&["--view", "list", "--view", "list"]).is_err());
}

#[test]
fn ctrl_four_remembers_each_explicit_size_through_other_views_and_settings() {
    let mut prefs = ViewPrefs::default();
    assert_eq!(prefs.shortcut(4), Some(IconMedium));
    for mode in [IconExtraLarge, IconSmall, IconLarge, IconMedium] {
        prefs.switch(mode, true);
        prefs.switch(List, true);
        assert_eq!(prefs.shortcut(4), Some(mode));
        let mut s = Settings::default();
        prefs.store(&mut s);
        assert_eq!(ViewPrefs::load(&s).shortcut(4), Some(mode));
    }
}

#[test]
fn worker_executable_names_are_identity_scoped() {
    use oriel_core::identity::{DEV, RELEASE};
    assert_eq!(DEV.thumbs_exe_name, "OrielFolderDev.Thumbs.exe");
    assert_eq!(RELEASE.thumbs_exe_name, "OrielFolder.Thumbs.exe");
    assert_ne!(DEV.thumbs_exe_name, RELEASE.thumbs_exe_name);
}
