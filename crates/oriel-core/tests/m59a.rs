use oriel_core::{
    cli::Cli,
    launch::Launch,
    named_workspaces::{NamedWorkspaceStore, RenameResult},
    session::{startup, EmptyReason, Session, Startup, TabKind, TabRecord},
    settings::{Settings, SettingsStore},
    view_mode::ViewMode,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn tab(kind: TabKind, view: ViewMode, size: u32) -> TabRecord {
    TabRecord {
        id: "tab-a".into(),
        header: "测试".into(),
        path: (kind == TabKind::Folder).then(|| r"D:\fixture\folder".into()),
        view,
        icon_size: size,
        kind,
    }
}

#[test]
fn records_keep_kind_and_pixel_size_and_reject_tool_views() {
    for view in ViewMode::ALL {
        for size in [16, 48, 96, 256] {
            let kind = match view {
                ViewMode::Home => TabKind::Home,
                ViewMode::RecycleBin => TabKind::Bin,
                _ => TabKind::Folder,
            };
            let record = tab(kind, view, size);
            let expected = (!matches!(view, ViewMode::Settings | ViewMode::ActionLog))
                .then_some(record.clone());
            assert_eq!(TabRecord::parse(&record.to_json()), expected);
        }
    }
    let legacy = TabRecord::parse(&json!({"id":"1","path":"D:\\work","viewMode":999})).unwrap();
    assert_eq!(
        (legacy.kind, legacy.view, legacy.icon_size),
        (TabKind::Folder, ViewMode::MillerColumns, 48)
    );
    assert_eq!(
        TabRecord::parse(&json!({"path":null,"viewMode":"bad"}))
            .unwrap()
            .view,
        ViewMode::Home
    );
    assert_eq!(
        TabRecord::parse(&json!({"kind":"bin","viewMode":1}))
            .unwrap()
            .view,
        ViewMode::RecycleBin
    );
    assert!(TabRecord::parse(&json!({"kind":"folder","path":""})).is_none());
}

#[test]
fn reopening_starts_at_home_with_optional_background_tabs() {
    let mut settings = Settings::default();
    let cli = Cli::default();
    let folder = tab(TabKind::Folder, ViewMode::Details, 48);
    Session {
        tabs: vec![folder.clone()],
        active: 0,
    }
    .write(&mut settings);
    assert_eq!(
        startup(&settings, &cli, false),
        Startup::Home { behaviour: 0 }
    );
    settings.set_number("Tab1StartupBehavior", 0.0);
    assert_eq!(
        startup(&settings, &cli, false),
        Startup::Home { behaviour: 0 }
    );
    settings.set_number("Tab1StartupBehavior", 1.0);
    let Startup::Restore(first) = startup(&settings, &cli, false) else {
        panic!()
    };
    assert_eq!(first.tabs[first.active].kind, TabKind::Home);
    assert_eq!(first.tabs.len(), 2);
    assert!(first.tabs.contains(&folder));
    first.write(&mut settings);
    assert_eq!(startup(&settings, &cli, false), Startup::Restore(first));
    assert_eq!(
        startup(
            &settings,
            &Cli {
                folder: Some(r"D:\other".into()),
                ..Cli::default()
            },
            false
        ),
        Startup::Explicit
    );
}

#[test]
fn startup_respects_precedence_and_falls_back_from_unusable_sessions() {
    let mut settings = Settings::default();
    let cli = Cli::default();
    settings.set_number("Tab1StartupBehavior", 1.0);
    assert_eq!(
        startup(&settings, &cli, false),
        Startup::Fallback(EmptyReason::Missing)
    );
    for (json, reason) in [
        (json!([]), EmptyReason::Empty),
        (json!("["), EmptyReason::Corrupt),
        (json!([{"kind":"folder","path":""}]), EmptyReason::Empty),
    ] {
        settings.set_json("TabsJson", json);
        assert_eq!(startup(&settings, &cli, false), Startup::Fallback(reason));
    }
    let mut session = Session {
        tabs: vec![
            tab(TabKind::Home, ViewMode::Home, 48),
            tab(TabKind::Bin, ViewMode::RecycleBin, 96),
        ],
        active: 1,
    };
    session.write(&mut settings);
    assert!(settings.json("TabsJson").unwrap().is_array());
    settings.set_number("ActiveTabIndex", 99.0);
    session.active = 0;
    assert_eq!(
        startup(&settings, &cli, false),
        Startup::Restore(session.clone())
    );
    settings.set_number("ActiveTabIndex", -1.0);
    assert_eq!(startup(&settings, &cli, false), Startup::Restore(session));
    let instrumentation = Cli {
        startup: true,
        exit_after_first_frame: true,
        exit_after_ms: Some(100),
        out: Some("out".into()),
        ..Cli::default()
    };
    assert!(matches!(
        startup(&settings, &instrumentation, false),
        Startup::Restore(_)
    ));
    settings.set_number("Tab1StartupBehavior", 0.0);
    assert_eq!(
        startup(&settings, &cli, false),
        Startup::Home { behaviour: 0 }
    );
    settings.set_number("Tab1StartupBehavior", 2.0);
    assert_eq!(
        startup(&settings, &cli, false),
        Startup::Home { behaviour: 2 }
    );
    settings.set_string("Tab1StartupPath", r"\\unreachable\share\folder");
    assert_eq!(
        startup(&settings, &cli, false),
        Startup::Path {
            path: r"\\unreachable\share\folder".into(),
            view: ViewMode::MillerColumns
        }
    );
    settings.set_number("Tab1StartupViewMode", 8.0);
    assert!(matches!(
        startup(&settings, &cli, false),
        Startup::Path {
            view: ViewMode::List,
            ..
        }
    ));
    for cli in [
        Cli {
            launch: Launch::Missing("missing".into()),
            ..Cli::default()
        },
        Cli {
            launch: Launch::Home,
            ..Cli::default()
        },
        Cli {
            select_name: Some("file".into()),
            ..Cli::default()
        },
        Cli {
            scroll_bench: true,
            ..Cli::default()
        },
        Cli {
            nav_bench: vec!["bench".into()],
            ..Cli::default()
        },
        Cli {
            thumb_bench_ui: Some("bench".into()),
            ..Cli::default()
        },
    ] {
        assert_eq!(startup(&settings, &cli, false), Startup::Explicit);
    }
    assert_eq!(startup(&settings, &cli, true), Startup::Explicit);
}

#[test]
fn recent_folders_reject_all_virtual_location_kinds_on_load_and_visit() {
    let excluded = [
        r"archive://D:\a.zip/sub",
        "ftp://host/",
        "ftps://host/",
        "sftp://host/",
        r"\\server",
        r"\\wsl$",
        r"\\wsl.localhost",
        "labels://Red",
        "devfake://one",
    ];
    assert!(oriel_core::location::VirtualLocation::parse("labels://Red").is_none());
    let mut settings = Settings::default();
    let saved: Vec<_> = excluded
        .into_iter()
        .chain([r"D:\folder", r"\\server\share\folder"])
        .collect();
    settings.set_json("RecentFoldersJson", json!(saved));
    let dir = oriel_core::test_root::TestDir::new("m59a/tests", "recent");
    let store = SettingsStore::new(&settings, dir.path().join("settings.json"));
    assert_eq!(
        store.recent_folders(),
        [
            PathBuf::from(r"D:\folder"),
            PathBuf::from(r"\\server\share\folder")
        ]
    );
    for path in excluded {
        assert_eq!(store.note_recent_folder(Path::new(path)), None, "{path}");
    }
}

#[test]
fn recent_folders_remove_clear_notify_and_survive_stale_saves() {
    let mut settings = Settings::default();
    settings.set_json("RecentFoldersJson", json!([r"D:\One", r"D:\Two"]));
    let path =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("imp008-{}.json", std::process::id()));
    let store = SettingsStore::new(&settings, path.clone());
    let mut first = store.snapshot();
    let mut second = store.snapshot();
    let a = store.subscribe_recent_folders();
    let b = store.subscribe_recent_folders();
    assert!(!store.remove_recent_folder(Path::new(r"D:\absent")));
    assert_eq!(store.recent_folders_generation(), 0);
    assert!(a.try_recv().is_err() && b.try_recv().is_err());
    assert!(store.remove_recent_folder(Path::new(r"d:\ONE\")));
    assert_eq!(store.recent_folders_generation(), 1);
    assert!(a.try_recv().is_ok() && b.try_recv().is_ok());
    assert!(!store.remove_recent_folder(Path::new(r"D:\One")));
    store.save_merged(&mut first, &[]).unwrap();
    store.save_merged(&mut second, &[]).unwrap();
    let load = || Settings::load(&path).unwrap().0;
    assert_eq!(load().json("RecentFoldersJson"), Some(&json!([r"D:\Two"])));
    assert!(a.try_recv().is_err() && b.try_recv().is_err());
    assert!(store.clear_recent_folders());
    assert!(a.try_recv().is_ok() && b.try_recv().is_ok());
    assert!(!store.clear_recent_folders());
    assert_eq!(store.recent_folders_generation(), 2);
    assert!(a.try_recv().is_err() && b.try_recv().is_err());
    second.set_json("RecentFoldersJson", json!([r"D:\stale"]));
    store.save_merged(&mut first, &[]).unwrap();
    store.save_merged(&mut second, &[]).unwrap();
    assert_eq!(load().json("RecentFoldersJson"), Some(&json!([])));
    assert!(SettingsStore::new(&load(), path.clone())
        .recent_folders()
        .is_empty());
    fs::remove_file(path).unwrap();
}

#[test]
fn recent_folders_merge_across_windows_and_notify_only_on_change() {
    let dir = oriel_core::test_root::TestDir::new("m59a/tests", "recent");
    let store = SettingsStore::new(&Settings::default(), dir.path().join("settings.json"));
    let changes = store.subscribe_recent_folders();
    for path in [
        r"D:\",
        "PC",
        "xy",
        "::home::",
        "shell:RecycleBinFolder",
        r"\\server\share\",
    ] {
        assert_eq!(store.note_recent_folder(Path::new(path)), None);
    }
    assert!(changes.try_recv().is_err());
    for path in [r"D:\One", r"D:\Two", r"d:\ONE"] {
        store.note_recent_folder(Path::new(path)).unwrap();
    }
    assert_eq!(
        store.recent_folders(),
        [PathBuf::from(r"d:\ONE"), PathBuf::from(r"D:\Two")]
    );
    changes.try_recv().unwrap();
    assert_eq!(store.recent_folders_generation(), 3);
    assert_eq!(store.note_recent_folder(Path::new(r"d:\ONE")), None);
    std::thread::scope(|scope| {
        for window in 0..2 {
            let store = store.clone();
            scope.spawn(move || {
                for index in 0..9 {
                    store.note_recent_folder(Path::new(&format!(r"D:\{window}\{index}")));
                }
            });
        }
    });
    assert_eq!(store.recent_folders().len(), 20);
    for window in 0..2 {
        for index in 0..9 {
            assert!(store
                .recent_folders()
                .contains(&PathBuf::from(format!(r"D:\{window}\{index}"))));
        }
    }
    store.note_recent_folder(Path::new(r"D:\Newest")).unwrap();
    let mut stale = store.snapshot();
    stale.set_json("RecentFoldersJson", json!(["D:\\stale"]));
    store
        .save_merged(&mut stale, &["RecentFoldersJson"])
        .unwrap();
    let (saved, _) = Settings::load(store.path()).unwrap();
    let array = saved.json("RecentFoldersJson").unwrap().as_array().unwrap();
    assert_eq!(array.len(), 20);
    assert_eq!(array[0], "D:\\Newest");
    assert!(!array.contains(&json!("D:\\Two")));
}

#[test]
fn named_workspace_store_round_trips_and_preserves_identity_on_overwrite() {
    let dir_guard = oriel_core::test_root::TestDir::new("m59a/tests", "workspace");
    let dir = dir_guard.path();
    let legacy = dir.join("workspaces.json");
    fs::write(&legacy, b"legacy fixture").unwrap();
    let store = NamedWorkspaceStore::new(dir);
    let session = Session {
        tabs: vec![tab(TabKind::Folder, ViewMode::Details, 96)],
        active: 0,
    };
    let first = store.save("Alpha", session.clone()).unwrap().unwrap();
    let beta = store.save("Beta", session.clone()).unwrap().unwrap();
    let overwrite = store.save("ALPHA", session).unwrap().unwrap();
    assert_eq!(
        (overwrite.id.as_str(), overwrite.created_at.as_str()),
        (first.id.as_str(), first.created_at.as_str())
    );
    assert_eq!(store.find("alpha").unwrap().name, "ALPHA");
    assert_eq!(store.list()[0].id, first.id);
    assert_eq!(
        store.rename(&first.id, "beta").unwrap(),
        RenameResult::Conflict
    );
    assert_eq!(
        store.rename(&first.id, "  ").unwrap(),
        RenameResult::Ignored
    );
    assert_eq!(
        store.rename(&first.id, "Gamma").unwrap(),
        RenameResult::Renamed
    );
    assert_eq!(
        store.rename(&first.id, " Gamma ").unwrap(),
        RenameResult::Ignored
    );
    assert!(store.touch(&beta.id).unwrap());
    assert_eq!(store.list()[0].id, beta.id);
    assert!(store.delete(&beta.id).unwrap());
    let text = fs::read_to_string(dir.join("named-workspaces.json")).unwrap();
    assert!(text.starts_with("[\n  {"));
    let value: Value = serde_json::from_str(&text).unwrap();
    let item = value[0].as_object().unwrap();
    for key in [
        "id",
        "name",
        "tabs",
        "activeTabIndex",
        "createdAt",
        "lastUsedAt",
    ] {
        assert!(item.contains_key(key));
    }
    assert_eq!(item.len(), 6);
    assert!(item["createdAt"].as_str().unwrap().ends_with('Z'));
    assert_eq!(item["tabs"][0]["iconSize"], 96);
    assert!(!dir.join("named-workspaces.json.tmp").exists());
    assert_eq!(
        NamedWorkspaceStore::new(dir).find("Gamma").unwrap().id,
        first.id
    );
    assert_eq!(fs::read(legacy).unwrap(), b"legacy fixture");
}

#[test]
fn workspace_with_no_valid_tabs_does_not_hide_healthy_entries() {
    let dir_guard = oriel_core::test_root::TestDir::new("m59a/tests", "workspace");
    let dir = dir_guard.path();
    let store = NamedWorkspaceStore::new(dir);
    store
        .save(
            "Healthy",
            Session {
                tabs: vec![tab(TabKind::Folder, ViewMode::List, 96)],
                active: 0,
            },
        )
        .unwrap();
    let file = dir.join("named-workspaces.json");
    let mut entries: Vec<Value> = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    entries.push(json!({
        "id": "empty", "name": "Empty", "activeTabIndex": 2,
        "createdAt": "2026-01-01T00:00:00.000Z", "lastUsedAt": "2026-01-01T00:00:00.000Z",
        "tabs": [{"kind": "folder", "path": ""}]
    }));
    fs::write(&file, serde_json::to_vec(&entries).unwrap()).unwrap();
    let store = NamedWorkspaceStore::new(dir);
    assert_eq!(store.find("Healthy").unwrap().session.tabs[0].icon_size, 96);
    assert!(store.find("Empty").unwrap().session.tabs.is_empty());
    assert!(file.exists());
}

#[test]
fn workspace_overwrite_requires_confirmation_for_the_current_identity() {
    use oriel_core::named_workspaces::SaveResult;
    let dir_guard = oriel_core::test_root::TestDir::new("m59a/tests", "workspace");
    let dir = dir_guard.path();
    let store = NamedWorkspaceStore::new(dir);
    let session = Session {
        tabs: vec![tab(TabKind::Home, ViewMode::Home, 48)],
        active: 0,
    };
    assert_eq!(
        store.save_confirmed("  ", &session, None).unwrap(),
        SaveResult::Empty
    );
    let first = store.save("Alpha", session.clone()).unwrap().unwrap();
    assert_eq!(
        store.save_confirmed("ALPHA", &session, None).unwrap(),
        SaveResult::Confirm(first.clone())
    );
    assert_eq!(store.find("Alpha").unwrap(), first);
    let SaveResult::Saved {
        entry,
        overwrite: true,
    } = store
        .save_confirmed("ALPHA", &session, Some(&first.id))
        .unwrap()
    else {
        panic!("confirmed overwrite was refused");
    };
    assert_eq!(
        (entry.name.as_str(), &entry.id, &entry.created_at),
        ("ALPHA", &first.id, &first.created_at)
    );
    store.delete(&first.id).unwrap();
    assert_eq!(
        store
            .save_confirmed("ALPHA", &session, Some(&first.id))
            .unwrap(),
        SaveResult::Missing
    );
    assert!(store.find("ALPHA").is_none());
    let replacement = store.save("Alpha", session.clone()).unwrap().unwrap();
    assert_eq!(
        store
            .save_confirmed("ALPHA", &session, Some(&first.id))
            .unwrap(),
        SaveResult::Confirm(replacement)
    );
}

#[test]
fn bad_named_workspace_file_is_preserved_and_saving_recovers() {
    let dir_guard = oriel_core::test_root::TestDir::new("m59a/tests", "workspace");
    let dir = dir_guard.path();
    fs::write(dir.join("named-workspaces.json"), b"{broken").unwrap();
    let store = NamedWorkspaceStore::new(dir);
    assert!(
        dir.join("named-workspaces.json").exists(),
        "construction is lazy"
    );
    assert!(store.list().is_empty());
    let backup = fs::read_dir(dir)
        .unwrap()
        .map(|item| item.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("named-workspaces.json.bad-")
        })
        .unwrap();
    assert_eq!(fs::read(backup).unwrap(), b"{broken");
    assert!(store
        .save(
            "Recovered",
            Session {
                tabs: vec![tab(TabKind::Home, ViewMode::Home, 48)],
                active: 0
            }
        )
        .unwrap()
        .is_some());
}

#[test]
fn failed_workspace_quarantine_blocks_later_saves() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir_guard = oriel_core::test_root::TestDir::new("m59a/tests", "workspace");
    let dir = dir_guard.path();
    let file = dir.join("named-workspaces.json");
    fs::write(&file, b"{broken").unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&file)
        .unwrap();
    let settings = SettingsStore::new(&Settings::default(), dir.join("settings.json"));
    let store = settings.named_workspaces();
    assert!(store.list().is_empty());
    drop(lock);
    let session = Session {
        tabs: vec![tab(TabKind::Home, ViewMode::Home, 48)],
        active: 0,
    };
    assert!(store.save("new", session).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"{broken");
    // A subsequent readable file must not clear the session's write refusal.
    fs::write(&file, b"[]").unwrap();
    assert!(settings.import_batch(&[], &[]).is_err());
    assert!(!settings.path().exists());
    assert_eq!(fs::read(file).unwrap(), b"[]");
}

