//! The user's own commands in the results. Nothing here can start a program.

use super::*;
use crate::window::{
    search_window::{engine::ProgramFinder, rows::CommandTarget},
    split::profile,
};
use std::collections::HashMap;

type FakePrograms = Arc<Mutex<HashMap<&'static str, &'static str>>>;

fn store_with(dir: &Path, commands: &str) -> SettingsStore {
    let (_, store) = make_store(dir);
    let key = KEY_SEARCH_WINDOW_COMMANDS_JSON;
    store.set(key, commands.into()).unwrap();
    store
}

/// No program is found, and no folder is open in a main window.
fn config_with(files: &[SyntheticRow]) -> EngineConfig {
    EngineConfig {
        system_source: Some(fast_lists(&["Ping Report"])),
        ..ready_config(snapshot_of(r"D:\Docs", files, 1))
    }
}

fn finds(programs: &FakePrograms) -> ProgramFinder {
    let programs = programs.clone();
    Arc::new(move |name| programs.lock().unwrap().get(name).map(PathBuf::from))
}

fn opened(store: &SettingsStore, config: EngineConfig) -> Harness {
    let mut h = Harness::new(store.clone(), config);
    h.engine.opened(Instant::now()).unwrap();
    h
}

/// Until the worker knows which file each command starts.
fn wait_for_programs(h: &mut Harness) {
    h.step();
    while h.worker.is_finding_programs() {
        h.wake_rx.recv_timeout(TIMEOUT).unwrap();
        h.step();
    }
}

fn command_in(results: &Results) -> Option<&CommandTarget> {
    match &results.rows.first()?.target {
        Target::Command(command) => Some(command),
        _ => None,
    }
}

