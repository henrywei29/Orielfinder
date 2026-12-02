use super::*;
use crate::window::registry::{CloseToTray, Kind, Registry, ToolKind};
use oriel_core::session::{TabKind, TabRecord};
use oriel_core::settings::{Settings, SettingsStore};
use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};

fn home(name: &str) -> TabRecord {
    TabRecord {
        id: name.into(),
        header: name.into(),
        path: None,
        view: TabKind::Home.default_view(),
        icon_size: 48,
        kind: TabKind::Home,
    }
}

#[test]
fn only_the_session_owner_can_replace_saved_window_settings() {
    static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "window-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    let previous_placement = Placement {
        x: 100.0,
        y: 120.0,
        width: 1120.0,
        height: 740.0,
        maximized: false,
    };
    let primary_placement = Placement {
        x: 200.0,
        maximized: true,
        ..previous_placement
    };
    let previous = Session {
        tabs: vec![home("previous")],
        active: 0,
    };
    let mut initial = Settings::default();
    previous.write(&mut initial);
    initial.set_placement(previous_placement);
    initial.set_string("lastFolder", r"D:\Previous");
    initial.set_string("RightPanePath", r"D:\PreviousRight");
    let store = SettingsStore::new(&initial, dir.join("settings.json"));
    let mut primary = store.snapshot();
    let mut secondary = store.snapshot();
    let mut tool = store.snapshot();
    let mut successor = store.snapshot();
    let mut registry = Registry::<()>::default();
    registry.register(1, 10, 1, true, Kind::Main);
    registry.register(2, 20, 2, false, Kind::Main);
    registry.register(3, 30, 3, false, Kind::Tool(ToolKind::ActionLog));
    assert_eq!(registry.begin_close(1, true, true), CloseToTray::Close);
    store.refresh_merge_keys(&mut primary, SESSION_KEYS);
    Session {
        tabs: vec![home("one"), home("two")],
        active: 1,
    }
    .write(&mut primary);
    primary.set_string(KEY_SHELF_ITEMS_JSON, r#"["owner"]"#);
    primary.set_placement(primary_placement);
    primary.set_string("lastFolder", r"D:\Primary");
    primary.set_string("RightPanePath", r"D:\PrimaryRight");
    store
        .publish_merged(
            &mut primary,
            save_skip(registry.session_owner() == Some(1), true),
        )
        .unwrap();
    store.flush_current().unwrap();
    for (no, snapshot) in [(2, &mut secondary), (3, &mut tool)] {
        let skips = save_skip(registry.session_owner() == Some(no), true);
        assert!(skips.contains(&RECENT_FOLDERS));
        assert!(skips.contains(&KEY_SHELF_ITEMS_JSON));
        snapshot.set_string(KEY_SHELF_ITEMS_JSON, r#"["secondary"]"#);
        Session {
            tabs: vec![home("foreign")],
            active: 0,
        }
        .write(snapshot);
        snapshot.set_placement(previous_placement);
        snapshot.set_string("lastFolder", r"D:\Foreign");
        snapshot.set_string("RightPanePath", r"D:\ForeignRight");
        store.save_merged(snapshot, skips).unwrap();
    }
    let (saved, _) = Settings::load(store.path()).unwrap();
    assert_eq!(saved.shelf_items_json(), r#"["owner"]"#);
    assert_eq!(saved.json(TABS), primary.json(TABS));
    assert_eq!(saved.number_value(ACTIVE), Some(1.0));
    assert_eq!(saved.placement(), Some(primary_placement));
    assert_eq!(saved.string_value("lastFolder"), Some(r"D:\Primary"));
    assert_eq!(
        saved.string_value("RightPanePath"),
        Some(r"D:\PrimaryRight")
    );

    // The former secondary saves after taking ownership. Its placement matches
    // the opening snapshot, but is newer than the primary's final save.
    assert_eq!(registry.close(1), Some(2));
    assert_eq!(registry.begin_close(2, true, true), CloseToTray::Hide);
    store.refresh_merge_keys(&mut successor, SESSION_KEYS);
    let replacement = Session {
        tabs: vec![home("next"), home("another"), home("third")],
        active: 0,
    };
    replacement.write(&mut successor);
    successor.set_string(KEY_SHELF_ITEMS_JSON, "[]");
    successor.set_placement(previous_placement);
    successor.set_string("lastFolder", r"D:\Previous");
    successor.set_string("RightPanePath", r"D:\PreviousRight");
    store
        .publish_merged(
            &mut successor,
            save_skip(registry.session_owner() == Some(2), true),
        )
        .unwrap();
    store.flush_current().unwrap();
    let (saved, _) = Settings::load(store.path()).unwrap();
    assert_eq!(saved.shelf_items_json(), "[]");
    assert_eq!(saved.json(TABS), successor.json(TABS));
    assert_eq!(saved.number_value(ACTIVE), Some(0.0));
    assert_eq!(saved.placement(), Some(previous_placement));
    assert_eq!(saved.string_value("lastFolder"), Some(r"D:\Previous"));
    assert_eq!(
        saved.string_value("RightPanePath"),
        Some(r"D:\PreviousRight")
    );
}