#[test]
fn workspace_save_preserves_unknown_record_and_tab_fields() {
    let dir_guard = oriel_core::test_root::TestDir::new("m59a/tests", "workspace");
    let dir = dir_guard.path();
    let file = dir.join("named-workspaces.json");
    let session = Session {
        tabs: vec![tab(TabKind::Home, ViewMode::Home, 48)],
        active: 0,
    };
    NamedWorkspaceStore::new(dir)
        .save("one", session.clone())
        .unwrap();
    let mut rows: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    rows[0]["future"] = json!({"a":[1,2]});
    rows[0]["tabs"][0]["futureTab"] = json!(42);
    fs::write(&file, rows.to_string()).unwrap();
    NamedWorkspaceStore::new(dir).save("one", session).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    assert_eq!(saved[0]["future"], rows[0]["future"]);
    assert_eq!(saved[0]["tabs"][0]["futureTab"], 42);
}

#[test]
fn newer_settings_preserved_once_across_snapshots_and_pruned() {
    let dir_guard = oriel_core::test_root::TestDir::new("m59a/tests", "workspace");
    let dir = dir_guard.path();
    let file = dir.join("settings.json");
    let original = br#"{ "version":2, "future":[42] }"#;
    fs::write(&file, original).unwrap();
    let (mut settings, _) = Settings::load(&file).unwrap();
    let backups = || {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("settings.json.v")
            })
            .collect::<Vec<_>>()
    };
    assert!(backups().is_empty());
    let mut other = settings.clone();
    settings.set_bool("changed", true);
    settings.save(&file).unwrap();
    other.save(&file).unwrap();
    assert_eq!(backups().len(), 1);
    assert_eq!(fs::read(&backups()[0]).unwrap(), original);
    let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved["version"], 2);
    assert_eq!(saved["future"], json!([42]));
    for v in 3..7 {
        fs::write(&file, json!({"version": v}).to_string()).unwrap();
        Settings::load(&file).unwrap().0.save(&file).unwrap();
    }
    assert_eq!(backups().len(), 3);
}

