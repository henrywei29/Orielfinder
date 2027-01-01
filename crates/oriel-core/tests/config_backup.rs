use oriel_core::{
    config_backup::{self as backup, InvalidReason},
    named_workspaces::NamedWorkspace,
    session::{Session, TabKind, TabRecord},
    settings::{schema, ImportAttempt, Settings, SettingsStore},
    view_mode::ViewMode,
};
use serde_json::{json, Value};
use std::fs;

fn document() -> Value {
    json!({"format":"OrielFolder Configuration", "version":1,
        "preferences":{}, "workspaces":[]})
}

fn plan(doc: &Value) -> Result<backup::ImportPlan, InvalidReason> {
    backup::parse(&serde_json::to_vec(doc).unwrap())
}

fn workspace(id: &str, name: &str) -> NamedWorkspace {
    NamedWorkspace {
        id: id.into(),
        name: name.into(),
        created_at: "2026-01-01T12:00:00Z".into(),
        last_used_at: "2026-01-02T12:00:00Z".into(),
        session: Session {
            active: 0,
            tabs: vec![TabRecord {
                id: "tab-1".into(),
                header: "Docs".into(),
                path: Some(r"C:\Example\Docs".into()),
                view: ViewMode::Details,
                icon_size: 96,
                kind: TabKind::Folder,
            }],
        },
    }
}

#[test]
fn sidebar_collapse_defaults_for_legacy_settings_and_backup_roundtrip() {
    let mut settings = Settings::default();
    for (key, default) in [("SidebarCollapsed", false), ("SidebarAutoReveal", true)] {
        assert!(settings.json(key).is_none());
        assert_eq!(settings.get_bool(key), Some(default));
        settings.set_bool(key, !default);
    }
    let doc = backup::export_document(&settings, &[]);
    let prefs = plan(&doc).unwrap().prefs;
    assert!(prefs.contains(&("SidebarCollapsed".into(), json!(true))));
    assert!(prefs.contains(&("SidebarAutoReveal".into(), json!(false))));
}

#[test]
fn export_includes_normalized_defaults_legacy_names_and_no_runtime_data() {
    let mut settings = Settings::default();
    for key in [
        "TabsJson",
        "placement",
        "ShelfItemsJson",
        "RecentItemsJson",
        "IndexRootsJson",
        "connections",
        "action_log",
        "folder-tags",
    ] {
        settings.set_json(key, json!(["synthetic runtime data"]));
    }
    settings.set_string("density", "compact");
    settings.set_number("iconFontScale", 2.5);
    settings.set_string("millerSortColumn", "Modified");
    let doc = backup::export_document(&settings, &[workspace("_autosave", "autosave")]);
    assert!(!schema::find("RecentItemsJson").unwrap().backup);
    assert!(doc["preferences"].get("RecentItemsJson").is_none());
    assert_eq!(doc["preferences"]["IconFontScale"], "2.5");
    assert_eq!(doc["preferences"]["Density"], "0");
    assert_eq!(doc["preferences"]["MillerSortBy"], "Modified");
    assert_eq!(doc["preferences"]["ShowFileExtensions"], true);
    assert_eq!(
        doc["preferences"].as_object().unwrap().len(),
        schema::SETTINGS.iter().filter(|s| s.backup).count()
    );
    assert!(doc["workspaces"].as_array().unwrap().is_empty());
    assert!(plan(&doc).is_ok());
}

#[test]
fn parse_rejects_invalid_envelopes_utf8_and_oversize_before_import() {
    for bytes in [b"not json".as_slice(), b"[]", b"null", b"\xff", b"{}"] {
        assert!(backup::parse(bytes).is_err());
    }
    assert_eq!(
        backup::parse(&vec![b' '; 8 * 1024 * 1024 + 1]).unwrap_err(),
        InvalidReason::TooLarge
    );
    let mut bytes = b"\xef\xbb\xbf".to_vec();
    bytes.extend(serde_json::to_vec(&document()).unwrap());
    assert!(backup::parse(&bytes).is_ok());
    let mut limit = serde_json::to_vec(&document()).unwrap();
    limit.resize(8 * 1024 * 1024, b' ');
    assert!(backup::parse(&limit).is_ok());
    for (key, bad) in [
        ("format", json!("Other")),
        ("version", json!(2)),
        ("version", json!(1.0)),
        ("preferences", Value::Null),
        ("preferences", json!([])),
        ("workspaces", Value::Null),
        ("workspaces", json!({})),
    ] {
        let mut doc = document();
        doc[key] = bad;
        assert!(plan(&doc).is_err(), "{key}");
    }
    for key in ["format", "version", "preferences", "workspaces"] {
        let mut doc = document();
        doc.as_object_mut().unwrap().remove(key);
        assert!(plan(&doc).is_err(), "missing {key}");
    }
}