#[test]
fn a_command_comes_before_everything_else() {
    let dir = TestDir::new("imp019-command-first", "search-window");
    let store = store_with(dir.path(), r#"[["ping","ping.exe {query}"]]"#);
    let own_search = r#"["ping https://example.com/?q={query}"]"#;
    store
        .set(KEY_SEARCH_WINDOW_WEB_JSON, own_search.into())
        .unwrap();
    let mut h = opened(&store, config_with(&[file("ping report.txt")]));
    let results = everything_for(&mut h, "ping report");
    assert_eq!(
        names(&results),
        [
            "ping.exe report",
            "Search example.com for “report”",
            "Ping Report",
            "ping report.txt"
        ]
    );
    assert!(command_in(&results).is_some());
}

#[test]
fn a_command_is_there_before_the_lists_have_arrived() {
    let dir = TestDir::new("imp019-command-at-once", "search-window");
    let store = store_with(dir.path(), r#"[["tool","tool.exe"]]"#);
    let (lists, source) = slow_lists();
    let config = EngineConfig {
        system_source: Some(source),
        ..config_with(&[file("tool.txt")])
    };
    let mut h = opened(&store, config);
    h.engine.search("tool", Instant::now());
    h.step();
    let at_once = h.engine.take().unwrap();
    assert_eq!(names(&at_once)[0], "tool.exe");
    assert!(at_once.first_is_settled && !at_once.complete);

    lists.programs.send(programs(&["Tool"])).unwrap();
    lists.settings.send(Vec::new()).unwrap();
    let everything = h.wait_for_everything();
    assert_eq!(names(&everything), ["tool.exe", "Tool", "tool.txt"]);
}

#[test]
fn a_part_of_a_keyword_is_a_search_like_any_other() {
    let dir = TestDir::new("imp019-command-keyword", "search-window");
    let store = store_with(dir.path(), r#"[["tool","tool.exe"]]"#);
    let mut h = opened(&store, config_with(&[file("tool tutorial.txt")]));
    for text in ["too", "tool t", "tool tutorial"] {
        let results = everything_for(&mut h, text);
        assert_eq!(names(&results), ["tool tutorial.txt"], "{text}");
    }
}

#[test]
fn the_program_of_a_command_is_found_while_its_row_is_there() {
    let dir = TestDir::new("imp019-command-program", "search-window");
    let store = store_with(dir.path(), r#"[["tool","tool.exe"]]"#);
    let (found, finder) = mpsc::channel::<Option<PathBuf>>();
    let finder = Mutex::new(finder);
    let searches = Arc::new(AtomicUsize::new(0));
    let count = searches.clone();
    let config = EngineConfig {
        program_finder: Arc::new(move |name| {
            assert_eq!(name, "tool.exe");
            count.fetch_add(1, Ordering::Relaxed);
            finder.lock().unwrap().recv_timeout(TIMEOUT).unwrap()
        }),
        ..config_with(&[])
    };
    let mut h = opened(&store, config);
    let before = everything_for(&mut h, "tool");
    assert_eq!(command_in(&before).unwrap().file, None);

    // Nobody looks a second time while the first search still goes on.
    h.engine.closed();
    h.engine.opened(Instant::now()).unwrap();
    let before = everything_for(&mut h, "tool");
    let path = PathBuf::from(r"D:\Tools\tool.exe");
    found.send(Some(path.clone())).unwrap();
    wait_for_programs(&mut h);
    let after = h.engine.take().unwrap();
    assert_eq!(after.generation, before.generation);
    assert_eq!(first_row(&after), first_row(&before));
    let file = command_in(&after).unwrap().file.as_ref().unwrap();
    assert_eq!((&file.path, file.is_dir), (&path, false));
    assert_eq!(searches.load(Ordering::Relaxed), 1);
}

/// The menu has to know which program an action starts.
#[test]
fn the_programs_of_the_actions_are_found_too() {
    let dir = TestDir::new("imp019-action-programs", "search-window");
    let store = store_with(dir.path(), r#"[["one","one.exe"]]"#);
    let actions = r#"[["Two","two {path}"],["Gone","gone.exe"]]"#;
    store
        .set(KEY_SEARCH_WINDOW_ACTIONS_JSON, actions.into())
        .unwrap();
    let programs = FakePrograms::default();
    programs
        .lock()
        .unwrap()
        .extend([("one.exe", r"D:\one.exe"), ("two", r"D:\two.cmd")]);
    // A file dialog takes no commands, but the menu is the same.
    for (wanted, command) in [
        (Wanted::Everything, Some(r"D:\one.exe")),
        (Wanted::Files, None),
    ] {
        let config = EngineConfig {
            program_finder: finds(&programs),
            ..config_with(&[])
        };
        let mut h = Harness::new(store.clone(), config);
        assert!(h.engine.program_files().is_empty());
        h.engine.opened_for(wanted, Instant::now()).unwrap();
        wait_for_programs(&mut h);
        let files = h.engine.program_files();
        let found = |name: &str| {
            let file = files.get(name)?.as_ref()?;
            file.path.to_str()
        };
        assert_eq!(found("one.exe"), command);
        assert_eq!(found("two"), Some(r"D:\two.cmd"));
        assert_eq!(files.get("gone.exe"), Some(&None));
    }
}

#[test]
fn a_program_that_was_installed_is_found_when_the_window_opens_again() {
    let dir = TestDir::new("imp019-command-installed", "search-window");
    let store = store_with(dir.path(), r#"[["tool","tool.exe"]]"#);
    let programs = FakePrograms::default();
    let config = EngineConfig {
        program_finder: finds(&programs),
        ..config_with(&[])
    };
    let mut h = Harness::new(store, config);
    let mut file_after_opening = || {
        h.engine.opened(Instant::now()).unwrap();
        wait_for_programs(&mut h);
        command_in(&everything_for(&mut h, "tool"))
            .unwrap()
            .file
            .clone()
    };
    assert_eq!(file_after_opening(), None);
    let installed = r"D:\Tools\tool.exe";
    programs.lock().unwrap().insert("tool.exe", installed);
    assert_eq!(file_after_opening().unwrap().path, Path::new(installed));
}

#[test]
fn a_batch_file_takes_no_dangerous_text() {
    let dir = TestDir::new("imp019-command-batch", "search-window");
    let store = store_with(dir.path(), r#"[["run","tool {query}"]]"#);
    let programs = FakePrograms::default();
    programs
        .lock()
        .unwrap()
        .insert("tool", r"D:\Tools\tool.cmd");
    let config = EngineConfig {
        program_finder: finds(&programs),
        ..config_with(&[])
    };
    let mut h = opened(&store, config);
    wait_for_programs(&mut h);
    assert!(everything_for(&mut h, "run a & calc").rows.is_empty());
    assert!(command_in(&everything_for(&mut h, "run a b")).is_some());
}

#[test]
fn a_command_gets_the_folder_that_is_open() {
    let dir = TestDir::new("imp019-command-folder", "search-window");
    let store = store_with(dir.path(), r#"[["here","tool.exe {folder}"]]"#);
    let open_folder = Arc::new(Mutex::new(None));
    let source = open_folder.clone();
    let config = EngineConfig {
        open_folder: Arc::new(move || source.lock().unwrap().clone()),
        ..config_with(&[])
    };
    let mut h = opened(&store, config);
    let mut shown = || {
        let results = everything_for(&mut h, "here");
        let command = &command_in(&results).unwrap().command;
        (results.rows[0].name.clone(), command.folder.clone())
    };
    let home = profile().unwrap();
    let expected = format!("tool.exe {}", home.display());
    assert_eq!(shown(), (expected, home));

    let folder = PathBuf::from(r"D:\My Work");
    *open_folder.lock().unwrap() = Some(folder.clone());
    assert_eq!(shown(), (r#"tool.exe "D:\My Work""#.to_owned(), folder));
}

#[test]
fn the_user_decides_which_commands_there_are() {
    let dir = TestDir::new("imp019-command-settings", "search-window");
    let store = store_with(dir.path(), "");
    let mut h = Harness::new(store.clone(), config_with(&[]));
    let mut is_command = |text: &str, wanted: Wanted| {
        h.engine.closed();
        h.engine.opened_for(wanted, Instant::now()).unwrap();
        command_in(&everything_for(&mut h, text)).is_some()
    };
    for keyword in ["cmd", "psh", "hosts", "shutdown", "reboot"] {
        assert!(is_command(keyword, Wanted::Everything), "{keyword}");
        assert!(!is_command(keyword, Wanted::Files), "{keyword}");
    }
    let own = r#"[["tool","tool.exe"]]"#;
    store
        .set(KEY_SEARCH_WINDOW_COMMANDS_JSON, own.into())
        .unwrap();
    assert!(is_command("tool", Wanted::Everything));
    assert!(!is_command("cmd", Wanted::Everything));
}

#[test]
fn what_the_user_runs_is_not_in_the_performance_records() {
    let dir = TestDir::new("imp019-command-privacy", "search-window");
    let store = store_with(dir.path(), r#"[["secret","vault.exe {query}"]]"#);
    let perf = PerfLog::default();
    let config = EngineConfig {
        perf_sink: perf.sink(),
        ..config_with(&[])
    };
    let mut h = opened(&store, config);
    let results = everything_for(&mut h, "secret diary");
    assert_eq!(names(&results), ["vault.exe diary"]);
    let events = perf.all();
    assert!(!events.is_empty());
    let texts = events.iter().flat_map(|(_, fields)| fields);
    for text in texts.flat_map(|(name, value)| [name, value]) {
        for secret in ["secret", "vault", "diary"] {
            assert!(!text.contains(secret), "{text}");
        }
    }
}