#[test]
fn import_as_first_write_preserves_newer_settings_and_workspace_extensions() {
    let dir_guard = oriel_core::test_root::TestDir::new("m59a/tests", "workspace");
    let dir = dir_guard.path();
    let path = dir.join("settings.json");
    let original = br#"{ "version":2, "future":true }"#;
    fs::write(&path, original).unwrap();
    let store = SettingsStore::new(&Settings::load(&path).unwrap().0, path.clone());
    let file = dir.join("named-workspaces.json");
    fs::write(&file, br#"[{"id":"w","name":"old","createdAt":"a","lastUsedAt":"b","extra":42,"tabs":[{"kind":"home","id":"t","futureTab":true}]}]"#).unwrap();
    let mut rows = store.named_workspaces().list();
    rows[0].name = "new".into();
    store
        .import_batch(&[("Theme".into(), json!("dark"))], &rows)
        .unwrap();
    store.flush_current().unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["version"], 2);
    assert_eq!(saved["future"], true);
    assert_eq!(saved["Theme"], "dark");
    let backups: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("settings.json.v2-")
        })
        .collect();
    assert_eq!(backups.len(), 1);
    assert_eq!(fs::read(backups[0].path()).unwrap(), original);
    let saved: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    assert_eq!(saved[0]["name"], "new");
    assert_eq!(saved[0]["extra"], 42);
    assert_eq!(saved[0]["tabs"][0]["futureTab"], true);
}

