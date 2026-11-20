use super::*;
use oriel_core::session::{TabKind, TabRecord};
use oriel_core::settings::{Settings, SettingsStore};
use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn secondary_and_tool_merges_cannot_overwrite_the_primary_session() {
    let initial = Settings::default();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../build/m59a/tests")
        .join(format!(
            "window-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    fs::create_dir_all(&dir).unwrap();
    let store = SettingsStore::new(&initial, dir.join("settings.json"));
    let mut primary = store.snapshot();
    let mut secondary = store.snapshot();
    let mut tool = store.snapshot();
    let home = |name: &str| TabRecord {
        id: name.into(),
        header: name.into(),
        path: None,
        view: TabKind::Home.default_view(),
        icon_size: 48,
        kind: TabKind::Home,
    };
    Session {
        tabs: vec![home("one"), home("two")],
        active: 1,
    }
    .write(&mut primary);
    store
        .save_merged(&mut primary, save_skip(true, false, true))
        .unwrap();
    for (is_tool, snapshot) in [(false, &mut secondary), (true, &mut tool)] {
        let skips = save_skip(false, is_tool, false);
        assert!(skips.contains(&RECENT_FOLDERS));
        Session {
            tabs: vec![home("foreign")],
            active: 0,
        }
        .write(snapshot);
        store.save_merged(snapshot, skips).unwrap();
    }
    let (saved, _) = Settings::load(store.path()).unwrap();
    assert_eq!(saved.json(TABS), primary.json(TABS));
    assert_eq!(saved.number_value(ACTIVE), Some(1.0));
}
