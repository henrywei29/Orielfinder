use super::*;
use oriel_core::settings::KEY_SEARCH_FILTERS_JSON;

fn store_with(filters: &str, path: PathBuf) -> SettingsStore {
    let mut settings = Settings::default();
    settings.set_string(KEY_SEARCH_WINDOW_COMMANDS_JSON, "[]");
    settings.set_string(KEY_SEARCH_FILTERS_JSON, filters);
    SettingsStore::new(&settings, path)
}

fn some_files() -> Arc<IndexSnapshot> {
    let names = ["Display.pdf", "Display.txt", "content.txt"];
    snapshot_of(r"D:\work", &names.map(file), 1)
}

fn open(filters: &str, path: PathBuf) -> (Harness, SettingsStore) {
    let store = store_with(filters, path);
    let harness = opened_with(store.clone(), fast_lists(&["Display app"]), some_files());
    (harness, store)
}

#[test]
fn plain_conditions_find_only_files_and_highlight_the_expanded_name() {
    let (mut h, _) = open(r#"[["qz","Display"]]"#, PathBuf::new());
    let all = everything_for(&mut h, "Display");
    assert!(names(&all).contains(&"Display app"));
    assert!(names(&all).contains(&"Display"));
    let files = everything_for(&mut h, "qz:");
    assert_eq!(names(&files), ["Display.pdf", "Display.txt"]);
    for row in &files.rows {
        assert_eq!(utf16_substrings(&row.name, &row.matched_utf16), ["Display"]);
    }
}

#[test]
fn a_content_condition_never_lists_indexed_files() {
    let filters = r#"[["body","content:Display"],["empty","content:"]]"#;
    let (mut h, _) = open(filters, PathBuf::new());
    for text in ["body:", "empty:"] {
        assert!(everything_for(&mut h, text).rows.is_empty());
    }
}

#[test]
fn a_change_while_open_answers_the_current_text_again() {
    let dir = TestDir::new("imp019-filters", "search-window");
    let (mut h, store) = open(r#"[["show","ext:pdf"]]"#, dir.path().join("settings.json"));
    let before = everything_for(&mut h, "show:Display");
    assert_eq!(names(&before), ["Display.pdf"]);
    store
        .set(KEY_SEARCH_FILTERS_JSON, r#"[["show","ext:txt"]]"#.into())
        .unwrap();
    h.engine.settings_changed();
    let after = h.wait_for_everything();
    assert_eq!(after.generation, before.generation);
    assert_eq!(names(&after), ["Display.txt"]);
}

/// While other results are still to come, the first row usually stays where it is.
#[test]
fn a_first_row_that_no_longer_matches_is_gone_after_a_change() {
    let dir = TestDir::new("imp019-filters-first", "search-window");
    let path = dir.path().join("settings.json");
    let store = store_with(r#"[["show","ext:pdf"]]"#, path);
    let (lists, source) = slow_lists();
    let config = EngineConfig {
        system_source: Some(source),
        ..ready_config(some_files())
    };
    let mut h = Harness::new(store.clone(), config);
    h.engine.opened(Instant::now()).unwrap();
    h.engine.search("show:Display", Instant::now());
    h.run_until_idle();
    assert_eq!(names(&h.engine.take().unwrap()), ["Display.pdf"]);

    store
        .set(KEY_SEARCH_FILTERS_JSON, r#"[["show","ext:txt"]]"#.into())
        .unwrap();
    h.engine.settings_changed();
    h.run_until_idle();
    let changed = h.engine.take().unwrap();
    assert!(!changed.complete);
    assert_eq!(names(&changed), ["Display.txt"]);
    lists.programs.send(programs(&[])).unwrap();
    lists.settings.send(Vec::new()).unwrap();
    h.wait_for_everything();
}

#[test]
fn an_unchanged_table_does_not_publish_again() {
    let (mut h, _) = open(r#"[["show","ext:pdf"]]"#, PathBuf::new());
    let _ = everything_for(&mut h, "show:Display");
    h.engine.settings_changed();
    h.run_until_idle();
    assert!(h.engine.take().is_none());
}