#[test]
fn recent_items_save_only_notifies_for_changed_preferences() {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("recent-changes-{}.json", std::process::id()));
    let store = SettingsStore::new(&Settings::default(), path.clone());
    let mut window = store.snapshot();
    let (tx, rx) = std::sync::mpsc::channel();
    store.on_change(move |change| tx.send(change.keys).unwrap());

    assert!(store.note_recent_file(Path::new(r"D:\First.txt")));
    store.save_merged(&mut window, &[]).unwrap();
    let visits_only = rx.try_iter().collect::<Vec<_>>();

    assert!(store.note_recent_file(Path::new(r"D:\Second.txt")));
    window.set_string("Theme", "dark");
    store.save_merged(&mut window, &[]).unwrap();
    store.close().unwrap();
    fs::remove_file(path).unwrap();

    assert!(visits_only.is_empty(), "{visits_only:?}");
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), [["Theme"]]);
}

#[test]
fn recent_items_merge_hide_clear_migrate_and_save_across_windows() {
    use oriel_core::settings::{RecentItem, RECENT_ITEMS};
    let mut settings = Settings::default();
    settings.set_json("RecentFoldersJson", json!([r"D:\One", r"D:\Two"]));
    let file = Path::new(r"D:\Example.zip");
    let external = |time| RecentItem {
        path: file.to_owned(),
        time,
        is_dir: false,
    };
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("recent-items-{}.json", std::process::id()));
    let store = SettingsStore::new(&settings, path.clone());
    let mut first = store.snapshot();
    let mut second = store.snapshot();
    let merged = |items| store.recent_items().merged(items);
    let old = merged(vec![]);
    assert_eq!(
        old.iter().map(|i| i.path.clone()).collect::<Vec<_>>(),
        store.recent_folders()
    );
    assert!(old.iter().all(|i| i.time == 0 && i.is_dir));
    assert!(store.note_recent_file(file));
    assert_eq!(store.recent_folders_generation(), 0);
    assert_eq!(store.recent_folders().len(), 2);
    let time = merged(vec![])[0].time;
    assert!(time > 0);
    let mut same = external(time + 1);
    same.path = r"d:/EXAMPLE.zip".into();
    assert_eq!(
        merged(vec![same.clone(), external(1)]),
        [same, old[0].clone(), old[1].clone()]
    );
    store.save_merged(&mut first, &[]).unwrap();
    second.set_json(RECENT_ITEMS, first.json(RECENT_ITEMS).unwrap().clone());
    store.remove_recent_item(Path::new(r"d:\EXAMPLE.zip"));
    assert_eq!(merged(vec![external(time)]), old);
    store.save_merged(&mut first, &[]).unwrap();
    store.save_merged(&mut second, &[]).unwrap();
    let reload = || SettingsStore::new(&Settings::load(&path).unwrap().0, path.clone());
    let saved = reload().recent_items();
    assert_eq!(saved.merged(vec![external(time)]), old);
    assert_eq!(saved.merged(vec![external(time + 10000)]).len(), 3);
    store.note_recent_file(file);
    assert_eq!(merged(vec![])[0].path, file);
    store.clear_recent_items();
    store.save_merged(&mut first, &[]).unwrap();
    store.save_merged(&mut second, &[]).unwrap();
    let after = reload();
    assert!(after.recent_folders().is_empty());
    let cleared = after.snapshot().json(RECENT_ITEMS).unwrap()["cleared"]
        .as_u64()
        .unwrap();
    assert!(cleared >= time);
    assert!(after
        .recent_items()
        .merged(vec![external(cleared)])
        .is_empty());
    assert_eq!(
        after
            .recent_items()
            .merged(vec![external(cleared + 1)])
            .len(),
        1
    );
    let many = (1..=40)
        .map(|n| RecentItem {
            path: format!(r"D:\{n}").into(),
            time: cleared + n,
            is_dir: n % 2 == 0,
        })
        .collect();
    let top = after.recent_items().merged(many);
    assert_eq!(top.len(), 20);
    assert_eq!(top[0].time, cleared + 40);
    assert_eq!(top[19].time, cleared + 21);
    fs::remove_file(path).unwrap();
}