#[test]
fn preferences_enforce_whitelist_types_and_nested_string_validation() {
    let rejected = [
        ("Unknown", json!(false)),
        ("OnboardingCompleted", json!(false)),
        ("IndexRootsJson", json!("[]")),
        ("RecentItemsJson", json!({})),
        ("Theme", Value::Null),
        ("ShowHiddenFiles", json!("yes")),
        ("showHiddenFiles", json!(1)),
        ("ListColumnWidth", json!(1.5)),
        ("IconFontScale", json!(false)),
        ("iconFontScale", json!(true)),
        ("CustomSidebarWidth", json!("200")),
        ("density", json!(2)),
        (
            "Tab1StartupPath",
            json!("sftp://user:synthetic@example.invalid/a"),
        ),
        ("Tab2StartupPath", json!("ftp://user@example.invalid/a")),
        ("Tab1StartupPath", json!("bad\u{0}path")),
        (
            "FavoritesOrderJson",
            json!("[\"ftp://user@example.invalid/a\"]"),
        ),
        (
            "FavoritesOrderJson",
            json!("[\"https://user:synthetic@example.invalid/a\"]"),
        ),
        ("FavoritesOrderJson", json!("[null]")),
        ("FavoritesOrderJson", json!("{}")),
        ("KeyBindingsJson", json!("{broken")),
        ("KeyBindingsJson", json!("{}")),
        ("KeyBindingsJson", json!(r#"{"version":2,"overrides":[]}"#)),
        (
            "KeyBindingsJson",
            json!(r#"{"version":1,"overrides":[null]}"#),
        ),
        (
            "KeyBindingsJson",
            json!(r#"{"version":1,"overrides":[{"command":" ","keys":[]}]}"#),
        ),
        (
            "KeyBindingsJson",
            json!(r#"{"version":1,"overrides":[{"command":"a"}]}"#),
        ),
        (
            "KeyBindingsJson",
            json!(r#"{"version":1,"overrides":[{"command":"a","keys":null}]}"#),
        ),
        (
            "KeyBindingsJson",
            json!(r#"{"version":1,"overrides":[{"command":"a","keys":[""]}]}"#),
        ),
        (
            "KeyBindingsJson",
            json!(r#"{"version":1,"overrides":[{"command":"a","keys":[1]}]}"#),
        ),
        ("PreviewLabelPresetsJson", json!("broken")),
        (
            "PreviewLabelPresetsJson",
            json!(r##"[{"text":"a","color":"red"}]"##),
        ),
        (
            "PreviewLabelPresetsJson",
            json!(r##"[{"text":" ","color":"#123456"}]"##),
        ),
        (
            "PreviewToolbarOrderJson",
            json!("[\"tool-pen\",\"tool-pen\"]"),
        ),
        ("PreviewToolbarOrderJson", json!("[\"unknown\"]")),
    ];
    for (key, value) in rejected {
        let mut doc = document();
        doc["preferences"][key] = value;
        assert!(plan(&doc).is_err(), "accepted invalid {key}");
    }
    for (key, value) in [
        ("IconFontScale", json!(2.5)),
        ("iconFontScale", json!("2.5")),
        ("Tab1StartupPath", json!(r"C:\Example\Docs")),
        (
            "Tab2StartupPath",
            json!("https://example.invalid/path@name"),
        ),
        ("KeyBindingsJson", json!("")),
        ("FavoritesOrderJson", json!("")),
        (
            "KeyBindingsJson",
            json!(r#"{"version":1,"overrides":[{"command":"unknown.command","keys":[]}]}"#),
        ),
        (
            "PreviewLabelPresetsJson",
            json!(r##"[{"text":"待核对","color":"#123456"}]"##),
        ),
        (
            "PreviewToolbarOrderJson",
            json!("[\"tool-pen\",\"exportPdf\"]"),
        ),
        (
            "PreviewToolbarOrderJson",
            json!("[\"group-navigation\",\"group-actions\"]"),
        ),
    ] {
        let mut doc = document();
        doc["preferences"][key] = value;
        assert!(plan(&doc).is_ok(), "rejected valid {key}");
    }
}

#[test]
fn numeric_rules_accept_boundaries_and_reject_every_legacy_enum_gap() {
    let cases: &[(&str, &[i64], &[i64])] = &[
        ("UndoHistorySize", &[0, 30, 100000], &[-1, 100001]),
        ("ListColumnWidth", &[0, 900, 100000], &[-1, 100001]),
        ("PreviewZoomModifier", &[0, 1, 2], &[-1, 3]),
        (
            "ZipLegacyCodePage",
            &[0, 949, 936, 950, 932, 1252],
            &[-1, 437, 65001, 99999],
        ),
        ("MillerFolderOpenAlignment", &[0, 1, 2], &[-1, 3]),
        ("millerFolderOpenAlignment", &[0, 1, 2], &[-1, 3]),
        ("MultiPaneLayoutMode", &[0, 1, 2], &[-1, 3]),
        ("MultiPaneTileArrangement", &[0, 1, 2], &[-1, 3]),
        ("StartupBehavior", &[0, 1, 2], &[-1, 3]),
        ("Tab1StartupBehavior", &[0, 1, 2], &[-1, 3]),
        ("Tab2StartupBehavior", &[0, 1, 2], &[-1, 3]),
        ("DefaultViewMode", &[0, 1, 2, 3, 4], &[-1, 5]),
        (
            "LastUsedFolderViewMode",
            &[0, 1, 2, 3, 4, 5, 8],
            &[-1, 6, 7, 9, 10, 999],
        ),
        (
            "lastUsedFolderViewMode",
            &[0, 1, 2, 3, 4, 5, 8],
            &[6, 7, 10],
        ),
        (
            "Tab1StartupViewMode",
            &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
            &[-1, 11, 999],
        ),
        (
            "Tab2StartupViewMode",
            &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
            &[-1, 11],
        ),
    ];
    for (key, good, bad) in cases {
        for (values, valid) in [(*good, true), (*bad, false)] {
            for n in values {
                let mut doc = document();
                doc["preferences"][*key] = json!(n);
                assert_eq!(plan(&doc).is_ok(), valid, "{key} {n}");
            }
        }
    }
    for n in [0.0, 0.5, 100000.0, -0.1, 100000.1] {
        let mut doc = document();
        doc["preferences"]["CustomSidebarWidth"] = json!(n);
        assert_eq!(plan(&doc).is_ok(), (0.0..=100000.0).contains(&n));
    }
    for number in ["NaN", "Infinity", "1e999"] {
        assert!(backup::parse(format!(r#"{{"format":"OrielFolder Configuration","version":1,"preferences":{{"CustomSidebarWidth":{number}}},"workspaces":[]}}"#).as_bytes()).is_err());
    }
}

#[test]
fn workspace_validation_checks_all_rows_without_silently_dropping_tabs() {
    let valid = backup::export_document(&Settings::default(), &[workspace("one", "Example")]);
    let bad: &[(&str, Value)] = &[
        ("/workspaces/0/id", json!("")),
        ("/workspaces/0/id", json!(" ")),
        ("/workspaces/0/id", json!("_autosave")),
        ("/workspaces/0/name", json!("")),
        ("/workspaces/0/tabs", json!([])),
        ("/workspaces/0/activeTabIndex", json!(1)),
        ("/workspaces/0/activeTabIndex", json!(-1)),
        ("/workspaces/0/tabs/0/id", json!("")),
        ("/workspaces/0/tabs/0/path", Value::Null),
        ("/workspaces/0/tabs/0/header", Value::Null),
        (
            "/workspaces/0/tabs/0/path",
            json!("ftp://user@example.invalid/folder"),
        ),
        (
            "/workspaces/0/tabs/0/path",
            json!("sftp://user:synthetic@example.invalid/folder"),
        ),
        ("/workspaces/0/tabs/0/viewMode", json!(11)),
        ("/workspaces/0/tabs/0/iconSize", json!(96)),
        ("/workspaces/0/tabs/0/viewMode", json!(-1)),
        ("/workspaces/0/tabs/0/iconSize", json!(-1)),
    ];
    for (pointer, value) in bad {
        let mut doc = valid.clone();
        *doc.pointer_mut(pointer).unwrap() = value.clone();
        assert!(plan(&doc).is_err(), "{pointer}");
    }
    let mut duplicate = valid.clone();
    duplicate["workspaces"]
        .as_array_mut()
        .unwrap()
        .push(valid["workspaces"][0].clone());
    assert!(plan(&duplicate).is_err());
    let mut duplicate_tab = valid.clone();
    duplicate_tab["workspaces"][0]["tabs"]
        .as_array_mut()
        .unwrap()
        .push(valid["workspaces"][0]["tabs"][0].clone());
    assert!(plan(&duplicate_tab).is_err());
    for mode in 0..=10 {
        let mut doc = valid.clone();
        doc["workspaces"][0]["tabs"][0]["viewMode"] = json!(mode);
        doc["workspaces"][0]["tabs"][0]["iconSize"] = json!(mode);
        assert_eq!(
            plan(&doc).unwrap().workspaces[0].session.tabs.len(),
            1,
            "{mode}"
        );
    }
}

#[test]
fn handwritten_legacy_samples_map_aliases_ignore_dead_keys_and_report_adjustments() {
    for (bytes, legacy) in [
        (
            include_bytes!("fixtures/legacy-config-span-v1.json").as_slice(),
            true,
        ),
        (
            include_bytes!("fixtures/legacy-config-oriel-v1.json").as_slice(),
            false,
        ),
    ] {
        let plan = backup::parse(bytes).unwrap();
        assert_eq!(plan.format_was_legacy_name, legacy);
        let prefs: std::collections::BTreeMap<_, _> = plan.prefs.into_iter().collect();
        assert_eq!(prefs["listColumnWidth"], 500);
        assert_eq!(prefs["UndoHistorySize"], 50);
        assert_eq!(
            prefs["iconFontScale"],
            if legacy { json!(2.5) } else { json!(0.0) }
        );
        assert_eq!(prefs["density"], if legacy { "4" } else { "2" });
        assert_eq!(
            prefs["millerSortColumn"],
            if legacy { "Modified" } else { "Name" }
        );
        assert_eq!(
            plan.ignored,
            [
                "EnableCrashReporting",
                "EnableWasdNavigation",
                "ListShowDate",
                "ListShowSize",
                "ShowDeveloperMenu",
                "StartupBehavior",
                "ViewGroupBy"
            ]
        );
        assert!(plan
            .adjusted
            .iter()
            .any(|a| a.key == "listColumnWidth" && a.from == 900 && a.to == 500));
        assert!(plan
            .adjusted
            .iter()
            .any(|a| a.key == "UndoHistorySize" && a.from == 30 && a.to == 50));
        assert_eq!(plan.workspaces.len(), 2);
        assert!(plan.workspaces.iter().all(|w| w.session.tabs.len() == 2));
    }
}

#[test]
fn own_export_reimport_reports_no_adjustment_for_legacy_typed_equal_values() {
    let mut scaled = Settings::default();
    scaled.set_json("iconFontScale", json!(2.5));
    for settings in [Settings::default(), scaled] {
        let doc = backup::export_document(&settings, &[]);
        assert!(doc["preferences"]["IconFontScale"].is_string());
        let plan = plan(&doc).unwrap();
        assert!(plan.adjusted.is_empty(), "{:?}", plan.adjusted);
        assert!(plan.ignored.is_empty());
    }
}

#[test]
fn v2_roundtrip_preserves_preferences_workspaces_home_tabs_and_pixel_sizes() {
    let root_guard = oriel_core::test_root::TestDir::new("m910", "config");
    let root = root_guard.path().to_owned();
    let mut settings = Settings::default();
    settings.set_string("Language", "zh-Hans");
    settings.set_number("iconFontScale", 3.25);
    settings.set_bool("SidebarCollapsed", true);
    settings.set_bool("SidebarAutoReveal", false);
    settings.set_number("CustomSidebarWidth", 275.5);
    let mut home = workspace("home", "Home and bin");
    home.session.tabs = vec![
        TabRecord {
            id: "home".into(),
            header: "Home".into(),
            path: None,
            view: ViewMode::Home,
            icon_size: 48,
            kind: TabKind::Home,
        },
        TabRecord {
            id: "bin".into(),
            header: "Bin".into(),
            path: None,
            view: ViewMode::RecycleBin,
            icon_size: 48,
            kind: TabKind::Bin,
        },
    ];
    let original = backup::export_document(&settings, &[workspace("one", "Example"), home]);
    let plan = plan(&original).unwrap();
    let store = SettingsStore::new(&Settings::default(), root.join("settings.json"));
    store.import_batch(&plan.prefs, &plan.workspaces).unwrap();
    let again = backup::export_document(&store.snapshot(), &store.named_workspaces().list());
    assert_eq!(original["preferences"], again["preferences"]);
    assert_eq!(original["workspaces"], again["workspaces"]);
    store.close().unwrap();
    let (reloaded, _) = Settings::load(&root.join("settings.json")).unwrap();
    let store = SettingsStore::new(&reloaded, root.join("settings.json"));
    assert_eq!(
        backup::export_document(&store.snapshot(), &store.named_workspaces().list()),
        again
    );
    store.close().unwrap();
}

#[test]
fn preview_counts_effective_changes_and_matches_both_files_on_repeat() {
    let root = oriel_core::test_root::TestDir::new("imp051", "merge");
    let mut initial = Settings::default();
    initial.set_string("iconFontScale", "0");
    initial.set_string("Theme", "light");
    let store = SettingsStore::new(&initial, root.path().join("settings.json"));
    store
        .named_workspaces()
        .merge_imported(&[workspace("a", "Old"), workspace("b", "Other")])
        .unwrap();
    let mut doc = backup::export_document(
        &Settings::default(),
        &[
            workspace("a", "New"),
            workspace("b", "Other"),
            workspace("c", "other"),
        ],
    );
    doc["preferences"]["Theme"] = json!("dark");
    let plan = plan(&doc).unwrap();
    let preview = store.preview_import(&plan).unwrap();
    assert_eq!(preview.keys, ["Theme"]);
    assert_eq!((preview.added(), preview.updated()), (1, 1));
    assert!(!store.path().exists());
    assert_eq!(store.named_workspaces().list().len(), 2);
    let ImportAttempt::Applied(done) = store.import_confirmed(&plan, &preview).unwrap() else {
        panic!("unchanged preview");
    };
    assert_eq!(done.diff, preview);
    let (disk, _) = Settings::load(store.path()).unwrap();
    assert_eq!(disk.get("Theme"), Some(json!("dark")));
    assert_eq!(disk.get("iconFontScale"), Some(json!(0.0)));
    let saved = oriel_core::named_workspaces::NamedWorkspaceStore::new(root.path());
    assert_eq!(saved.find_id("a").unwrap().name, "New");
    assert_eq!(saved.find_id("c").unwrap().name, "other (2)");
    let repeat = store.preview_import(&plan).unwrap();
    assert!(repeat.keys.is_empty());
    assert_eq!((repeat.added(), repeat.updated()), (0, 0));
    let ImportAttempt::Applied(done) = store.import_confirmed(&plan, &repeat).unwrap() else {
        panic!("repeat");
    };
    assert_eq!(done.diff, repeat);
    assert!(done.change.is_none());
    store.close().unwrap();
}

#[test]
fn identical_export_and_default_value_spellings_report_zero_effective_changes() {
    let root = oriel_core::test_root::TestDir::new("imp051", "defaults");
    let mut initial = Settings::default();
    initial.set_string("iconFontScale", "0");
    initial.set_string("density", "comfortable");
    initial.set_bool("ShowHiddenFiles", false);
    initial.set_number("CustomSidebarWidth", 280.0);
    let store = SettingsStore::new(&initial, root.path().join("settings.json"));
    let mut older = workspace("older", "Older");
    older.last_used_at = "2026-01-01T00:00:00Z".into();
    let mut newer = workspace("newer", "Newer");
    newer.last_used_at = "2026-02-01T00:00:00Z".into();
    store
        .named_workspaces()
        .merge_imported(&[older, newer])
        .unwrap();

    // Exact export of the current store (note: export sorts workspaces by lastUsedAt).
    let same_doc = backup::export_document(
        &store.snapshot(),
        &store.named_workspaces().snapshot_for_backup().unwrap(),
    );
    let same_plan = plan(&same_doc).unwrap();
    let same_preview = store.preview_import(&same_plan).unwrap();
    assert!(same_preview.keys.is_empty());
    assert_eq!((same_preview.added(), same_preview.updated()), (0, 0));

    // Only default spellings differ, without touching CustomSidebarWidth.
    let mut spellings = document();
    spellings["preferences"] = json!({
        "IconFontScale": "0",
        "Density": "2",
        "showHiddenFiles": false,
        "FavoritesOrderJson": "",
        "KeyBindingsJson": r#"{"version":1,"overrides":[]}"#,
        "SearchWindowActionsJson": "[]",
        "SearchFiltersJson": "[]"
    });
    let spellings_plan = plan(&spellings).unwrap();
    let spellings_preview = store.preview_import(&spellings_plan).unwrap();
    assert!(spellings_preview.keys.is_empty(), "{spellings_preview:?}");
    assert_eq!(
        (spellings_preview.added(), spellings_preview.updated()),
        (0, 0)
    );
    let ImportAttempt::Applied(done) = store
        .import_confirmed(&spellings_plan, &spellings_preview)
        .unwrap()
    else {
        panic!("default spellings");
    };
    assert!(done.diff.keys.is_empty());
    assert_eq!(
        store.snapshot().get("CustomSidebarWidth"),
        Some(json!(280.0))
    );
    let (disk, _) = Settings::load(store.path()).unwrap();
    assert_eq!(disk.get("CustomSidebarWidth"), Some(json!(280.0)));
    assert_eq!(disk.get("iconFontScale"), Some(json!(0.0)));
    assert_eq!(disk.get("density"), Some(json!("2")));
    store.close().unwrap();
}

#[test]
fn preview_rechecks_keys_and_workspace_ids_even_when_totals_match() {
    let root = oriel_core::test_root::TestDir::new("imp051", "recheck");
    let store = SettingsStore::new(&Settings::default(), root.path().join("settings.json"));
    let mut doc = document();
    doc["preferences"] = json!({"Theme":"dark","Language":"system"});
    let mut plan = plan(&doc).unwrap();
    let first = store.preview_import(&plan).unwrap();
    assert_eq!(first.keys, ["Theme"]);
    store.set("Theme", json!("dark")).unwrap();
    store.set("Language", json!("fr")).unwrap();
    store.flush_current().unwrap();
    let before = fs::read(store.path()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    store.on_change(move |record| tx.send(record).unwrap());
    let ImportAttempt::Reconfirm(second) = store.import_confirmed(&plan, &first).unwrap() else {
        panic!("changed settings");
    };
    assert_eq!(second.keys, ["Language"]);
    assert_eq!(before, fs::read(store.path()).unwrap());
    assert!(rx.try_recv().is_err());
    plan.workspaces = vec![workspace("a", "A"), workspace("b", "B")];
    let named = store.named_workspaces();
    named
        .merge_imported(&[workspace("a", "A"), workspace("b", "Previous")])
        .unwrap();
    let third = store.preview_import(&plan).unwrap();
    named
        .merge_imported(&[workspace("a", "Old"), workspace("b", "B")])
        .unwrap();
    let ImportAttempt::Reconfirm(last) = store.import_confirmed(&plan, &third).unwrap() else {
        panic!("changed workspace target");
    };
    assert_eq!((third.updated(), last.updated()), (1, 1));
    assert_eq!(named.find_id("a").unwrap().name, "Old");
    assert!(rx.try_recv().is_err());
    store.set("ConfirmDelete", json!(false)).unwrap();
    rx.try_recv().unwrap();
    let ImportAttempt::Applied(done) = store.import_confirmed(&plan, &last).unwrap() else {
        panic!("unrelated edit");
    };
    assert_eq!(done.diff, last);
    assert_eq!(rx.try_recv().unwrap().keys, ["Language"]);
    assert!(rx.try_recv().is_err());
    let (disk, _) = Settings::load(store.path()).unwrap();
    assert_eq!(disk.get("ConfirmDelete"), Some(json!(false)));
    assert_eq!(disk.get("Language"), Some(json!("system")));
    assert_eq!(named.find_id("a").unwrap().name, "A");
    store.close().unwrap();
}

#[test]
fn merge_replaces_by_id_appends_suffixes_names_and_preserves_autosave_and_unrelated_data() {
    let root_guard = oriel_core::test_root::TestDir::new("m910", "config");
    let root = root_guard.path().to_owned();
    let mut initial = Settings::default();
    initial.set_string("TabsJson", "_autosave session sentinel");
    initial.set_string("unrelated", "keep");
    let store = SettingsStore::new(&initial, root.join("settings.json"));
    let named = store.named_workspaces();
    named
        .merge_imported(&[workspace("a", "Example"), workspace("b", "Other")])
        .unwrap();
    named
        .merge_imported(&[
            workspace("a", "Updated"),
            workspace("c", "Other"),
            workspace("d", "other"),
        ])
        .unwrap();
    assert_eq!(named.find_id("a").unwrap().name, "Updated");
    assert_eq!(named.find_id("b").unwrap().name, "Other");
    assert_eq!(named.find_id("c").unwrap().name, "Other (2)");
    assert_eq!(named.find_id("d").unwrap().name, "other (3)");
    assert_eq!(named.list().len(), 4);
    assert!(named
        .merge_imported(&[workspace("_autosave", "bad")])
        .is_err());
    let plan = plan(&backup::export_document(
        &Settings::default(),
        &[workspace("e", "new")],
    ))
    .unwrap();
    store.import_batch(&plan.prefs, &plan.workspaces).unwrap();
    assert_eq!(
        store.snapshot().string_value("TabsJson"),
        Some("_autosave session sentinel")
    );
    assert_eq!(store.snapshot().string_value("unrelated"), Some("keep"));
    assert_eq!(named.list().len(), 5);
    store.close().unwrap();
}

#[test]
fn successful_batch_publishes_one_record_after_both_files_are_committed() {
    let root_guard = oriel_core::test_root::TestDir::new("m910", "config");
    let root = root_guard.path().to_owned();
    let store = SettingsStore::new(&Settings::default(), root.join("settings.json"));
    let named = store.named_workspaces();
    let check_store = store.clone();
    let check_named = named.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    store.on_change(move |record| {
        assert!(check_store.path().exists());
        assert_eq!(check_named.find_id("one").unwrap().name, "Imported");
        tx.send(record).unwrap();
    });
    let prefs: Vec<_> = [
        ("Language", json!("zh-Hans")),
        ("Theme", json!("dark")),
        ("SidebarShowHome", json!(false)),
        ("FavoritesOrderJson", json!(r#"["C:\\Example\\Docs"]"#)),
        ("KeyBindingsJson", json!(r#"{"version":1,"overrides":[]}"#)),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    let outcome = store
        .import_batch(&prefs, &[workspace("one", "Imported")])
        .unwrap();
    let record = rx.try_recv().unwrap();
    assert!(outcome.change.is_some());
    assert_eq!(record.keys.len(), prefs.len());
    for (key, value) in prefs {
        assert_eq!(record.get(&key), Some(value));
    }
    assert!(rx.try_recv().is_err());
    store.close().unwrap();
}

#[test]
fn write_document_validates_before_replacing_and_cleans_failed_temporary_files() {
    let root_guard = oriel_core::test_root::TestDir::new("m910", "config");
    let root = root_guard.path().to_owned();
    let path = root.join("backup.json");
    let doc = backup::export_document(&Settings::default(), &[]);
    let count = backup::write_document(&path, &doc).unwrap();
    let bytes = fs::read(&path).unwrap();
    assert_eq!(bytes.len() as u64, count);
    assert_eq!(bytes, serde_json::to_vec_pretty(&doc).unwrap());
    let mut invalid = doc.clone();
    invalid["preferences"]["unknown"] = true.into();
    assert!(backup::write_document(&path, &invalid).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let dir = root.join("occupied");
    fs::create_dir(&dir).unwrap();
    assert!(backup::write_document(&dir, &doc).is_err());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    let original_permissions = fs::metadata(&path).unwrap().permissions();
    let mut readonly = original_permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly).unwrap();
    let result = backup::write_document(&path, &document());
    fs::set_permissions(&path, original_permissions).unwrap();
    assert!(result.is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
}

#[test]
fn corrupt_workspace_store_is_not_recovered_or_overwritten_by_import() {
    let root_guard = oriel_core::test_root::TestDir::new("m910", "config");
    let root = root_guard.path().to_owned();
    let path = root.join("named-workspaces.json");
    fs::write(&path, b"corrupt existing workspace").unwrap();
    let store = SettingsStore::new(&Settings::default(), root.join("settings.json"));
    assert!(store.named_workspaces().snapshot_for_backup().is_err());
    assert!(store
        .import_batch(&[("Theme".into(), json!("dark"))], &[workspace("a", "A")])
        .is_err());
    assert_eq!(fs::read(&path).unwrap(), b"corrupt existing workspace");
    assert!(!store.path().exists());
    assert!(store
        .named_workspaces()
        .merge_imported(&[workspace("a", "A")])
        .is_err());
    assert_eq!(fs::read(&path).unwrap(), b"corrupt existing workspace");
}

#[cfg(not(feature = "release"))]
#[test]
fn failure_injection_restores_both_files_or_absence_and_fires_no_listener() {
    for stage in ["settings", "workspaces"] {
        for existing in ["present", "absent"] {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "rollback_failure_child", "--nocapture"])
                .env("ORIEL_CONFIG_BACKUP_FAIL", stage)
                .env("ORIEL_CONFIG_BACKUP_TEST_FILES", existing)
                .status()
                .unwrap();
            assert!(status.success(), "{stage} {existing}");
        }
    }
}

#[cfg(not(feature = "release"))]
#[test]
fn rollback_failure_child() {
    let Ok(existing) = std::env::var("ORIEL_CONFIG_BACKUP_TEST_FILES") else {
        return;
    };
    let root_guard = oriel_core::test_root::TestDir::new("m910", "config");
    let root = root_guard.path().to_owned();
    let settings_path = root.join("settings.json");
    let named_path = root.join("named-workspaces.json");
    let store = SettingsStore::new(&Settings::default(), settings_path.clone());
    if existing == "present" {
        fs::write(
            &settings_path,
            b"{ \"version\": 1, \"Theme\": \"light\" }\r\n",
        )
        .unwrap();
        store
            .named_workspaces()
            .merge_imported(&[workspace("old", "Old")])
            .unwrap();
    }
    let before_settings = fs::read(&settings_path).ok();
    let before_named = fs::read(&named_path).ok();
    let before_snapshot =
        backup::export_document(&store.snapshot(), &store.named_workspaces().list());
    let (tx, rx) = std::sync::mpsc::channel();
    store.on_change(move |c| {
        tx.send(c).unwrap();
    });
    let mut import = plan(&document()).unwrap();
    import.prefs = vec![("Theme".into(), json!("dark"))];
    import.workspaces = vec![workspace("new", "New")];
    let preview = store.preview_import(&import).unwrap();
    assert_eq!(preview.added(), 1);
    assert!(store.import_confirmed(&import, &preview).is_err());
    assert_eq!(fs::read(&settings_path).ok(), before_settings);
    assert_eq!(fs::read(&named_path).ok(), before_named);
    assert_eq!(
        backup::export_document(&store.snapshot(), &store.named_workspaces().list()),
        before_snapshot
    );
    assert!(rx.try_recv().is_err());
}

#[test]
fn both_spellings_of_one_preference_are_rejected_without_choosing_an_order() {
    let mut doc = document();
    doc["preferences"] = json!({"ShowHiddenFiles":true,"showHiddenFiles":false});
    assert_eq!(plan(&doc).unwrap_err(), InvalidReason::DuplicatePreference);
}

#[test]
fn format_and_version_failures_have_distinct_kinds_for_localized_ui() {
    let mut doc = document();
    doc["format"] = json!("Unsupported");
    assert_eq!(plan(&doc).unwrap_err().kind(), "format");
    let mut doc = document();
    doc["version"] = json!(2);
    assert_eq!(plan(&doc).unwrap_err().kind(), "version");
}

#[test]
fn prepared_export_owns_normalized_defaults_and_is_independent_of_later_edits() {
    let mut settings = Settings::default();
    settings.set_string("FavoritesOrderJson", "broken");
    settings.set_string("density", "compact");
    let snapshot = backup::ExportSnapshot::prepare(&settings, &[]);
    settings.set_string("Theme", "dark");
    let doc = snapshot.into_document();
    assert_eq!(doc["preferences"]["FavoritesOrderJson"], "[]");
    assert_eq!(doc["preferences"]["Density"], "0");
    assert_eq!(doc["preferences"]["Theme"], "system");
    assert!(plan(&doc).is_ok());
}

#[test]
fn named_store_preserves_older_minimal_home_records() {
    let root_guard = oriel_core::test_root::TestDir::new("m910", "config");
    let root = root_guard.path().to_owned();
    fs::write(
        root.join("named-workspaces.json"),
        json!([{
            "id":"older","name":"Older","tabs":[{"kind":"home"},{"kind":"home"}],
            "createdAt":"2026-01-01T00:00:00Z","lastUsedAt":"2026-01-01T00:00:00Z"
        }])
        .to_string(),
    )
    .unwrap();
    let named = oriel_core::named_workspaces::NamedWorkspaceStore::new(&root);
    let old = named.find_id("older").unwrap();
    assert_eq!(old.session.tabs.len(), 2);
    assert!(old
        .session
        .tabs
        .iter()
        .all(|t| t.kind == TabKind::Home && t.view == ViewMode::Home));
}

#[test]
fn batch_and_set_publish_equivalent_snapshots_and_normalized_keys() {
    let first_guard = oriel_core::test_root::TestDir::new("m910", "config");
    let first = first_guard.path().to_owned();
    let second_guard = oriel_core::test_root::TestDir::new("m910", "config");
    let second = second_guard.path().to_owned();
    let ordinary = SettingsStore::new(&Settings::default(), first.join("settings.json"));
    let imported = SettingsStore::new(&Settings::default(), second.join("settings.json"));
    let mut window = ordinary.snapshot();
    let mut other_window = imported.snapshot();
    let prefs: Vec<(String, Value)> = vec![
        ("Language".into(), json!("pt")),
        ("Theme".into(), json!("dracula")),
        ("SidebarShowFavorites".into(), json!(false)),
        (
            "FavoritesOrderJson".into(),
            json!(r#"["C:\\Example\\Docs"]"#),
        ),
        (
            "KeyBindingsJson".into(),
            json!(r#"{"version":1,"overrides":[{"command":"span.edit.copy","keys":[] }]}"#),
        ),
        ("iconFontScale".into(), json!("3.5")),
    ];
    let mut keys = std::collections::BTreeSet::new();
    for (key, value) in &prefs {
        let change = ordinary.set(key, value.clone()).unwrap().unwrap();
        keys.extend(change.keys.iter().cloned());
        ordinary.apply_change(&mut window, &change);
    }
    let change = imported.import_batch(&prefs, &[]).unwrap().change.unwrap();
    imported.apply_change(&mut other_window, &change);
    assert_eq!(
        change
            .keys
            .iter()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        keys
    );
    assert_eq!(
        backup::export_document(&window, &[]),
        backup::export_document(&other_window, &[])
    );
    ordinary.close().unwrap();
    imported.close().unwrap();
}

#[test]
fn invalid_batch_cannot_publish_or_persist_a_partial_change() {
    let root_guard = oriel_core::test_root::TestDir::new("m910", "config");
    let root = root_guard.path().to_owned();
    let store = SettingsStore::new(&Settings::default(), root.join("settings.json"));
    let (tx, rx) = std::sync::mpsc::channel();
    store.on_change(move |record| {
        tx.send(record).unwrap();
    });
    for invalid in ["OnboardingCompleted", "IndexRootsJson", "unknown"] {
        assert!(store
            .import_batch(
                &[
                    ("Theme".into(), json!("dark")),
                    (invalid.into(), json!(true))
                ],
                &[]
            )
            .is_err());
        assert_eq!(
            store.snapshot().get_string("Theme").as_deref(),
            Some("system")
        );
        assert!(!store.path().exists());
        assert!(rx.try_recv().is_err());
    }
}

#[test]
fn every_defined_tab_enum_survives_named_store_reload() {
    let root_guard = oriel_core::test_root::TestDir::new("m910", "config");
    let root = root_guard.path().to_owned();
    let store = SettingsStore::new(&Settings::default(), root.join("settings.json"));
    let mut w = workspace("all", "All modes");
    w.session.tabs = ViewMode::ALL
        .into_iter()
        .map(|view| TabRecord {
            id: format!("tab-{}", view.value()),
            view,
            ..w.session.tabs[0].clone()
        })
        .collect();
    store
        .named_workspaces()
        .merge_imported(&[w.clone()])
        .unwrap();
    store.close().unwrap();
    let fresh = oriel_core::named_workspaces::NamedWorkspaceStore::new(&root);
    assert_eq!(fresh.find_id("all").unwrap(), w);
}

#[test]
fn merge_preserves_stored_autosave_and_never_exports_it() {
    let root_guard = oriel_core::test_root::TestDir::new("m910", "config");
    let root = root_guard.path().to_owned();
    let mut doc = backup::export_document(&Settings::default(), &[workspace("saved", "Saved")]);
    // Convert the portable tab back to the existing store's pixel representation.
    doc["workspaces"][0]["id"] = json!("_autosave");
    doc["workspaces"][0]["tabs"][0]["iconSize"] = json!(96);
    doc["workspaces"][0]["tabs"][0]
        .as_object_mut()
        .unwrap()
        .remove("iconPixelSize");
    let before = doc["workspaces"][0].clone();
    fs::write(
        root.join("named-workspaces.json"),
        serde_json::to_vec(&doc["workspaces"]).unwrap(),
    )
    .unwrap();
    let named = oriel_core::named_workspaces::NamedWorkspaceStore::new(&root);
    assert!(named.list().is_empty());
    named.merge_imported(&[workspace("a", "A")]).unwrap();
    let disk: Value =
        serde_json::from_slice(&fs::read(root.join("named-workspaces.json")).unwrap()).unwrap();
    assert_eq!(disk[0], before);
    assert_eq!(named.list().len(), 1);
    assert_eq!(named.snapshot_for_backup().unwrap(), named.list());
}

#[test]
fn legacy_empty_path_and_header_survive_import_and_reload() {
    let root_guard = oriel_core::test_root::TestDir::new("m910", "config");
    let root = root_guard.path().to_owned();
    let mut doc =
        backup::export_document(&Settings::default(), &[workspace("empty", "Empty strings")]);
    doc["workspaces"][0]["tabs"][0]["path"] = json!("");
    doc["workspaces"][0]["tabs"][0]["header"] = json!("");
    let plan = plan(&doc).unwrap();
    let store = SettingsStore::new(&Settings::default(), root.join("settings.json"));
    store.import_batch(&plan.prefs, &plan.workspaces).unwrap();
    store.close().unwrap();
    let fresh = oriel_core::named_workspaces::NamedWorkspaceStore::new(&root);
    assert_eq!(fresh.find_id("empty").unwrap(), plan.workspaces[0]);
}

#[test]
fn actual_readonly_write_failures_preserve_both_files_memory_and_listener_silence() {
    for filename in ["settings.json", "named-workspaces.json"] {
        let root_guard = oriel_core::test_root::TestDir::new("m910", "config");
        let root = root_guard.path().to_owned();
        let store = SettingsStore::new(&Settings::default(), root.join("settings.json"));
        store
            .import_batch(
                &[("Theme".into(), json!("light"))],
                &[workspace("old", "Old")],
            )
            .unwrap();
        let before = backup::export_document(&store.snapshot(), &store.named_workspaces().list());
        let settings_bytes = fs::read(store.path()).unwrap();
        let workspace_bytes = fs::read(root.join("named-workspaces.json")).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        store.on_change(move |record| {
            tx.send(record).unwrap();
        });
        let path = root.join(filename);
        let original = fs::metadata(&path).unwrap().permissions();
        let mut readonly = original.clone();
        readonly.set_readonly(true);
        fs::set_permissions(&path, readonly).unwrap();
        let result = store.import_batch(
            &[("Theme".into(), json!("dark"))],
            &[workspace("new", "New")],
        );
        fs::set_permissions(&path, original).unwrap();
        assert!(result.is_err());
        assert_eq!(fs::read(store.path()).unwrap(), settings_bytes);
        assert_eq!(
            fs::read(root.join("named-workspaces.json")).unwrap(),
            workspace_bytes
        );
        assert_eq!(
            backup::export_document(&store.snapshot(), &store.named_workspaces().list()),
            before
        );
        assert!(rx.try_recv().is_err());
        store.close().unwrap();
    }
}

#[cfg(feature = "release")]
#[test]
fn release_import_ignores_dev_failure_environment() {
    if std::env::var("ORIEL_CONFIG_BACKUP_TEST_RELEASE").is_ok() {
        let root_guard = oriel_core::test_root::TestDir::new("m910", "config");
        let root = root_guard.path().to_owned();
        let store = SettingsStore::new(&Settings::default(), root.join("settings.json"));
        store
            .import_batch(
                &[("Theme".into(), json!("dark"))],
                &[workspace("new", "New")],
            )
            .unwrap();
        assert_eq!(
            store.snapshot().get_string("Theme").as_deref(),
            Some("dark")
        );
        assert!(store.named_workspaces().find_id("new").is_some());
        store.close().unwrap();
        return;
    }
    for stage in ["settings", "workspaces"] {
        assert!(std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "release_import_ignores_dev_failure_environment"])
            .env("ORIEL_CONFIG_BACKUP_TEST_RELEASE", "1")
            .env("ORIEL_CONFIG_BACKUP_FAIL", stage)
            .status()
            .unwrap()
            .success());
    }
}

#[test]
fn sidebar_order_settings_file_and_backup_round_trip() {
    let layout = json!([
        { "section": "favorites", "entries": [r"drives:C:\", "network:connection:123"] },
        { "section": "labels", "entries": [] }
    ]);
    let orders = [
        ("SidebarSectionOrderJson", json!(["network"])),
        ("SidebarLabelOrderJson", json!(["Green"])),
        ("SidebarDriveOrderJson", json!([r"D:\"])),
        ("SidebarCloudOrderJson", json!([r"D:\Example"])),
        ("SidebarNetworkOrderJson", json!(["connection:123"])),
        ("SidebarLayoutJson", layout),
    ]
    .map(|(key, value)| (key, value.to_string()));
    let mut settings = Settings::default();
    let defaults = backup::export_document(&settings, &[]);
    for (key, order) in &orders {
        assert_eq!(defaults["preferences"][key], "[]", "{key}");
        settings.set_string(key, order);
    }
    let doc = backup::export_document(&settings, &[]);
    let import = plan(&doc).unwrap();
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "sidebar-order-{}-{:?}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let path = root.join("settings.json");
    let store = SettingsStore::new(&Settings::default(), path.clone());
    store
        .import_batch(&import.prefs, &import.workspaces)
        .unwrap();
    store.close().unwrap();
    let (mut restored, _) = Settings::load(&path).unwrap();
    for (key, order) in &orders {
        assert_eq!(doc["preferences"][key], *order);
        assert_eq!(restored.string_value(key), Some(order.as_str()));
        restored.set_string(key, "[3]");
    }
    let assert_nothing_exported = |settings: &Settings| {
        let doc = backup::export_document(settings, &[]);
        for (key, _) in &orders {
            assert_eq!(doc["preferences"][key], "[]", "{key}");
        }
    };
    assert_nothing_exported(&restored);
    // An address with a user name must not leave this computer.
    let address = "sftp://example@host:22/path";
    restored.set_string("SidebarNetworkOrderJson", &json!([address]).to_string());
    let entry = format!("network:{address}");
    let layout = json!([{ "section": "favorites", "entries": [entry] }]);
    restored.set_string("SidebarLayoutJson", &layout.to_string());
    assert_nothing_exported(&restored);

    // The same publication path as a sidebar drop, followed by a backup restore.
    let store = SettingsStore::new(&Settings::default(), root.join("windows.json"));
    let (tx, rx) = std::sync::mpsc::channel();
    store.on_change(move |change| tx.send(change).unwrap());
    let mut first = store.snapshot();
    let mut second = store.snapshot();
    for (key, order) in &orders {
        first.set_string(key, order);
    }
    store.publish_merged(&mut first, &[]).unwrap();
    store.apply_change(&mut second, &rx.try_recv().unwrap());
    for (key, order) in &orders {
        assert_eq!(second.get(key).unwrap(), order.as_str());
    }
    let reset = plan(&defaults).unwrap();
    store.import_batch(&reset.prefs, &reset.workspaces).unwrap();
    let change = rx.try_recv().unwrap();
    for window in [&mut first, &mut second] {
        store.apply_change(window, &change);
        for (key, _) in &orders {
            assert_eq!(window.get(key).unwrap(), "[]");
        }
    }
    store.close().unwrap();
}

#[test]
fn sidebar_order_of_an_old_backup_replaces_the_layout_saved_here() {
    let layout = r#"[{"entries":["drives:C:\\"],"section":"favorites"}]"#;
    let sections = r#"["network"]"#;
    let mut settings = Settings::default();
    settings.set_string("SidebarLayoutJson", layout);
    let root = oriel_core::test_root::TestDir::new("sidebar-order", "old-backup");
    let store = SettingsStore::new(&settings, root.path().join("settings.json"));
    let import = |keys: &[(&str, &str)]| {
        let prefs: Vec<_> = keys.iter().map(|&(k, v)| (k.into(), v.into())).collect();
        let mut plan = plan(&document()).unwrap();
        plan.prefs = prefs;
        let preview = store.preview_import(&plan).unwrap();
        if keys.len() == 1 && keys[0].0 == "SidebarSectionOrderJson" {
            assert!(preview.keys.iter().any(|k| k == "SidebarLayoutJson"));
        }
        let ImportAttempt::Applied(done) = store.import_confirmed(&plan, &preview).unwrap() else {
            panic!("unchanged sidebar");
        };
        assert_eq!(done.diff, preview);
        let saved = store.snapshot();
        saved.string_value("SidebarLayoutJson").unwrap().to_owned()
    };
    // A backup without any order leaves the layout alone.
    assert_eq!(import(&[("Theme", "dark")]), layout);
    assert_eq!(import(&[("SidebarSectionOrderJson", sections)]), "[]");
    // A new backup carries both, and its own layout counts.
    let both = [
        ("SidebarSectionOrderJson", sections),
        ("SidebarLayoutJson", layout),
    ];
    assert_eq!(import(&both), layout);
    store.close().unwrap();
}
