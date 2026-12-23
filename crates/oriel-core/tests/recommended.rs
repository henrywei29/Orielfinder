use oriel_core::{
    config_backup,
    identity::{DEV, RELEASE},
    settings::{Settings, SettingsStore},
};
use std::{fs, path::Path};

const KEYS: [&str; 7] = [
    "DefaultPreviewEnabled",
    "ShelfEnabled",
    "ExplorerTakeover",
    "MinimizeToTray",
    "EnableQuickLook",
    "PersistentIndexEnabled",
    "FolderTagsEnabled",
];

fn fixture(name: &str) -> std::path::PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "imp009-{}-{name}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    dir.join("settings.json")
}

fn startup(path: &Path) -> (Settings, Option<String>) {
    Settings::from_load_result(Settings::load_for_app(path))
}

#[test]
fn new_user_starts_off_and_retains_first_save_and_imported_values() {
    let path = fixture("new");
    let (settings, warning) = startup(&path);
    assert!(warning.is_none() && !path.exists());
    let old = Settings::load(&path).unwrap().0;
    assert_eq!(old.get_bool("DefaultPreviewEnabled"), Some(true));
    assert_eq!(
        settings.get("MultiPaneLayoutMode"),
        old.get("MultiPaneLayoutMode")
    );
    for key in KEYS {
        assert_eq!(settings.bool_value(key), Some(false), "{key}");
    }
    for identity in [DEV, RELEASE] {
        assert!(!settings
            .bool_value("MinimizeToTray")
            .unwrap_or(identity.closes_to_tray));
        assert_eq!(
            old.bool_value("MinimizeToTray")
                .unwrap_or(identity.closes_to_tray),
            identity.closes_to_tray
        );
    }
    let store = SettingsStore::new(&settings, path.clone());
    assert!(!store.minimize_to_tray());
    store.close().unwrap();
    let (saved, warning) = startup(&path);
    assert!(warning.is_none());
    for key in KEYS {
        assert_eq!(saved.bool_value(key), Some(false), "{key}");
    }
    let doc = config_backup::export_document(&old, &[]);
    let plan = config_backup::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let store = SettingsStore::new(&saved, path.clone());
    store.import_batch(&plan.prefs, &plan.workspaces).unwrap();
    store.close().unwrap();
    let (imported, _) = startup(&path);
    for key in KEYS {
        let expected = if plan.prefs.iter().any(|(k, _)| k == key) {
            &old
        } else {
            &saved
        };
        assert_eq!(imported.get(key), expected.get(key), "{key}");
    }
    assert_eq!(imported.get_bool("ShelfEnabled"), Some(true));
}

#[test]
fn recommended_changes_reach_two_existing_window_snapshots() {
    let path = fixture("sync");
    let store = SettingsStore::new(&startup(&path).0, path);
    let mut windows = [store.snapshot(), store.snapshot()];
    for on in [true, false] {
        for key in KEYS {
            let change = store.set(key, on.into()).unwrap().unwrap();
            for window in &mut windows {
                assert_eq!(window.get_bool(key), Some(!on));
                store.apply_change(window, &change);
                assert_eq!(window.get_bool(key), Some(on));
            }
        }
    }
    store.close().unwrap();
}

#[test]
fn existing_recovered_and_unreadable_settings_keep_previous_values() {
    for (name, input) in [
        ("empty", "{}"),
        (
            "partial",
            r#"{"ShelfEnabled":false,"FolderTagsEnabled":true}"#,
        ),
        (
            "old",
            r#"{"version":0,"MinimizeToTray":true,"ExplorerTakeover":true}"#,
        ),
        (
            "corrupt",
            r#"{"version":1,"DefaultPreviewEnabled":true,"bad":"#,
        ),
        ("unreadable", ""),
        ("replacing", ""),
    ] {
        let setup = |path: &Path| match name {
            "unreadable" => fs::create_dir(path).unwrap(),
            "replacing" => fs::write(path.with_extension("json.tmp"), "{}").unwrap(),
            _ => fs::write(path, input).unwrap(),
        };
        let path = fixture(name);
        let reference = fixture(name);
        setup(&path);
        setup(&reference);
        let (expected, warning) = Settings::from_load_result(Settings::load(&reference));
        let (actual, result) = startup(&path);
        assert_eq!(result.is_some(), warning.is_some(), "{name}");
        assert_eq!(actual.can_save(), expected.can_save(), "{name}");
        for key in KEYS {
            assert_eq!(actual.get(key), expected.get(key), "{name} {key}");
            assert_eq!(actual.json(key), expected.json(key), "{name} {key}");
        }
    }
}