#[test]
fn recent_items_invalid_data_is_local_and_history_is_bounded() {
    use oriel_core::settings::RECENT_ITEMS;
    let mut settings = Settings::default();
    settings.set_json("RecentFoldersJson", json!([r"D:\Legacy"]));
    for value in [
        json!("bad"),
        json!({"items":[{}],"hidden":[],"cleared":0}),
        json!(null),
    ] {
        settings.set_json(RECENT_ITEMS, value);
        let store = SettingsStore::new(&settings, PathBuf::new());
        assert!(store.recent_items().merged(vec![]).is_empty());
        assert_eq!(store.recent_folders().len(), 1);
    }
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("recent-limit-{}.json", std::process::id()));
    let store = SettingsStore::new(&settings, path.clone());
    for n in 0..205 {
        store.remove_recent_item(Path::new(&format!(r"D:\{n}.txt")));
        store.note_recent_file(Path::new(&format!(r"D:\other{n}.txt")));
    }
    store.save_merged(&mut settings, &[]).unwrap();
    let data = settings.json(RECENT_ITEMS).unwrap();
    assert_eq!(data["items"].as_array().unwrap().len(), 20);
    assert_eq!(data["hidden"].as_array().unwrap().len(), 200);
    assert_eq!(data["hidden"][199]["path"], r"D:\5.txt");
    fs::remove_file(path).unwrap();
}

