use oriel_core::settings::Settings;
use oriel_core::settings::{
    schema::{self, Kind},
    SettingsStore,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

fn fixture() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../build")
        .join(format!(
            "m91-settings-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir(&path).unwrap();
    path
}

#[test]
fn startup_path_write_is_verbatim_and_credential_refusal_keeps_the_previous_value() {
    let root = fixture();
    let store = SettingsStore::new(&Settings::default(), root.join("settings.json"));
    let (tx, rx) = std::sync::mpsc::channel();
    store.on_change(move |change| {
        let _ = tx.send(change);
    });
    let path = r"D:\a folder\ ";
    store.set("Tab1StartupPath", path.into()).unwrap();
    assert_eq!(rx.recv().unwrap().keys, ["Tab1StartupPath"]);
    assert!(store
        .set(
            "Tab1StartupPath",
            "sftp://test-user:test-pass@example.invalid/a".into()
        )
        .is_err());
    assert!(store
        .set(
            "Tab1StartupPath",
            "ftp://test-user@example.invalid/a".into()
        )
        .is_err());
    assert!(rx.try_recv().is_err());
    assert_eq!(
        store.snapshot().get_string("Tab1StartupPath").as_deref(),
        Some(path)
    );
    store.flush_current().unwrap();
    let (saved, _) = Settings::load(store.path()).unwrap();
    assert_eq!(saved.get_string("Tab1StartupPath").as_deref(), Some(path));
    store.close().unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn custom_accent_color_accepts_optional_hash_and_argb_only() {
    let spec = schema::find("CustomAccentColor").unwrap();
    for raw in ["#123aBC", "123aBC", "#80123aBC", "80123aBC", ""] {
        assert_eq!(spec.normalize(json!(raw)), json!(raw), "{raw}");
    }
    for raw in [
        "#",
        "12345",
        "#1234567",
        "123456789",
        "#12GG56",
        "##123456",
        " 123456",
        "１２３４５６",
    ] {
        assert_eq!(spec.normalize(json!(raw)), spec.default_value(), "{raw}");
    }
}

#[test]
fn m91_unrelated_notification_preserves_dirty_zoom_and_density_until_merge() {
    let root = fixture();
    let store = SettingsStore::new(&Settings::default(), root.join("settings.json"));
    let mut window = store.snapshot();
    window.set_number("iconFontScale", 4.0);
    window.set_string("density", "compact");
    let unrelated = store.set("SidebarShowHome", json!(false)).unwrap().unwrap();
    store.apply_change(&mut window, &unrelated);
    assert_eq!(window.number_value("iconFontScale"), Some(4.0));
    assert_eq!(window.string_value("density"), Some("compact"));
    store.save_merged(&mut window, &[]).unwrap();
    let (loaded, _) = Settings::load(store.path()).unwrap();
    assert_eq!(loaded.get_f64("iconFontScale"), Some(4.0));
    assert_eq!(loaded.get_string("density").as_deref(), Some("0"));
    store.close().unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn m91_memory_publication_remains_ordered_when_persistence_is_disabled() {
    let root = fixture();
    let (initial, _) = Settings::from_load_result(Err(std::io::ErrorKind::PermissionDenied.into()));
    let store = SettingsStore::new(&initial, root.join("settings.json"));
    let mut window = initial;
    for width in [250., 400.] {
        window.set_number("CustomSidebarWidth", width);
        store.publish_merged(&mut window, &[]).unwrap();
        assert_eq!(store.snapshot().get_f64("CustomSidebarWidth"), Some(width));
    }
    assert!(store.save_merged(&mut window, &[]).is_err());
    assert!(!store.path().exists());
    store.close().unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn corrupt_settings_salvage_only_complete_top_level_critical_values() {
    let root = fixture();
    let path = root.join("settings.json");
    let bad = br#"{"Theme":"dark","Language":"zh-Hans","OnboardingCompleted":true,"OnboardingDisabled":true,"other":{"Theme":"light"},"broken":"#;
    fs::write(&path, bad).unwrap();
    let (settings, warning) = Settings::load(&path).unwrap();
    assert!(warning.is_some());
    assert_eq!(settings.string_value("Theme"), Some("dark"));
    assert_eq!(settings.string_value("Language"), Some("zh-Hans"));
    assert_eq!(settings.bool_value("OnboardingCompleted"), Some(true));
    assert_eq!(settings.bool_value("OnboardingDisabled"), Some(true));
    assert!(settings.json("other").is_none());
    let backups: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|p| p.unwrap().path())
        .collect();
    assert_eq!(backups.len(), 1);
    assert_eq!(fs::read(&backups[0]).unwrap(), bad);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn corrupt_retention_keeps_three_own_backups_and_preserves_unrelated_files() {
    let root = fixture();
    let path = root.join("settings.json");
    fs::write(root.join("settings.json.corrupt-user-note"), b"keep").unwrap();
    for i in 0..5 {
        fs::write(&path, format!("invalid {i}")).unwrap();
        Settings::load(&path).unwrap();
    }
    let backups: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|s| {
            s.to_str()
                .unwrap()
                .strip_prefix("settings.json.corrupt-")
                .is_some_and(|v| v.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    assert_eq!(backups.len(), 3);
    assert_eq!(
        fs::read(root.join("settings.json.corrupt-user-note")).unwrap(),
        b"keep"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn every_schema_row_has_a_valid_default_and_rejects_wrong_types() {
    let mut keys = std::collections::HashSet::new();
    for spec in schema::SETTINGS {
        assert!(keys.insert(spec.key), "duplicate {}", spec.key);
        let default = spec.default_value();
        assert_eq!(
            spec.normalize(default.clone()),
            default,
            "{} default",
            spec.key
        );
        let wrong = match spec.kind {
            Kind::Bool => json!({}),
            _ => Value::Bool(false),
        };
        assert_eq!(spec.normalize(wrong), default, "{} wrong type", spec.key);
        assert_eq!(schema::find(spec.key).unwrap().key, spec.key);
        for alias in spec.legacy_keys {
            assert_eq!(schema::find(alias).unwrap().key, spec.key);
        }
        match spec.kind {
            Kind::Int { min, max, allowed } => {
                for raw in [min.saturating_sub(1), max.saturating_add(1)] {
                    let normalized = spec.normalize(json!(raw)).as_i64().unwrap();
                    assert!((min..=max).contains(&normalized), "{} range", spec.key);
                    assert!(
                        allowed.is_empty() || allowed.contains(&normalized),
                        "{} allowed",
                        spec.key
                    );
                }
            }
            Kind::F64 { min, max } => {
                for raw in [-1e100, 1e100] {
                    assert!(
                        (min..=max).contains(&spec.normalize(json!(raw)).as_f64().unwrap()),
                        "{} range",
                        spec.key
                    );
                }
            }
            Kind::Str { allowed } if !allowed.is_empty() => assert_eq!(
                spec.normalize(json!("__invalid__")),
                if spec.key == "Language" {
                    json!("en")
                } else {
                    default
                },
                "{} enum",
                spec.key
            ),
            Kind::Json { .. } => assert_eq!(
                spec.normalize(json!("{broken")),
                default,
                "{} json",
                spec.key
            ),
            _ => {}
        }
    }
    assert!(schema::find("EnableWasdNavigation").is_none());
    assert!(schema::find("placement").is_none());
    assert!(schema::find("TabsJson").is_none());
}

#[test]
fn later_notification_includes_earlier_edits_and_stale_delivery_does_not_revert_them() {
    let root = fixture();
    let initial = Settings::default();
    let store = SettingsStore::new(&initial, root.join("settings.json"));
    let first = store.set("SidebarShowHome", json!(false)).unwrap().unwrap();
    let second = store.set("ShelfEnabled", json!(false)).unwrap().unwrap();
    let mut other_window = initial;
    store.apply_change(&mut other_window, &second);
    store.apply_change(&mut other_window, &first);
    assert_eq!(other_window.bool_value("SidebarShowHome"), Some(false));
    assert_eq!(other_window.bool_value("ShelfEnabled"), Some(false));
    store.close().unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn normalizers_preserve_v2_types_and_support_legacy_values() {
    let normalize = |key, value| schema::find(key).unwrap().normalize(value);
    for (input, expected) in [
        ("compact", "0"),
        ("comfortable", "2"),
        ("spacious", "4"),
        ("NaN", "2"),
        ("-3", "0"),
        ("20", "12"),
    ] {
        assert_eq!(normalize("Density", json!(input)), json!(expected));
    }
    for (key, raw, expected) in [
        ("PreviewZoomModifier", -5, 0),
        ("PreviewZoomModifier", 9, 2),
        ("ZipLegacyCodePage", 437, 0),
        ("LastUsedFolderViewMode", 9, 0),
        ("UndoHistorySize", 13, 50),
    ] {
        assert_eq!(normalize(key, json!(raw)), json!(expected));
    }
    assert_eq!(normalize("IconFontScale", json!("9")), json!(5.0));
    assert_eq!(normalize("iconFontScale", json!(2.5)), json!(2.5));
    assert_eq!(normalize("iconFontScale", json!("2.375")), json!(2.375));
    assert_eq!(normalize("ProductIcon", json!("invalid")), json!("blue"));
    assert_eq!(normalize("FavoritesOrderJson", json!("[3]")), json!("[]"));
    assert_eq!(
        normalize("FavoritesOrderJson", json!(["D:/tree"])),
        json!("[\"D:/tree\"]")
    );
    assert_eq!(
        normalize("PreviewToolbarOrderJson", json!("[\"invalid\"]")),
        json!("[]")
    );
    assert_eq!(
        normalize(
            "PreviewLabelPresetsJson",
            json!("[{\"text\":\"\",\"color\":\"#000000\"}]")
        ),
        json!("[]")
    );
    assert_eq!(
        normalize("IndexRootsJson", json!(["D:/tree"])),
        json!(["D:/tree"])
    );
    assert_eq!(
        normalize("Tab1StartupPath", json!("sftp://user:password@host/")),
        json!("")
    );
}

#[test]
fn failed_persistence_warns_once_and_leaves_the_session_editable() {
    let root = fixture();
    let (initial, _) = Settings::from_load_result(Err(std::io::ErrorKind::PermissionDenied.into()));
    let store = SettingsStore::new(&initial, root.join("settings.json"));
    let (tx, rx) = std::sync::mpsc::channel();
    store.on_save_error(move |error| {
        tx.send(error).unwrap();
    });
    store.set("Theme", json!("dark")).unwrap();
    rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
    store.set("Theme", json!("light")).unwrap();
    assert_eq!(
        store.snapshot().get_string("Theme").as_deref(),
        Some("light")
    );
    assert!(store.flush_current().is_err());
    store.close().unwrap();
    assert!(rx.try_recv().is_err());
    assert!(!store.path().exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn one_write_path_suppresses_noops_broadcasts_monotonic_changes_and_keeps_unknown_keys() {
    let root = fixture();
    let mut initial = Settings::default();
    initial.set_json("futureUnknown", json!({"keep": 1}));
    let store = SettingsStore::new(&initial, root.join("settings.json"));
    let (tx, rx) = std::sync::mpsc::channel();
    store.on_change(move |change| {
        tx.send(change).unwrap();
    });
    assert!(store.set("SidebarShowHome", json!(true)).unwrap().is_none());
    assert!(store
        .set("SidebarShowHome", json!(false))
        .unwrap()
        .is_some());
    let first = rx.recv().unwrap();
    assert_eq!(first.keys, ["SidebarShowHome"]);
    assert!(store
        .set("SidebarShowHome", json!(false))
        .unwrap()
        .is_none());
    assert!(rx.try_recv().is_err());
    store.set("ShowHiddenFiles", json!(true)).unwrap();
    let second = rx.recv().unwrap();
    assert!(second.generation > first.generation);
    assert_eq!(second.keys, ["showHiddenFiles"]);
    let mut window = initial.clone();
    window.set_string("TabsJson", "private session");
    store.apply_change(&mut window, &first);
    store.apply_change(&mut window, &second);
    assert_eq!(window.bool_value("SidebarShowHome"), Some(false));
    assert_eq!(window.string_value("TabsJson"), Some("private session"));
    assert_eq!(window.json("futureUnknown"), initial.json("futureUnknown"));
    store.flush_current().unwrap();
    let (saved, _) = Settings::load(store.path()).unwrap();
    assert_eq!(saved.bool_value("showHiddenFiles"), Some(true));
    assert_eq!(saved.json("futureUnknown"), initial.json("futureUnknown"));
    store.close().unwrap();
    fs::remove_dir_all(root).unwrap();
}