#[test]
fn recent_items_filter_staged_files_and_ignore_virtual_locations() {
    use oriel_core::{
        identity::{DEV, DEV_SCRATCH, RELEASE},
        paths::AppPaths,
    };
    let store = SettingsStore::new(&Settings::default(), PathBuf::new());
    let local = AppPaths::new().unwrap();
    for id in [DEV, RELEASE] {
        for root in [
            local.data.parent().unwrap().join(id.data_dir_name),
            Path::new(DEV_SCRATCH).join(id.data_dir_name),
            Path::new(r"D:\temp").join(id.archive_open_dir),
            Path::new(r"D:\temp").join(id.archive_preview_dir),
            Path::new(r"D:\temp").join(format!("{}deadbeef", id.archive_staging_prefix)),
        ] {
            let path = root.join("item.zip");
            assert!(!store.note_recent_file(&path));
            assert!(!store.recent_items().accepts_link(&path, 1));
        }
    }
    for path in [
        r"archive://D:\outer.zip/sample.txt",
        "ftp://host/path",
        "sftp://host/path",
        "::home::",
    ] {
        assert!(!store.note_recent_file(Path::new(path)));
    }
    assert!(store.note_recent_file(Path::new(r"D:\sample.zip")));
    assert!(store.recent_folders().is_empty());
}

#[test]
fn recent_items_keep_folder_order_notifications_and_limit_independent() {
    let mut settings = Settings::default();
    settings.set_json(
        "RecentFoldersJson",
        json!([
            "::home::",
            "ftp://host/",
            "sftp://host/",
            r"archive://D:\a.zip/sub",
            r"\\server",
            r"\\wsl$",
            "labels://Red",
            "devfake://one",
            r"D:\folder",
            r"\\server\share\folder"
        ]),
    );
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("recent-compat-{}.json", std::process::id()));
    let store = SettingsStore::new(&settings, path.clone());
    assert_eq!(
        store.recent_folders(),
        [
            PathBuf::from(r"D:\folder"),
            PathBuf::from(r"\\server\share\folder")
        ]
    );
    let changes = store.subscribe_recent_folders();
    store.note_recent_file(Path::new(r"D:\example.txt"));
    assert!(store.note_recent_folder(Path::new(r"D:\folder")).is_none());
    assert!(changes.try_recv().is_err());
    assert!(store.recent_items().local()[0].is_dir);
    std::thread::scope(|scope| {
        for window in 0..2 {
            let store = store.clone();
            scope.spawn(move || {
                for n in 0..12 {
                    store.note_recent_folder(Path::new(&format!(r"D:\{window}\{n}")));
                    store.note_recent_file(Path::new(&format!(r"D:\{window}\{n}.txt")));
                }
            });
        }
    });
    assert!(changes.try_recv().is_ok());
    assert_eq!(store.recent_folders_generation(), 24);
    assert_eq!(store.recent_items().local().len(), 20);
    let folders = store.recent_folders();
    assert_eq!(folders.len(), 20);
    assert!(folders.iter().all(|p| p.extension().is_none()));
    store.save_merged(&mut settings, &[]).unwrap();
    assert_eq!(settings.json("RecentFoldersJson"), Some(&json!(folders)));
    fs::remove_file(path).unwrap();
}
