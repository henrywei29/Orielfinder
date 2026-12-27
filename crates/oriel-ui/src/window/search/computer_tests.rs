use super::{
    super::{
        computer::{IndexNotice, Sources, MOST_CONTENT_HITS_ON_A_DRIVE},
        scope::SearchScope,
    },
    Owner, Request, Snapshot,
};
use crate::{strings::ZH, window::index::StatusLine, workspace::PaneId};
use oriel_core::{
    settings::{
        decode_search_picks, Settings, SettingsStore, SEARCH_PICKS_JSON, SEARCH_WINDOW_PICKS_JSON,
    },
    test_root::TestDir,
};
use oriel_fs::{
    index::{IndexSnapshot, SyntheticRow},
    search::CORPUS_CAP,
    CancellationToken,
};
use oriel_search::SavedFilters;
use oriel_shell::wsearch::{ContentBackend, ContentHit, ContentSearchResult, FallbackReason};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const PANE: PaneId = PaneId(1);

fn row(parent: Option<usize>, name: &str, is_dir: bool) -> SyntheticRow {
    SyntheticRow {
        parent,
        name: name.to_owned(),
        is_dir,
        hidden: false,
        size: 64,
        modified_ticks: 100,
    }
}

fn file(parent: Option<usize>, name: &str) -> SyntheticRow {
    row(parent, name, false)
}

fn folder(parent: Option<usize>, name: &str) -> SyntheticRow {
    row(parent, name, true)
}

/// Only stops a test that hangs. A search through a million entries takes 5 s in a debug build,
/// and much longer while all the other tests run beside it.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

fn index_of(roots: &[(&str, &[SyntheticRow])]) -> Arc<IndexSnapshot> {
    let roots: Vec<_> = roots
        .iter()
        .map(|&(root, rows)| (Path::new(root), rows))
        .collect();
    Arc::new(IndexSnapshot::synthetic_for_test(&roots, 1))
}

fn status(state: &'static str, entries: usize) -> StatusLine {
    StatusLine { state, entries }
}

fn no_answer() -> ContentSearchResult {
    ContentSearchResult {
        hits: Vec::new(),
        backend: ContentBackend::WindowsSearch,
        reason: Some(FallbackReason::NotInScope),
    }
}

fn answer(files: &[&str]) -> ContentSearchResult {
    ContentSearchResult {
        hits: files
            .iter()
            .map(|path| ContentHit {
                path: path.into(),
                size: 12,
                modified_ticks: 100,
                attributes: 32,
            })
            .collect(),
        backend: ContentBackend::WindowsSearch,
        reason: None,
    }
}

/// The search of one page, with data of its own in place of the indexes of this computer.
struct Page {
    owner: Owner,
    sources: Sources,
    filters: Arc<SavedFilters>,
    run: u64,
    generation: u64,
    _dir: TestDir,
}

impl Page {
    fn without_index(name: &str, state: &'static str) -> Self {
        let dir = TestDir::new("imp019-computer", name);
        let store = SettingsStore::new(&Settings::default(), dir.path().join("settings.json"));
        Self {
            owner: Owner::default(),
            sources: Sources {
                store,
                full_snapshots: Arc::new(|_| None),
                index_status: Arc::new(move || status(state, 0)),
                content_on_drive: Arc::new(|_, _, _, _| no_answer()),
                index_check_interval: Duration::from_millis(20),
            },
            filters: Arc::default(),
            run: 1,
            generation: 0,
            _dir: dir,
        }
    }

    fn new(name: &str, index: Arc<IndexSnapshot>) -> Self {
        Self::with_indexes(name, vec![index])
    }

    fn with_indexes(name: &str, indexes: Vec<Arc<IndexSnapshot>>) -> Self {
        let mut page = Self::without_index(name, "ready");
        page.sources.full_snapshots = Arc::new(move |_| Some(indexes.clone()));
        page
    }

    fn store(&self) -> SettingsStore {
        self.sources.store.clone()
    }

    fn type_text(&mut self, text: &str) {
        self.generation += 1;
        let request = Request {
            pane: PANE,
            run: self.run,
            generation: self.generation,
            scope: SearchScope::Computer,
            archive_from_root: false,
            filters: self.filters.clone(),
            text: text.to_owned(),
            hidden: false,
            started: Instant::now(),
            cancel: CancellationToken::default(),
        };
        self.owner
            .submit_with(request, self.sources.clone(), Arc::default())
            .unwrap();
    }

    fn wait_for(&self, wanted: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let started = Instant::now();
        loop {
            if let Some(snapshot) = self.owner.take() {
                if snapshot.generation == self.generation && wanted(&snapshot) {
                    return snapshot;
                }
            }
            assert!(started.elapsed() < LONGEST_WAIT, "no answer");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn search(&mut self, text: &str) -> Snapshot {
        self.type_text(text);
        self.wait_for(|snapshot| snapshot.done)
    }
}

/// What the page shows of each result: its full path and the folder it is in.
fn shown(snapshot: &Snapshot) -> Vec<(&str, &str)> {
    let paths = snapshot
        .rows
        .paths
        .iter()
        .map(|path| path.to_str().unwrap());
    let mut shown: Vec<_> = paths
        .zip(snapshot.rows.locations.iter().map(|text| &**text))
        .collect();
    shown.sort_unstable();
    shown
}

#[test]
fn unc_paths_locations_and_last_pick_survive_a_computer_search() {
    let share = index_of(&[(
        r"\\localhost\D$\工作",
        &[file(None, "report a.txt"), file(None, "report b.txt")],
    )]);
    let mut page = Page::new("unc-paths", share);
    let chosen = r"\\localhost\D$\工作\report b.txt";
    page.store()
        .save_search_window_pick("REPORT", chosen)
        .unwrap();
    let found = page.search("report");
    assert_eq!(found.rows.paths[0], Path::new(chosen));
    assert_eq!(
        shown(&found),
        [
            (r"\\localhost\D$\工作\report a.txt", r"\\localhost\D$\工作"),
            (chosen, r"\\localhost\D$\工作"),
        ]
    );
}

#[test]
fn unc_content_reports_incomplete_without_querying_the_share() {
    let indexes = vec![
        index_of(&[(r"D:\", &[])]),
        index_of(&[(r"\\localhost\D$", &[])]),
    ];
    let mut page = Page::with_indexes("unc-content", indexes);
    page.sources.content_on_drive = Arc::new(|drive, _, _, _| {
        assert_eq!(drive, Path::new(r"D:\"));
        answer(&[r"D:\local.txt"])
    });
    let found = page.search("content:needle");
    assert!(found.done && found.is_incomplete);
    assert_eq!(shown(&found), [(r"D:\local.txt", r"D:\")]);
}

#[test]
fn results_have_full_paths_on_every_drive() {
    let mut page = Page::new(
        "paths",
        index_of(&[
            (
                r"C:\",
                &[
                    file(None, "target.cfg"),
                    folder(None, "Users"),
                    folder(Some(1), "Alice"),
                    file(Some(2), "target.txt"),
                    folder(None, "same"),
                    file(Some(4), "target c.txt"),
                ],
            ),
            (
                r"D:\",
                &[folder(None, "same"), file(Some(0), "target d.txt")],
            ),
            (r"E:\work\target", &[file(None, "target e.txt")]),
        ]),
    );
    assert_eq!(
        shown(&page.search("target")),
        [
            (r"C:\Users\Alice\target.txt", r"C:\Users\Alice"),
            (r"C:\same\target c.txt", r"C:\same"),
            (r"C:\target.cfg", r"C:\"),
            (r"D:\same\target d.txt", r"D:\same"),
            (r"E:\work\target", r"E:\work"),
            (r"E:\work\target\target e.txt", r"E:\work\target"),
        ]
    );
    assert_eq!(shown(&page.search("Users")), [(r"C:\Users", r"C:\")]);
}

/// Each index numbers its rows from zero, and both need the folder that the row is in.
#[test]
fn all_indexes_are_searched_as_if_they_were_one() {
    let main = index_of(&[(
        r"C:\",
        &[
            folder(None, "photos"),
            file(Some(0), "beach.jpg"),
            file(None, "beach plan.txt"),
        ],
    )]);
    let removable = index_of(&[(
        r"E:\backup",
        &[
            file(None, "other.txt"),
            folder(None, "old"),
            file(Some(1), "beach.jpg"),
        ],
    )]);
    let mut page = Page::with_indexes("several", vec![main, removable]);
    let beach = page.search("beach");
    assert_eq!(
        shown(&beach),
        [
            (r"C:\beach plan.txt", r"C:\"),
            (r"C:\photos\beach.jpg", r"C:\photos"),
            (r"E:\backup\old\beach.jpg", r"E:\backup\old"),
        ]
    );
    assert!(!beach.capped);
    // The drives only complete a path, so "E:" is not one of the results.
    assert_eq!(page.search("e").total, 4);
    assert_eq!(shown(&page.search("backup")), [(r"E:\backup", r"E:\")]);
}

#[test]
fn an_index_without_files_does_not_end_the_search() {
    let [empty, full] = [&[][..], &[file(None, "a.txt")]].map(|rows| index_of(&[(r"C:\", rows)]));
    let mut page = Page::with_indexes("empty", vec![empty, full]);
    assert_eq!(page.search("a.txt").total, 1);
}

#[test]
fn drives_and_folders_that_only_complete_a_path_are_neither_shown_nor_counted() {
    let mut page = Page::new(
        "path-only",
        index_of(&[
            (
                r"C:\",
                &[
                    file(None, "cat.txt"),
                    folder(None, "code"),
                    file(Some(1), "cargo.toml"),
                ],
            ),
            (r"D:\work\alpha", &[file(None, "memo.txt")]),
        ]),
    );
    let c = page.search("c");
    assert_eq!((c.total, c.folders), (3, 1));
    assert_eq!(
        shown(&c),
        [
            (r"C:\cat.txt", r"C:\"),
            (r"C:\code", r"C:\"),
            (r"C:\code\cargo.toml", r"C:\code"),
        ]
    );
    assert_eq!(page.search("work").total, 0);
    assert_eq!(shown(&page.search("d")), [(r"C:\code", r"C:\")]);
}

#[test]
fn saved_filters_and_paths_with_a_drive_work_here_too() {
    let mut page = Page::new(
        "filters",
        index_of(&[(
            r"C:\",
            &[
                folder(None, "code"),
                file(Some(0), "cargo.toml"),
                file(None, "other.toml"),
            ],
        )]),
    );
    page.filters = Arc::new(SavedFilters::new([("rust", r"C:\code\ ext:toml")]));
    let expected = [(r"C:\code\cargo.toml", r"C:\code")];
    assert_eq!(shown(&page.search("rust:")), expected);
    assert_eq!(shown(&page.search(r"C:\code\ cargo")), expected);
}

#[test]
fn an_index_with_more_entries_than_a_walk_may_read_is_searched_completely() {
    let mut rows: Vec<_> = (0..CORPUS_CAP).map(|_| file(None, "item.txt")).collect();
    rows.push(file(None, "last.txt"));
    let mut page = Page::new("no-cap", index_of(&[(r"D:\", &rows)]));

    let items = page.search("item");
    assert!(!items.capped);
    assert_eq!(items.total, CORPUS_CAP);
    assert_eq!(items.rows.ids.len(), 10_000);
    assert_eq!(shown(&page.search("last")), [(r"D:\last.txt", r"D:\")]);
}

#[test]
fn results_appear_by_themselves_once_the_index_is_ready() {
    let index: Arc<Mutex<Option<Arc<IndexSnapshot>>>> = Arc::default();
    let mut page = Page::without_index("becomes-ready", "building");
    let current = index.clone();
    page.sources.full_snapshots =
        Arc::new(move |_| current.lock().unwrap().clone().map(|index| vec![index]));
    page.sources.index_status = Arc::new(|| status("building", 42));

    page.type_text("report");
    let waiting = page.wait_for(|_| true);
    assert!(!waiting.done);
    let notice = waiting.index_notice.unwrap();
    assert_eq!(notice, IndexNotice::Building { entries: 42 });
    assert_eq!(notice.status_text(&ZH), "索引：正在建立（42 项）");

    *index.lock().unwrap() = Some(index_of(&[(r"C:\", &[file(None, "report.txt")])]));
    let ready = page.wait_for(|snapshot| snapshot.done);
    assert_eq!(ready.index_notice, None);
    assert_eq!(shown(&ready), [(r"C:\report.txt", r"C:\")]);
}

#[test]
fn typing_and_a_new_search_do_not_wait_for_the_next_look_at_the_index() {
    let mut page = Page::without_index("waiting", "building");
    page.sources.index_check_interval = Duration::from_secs(600);
    page.type_text("first");
    page.wait_for(|_| true);

    page.type_text("second");
    assert_eq!(page.wait_for(|_| true).text, "second");

    page.owner.cancel(PANE);
    page.run += 1;
    page.type_text("third");
    assert_eq!(page.wait_for(|_| true).text, "third");
}

#[test]
fn an_index_that_is_switched_off_gives_no_results_and_says_so() {
    let mut page = Page::new("disabled", index_of(&[(r"C:\", &[file(None, "a.txt")])]));
    // It can still be in memory.
    page.sources.index_status = Arc::new(|| status("disabled", 1));
    let disabled = page.search("a");
    assert_eq!(disabled.total, 0);
    let notice = disabled.index_notice.unwrap();
    assert_eq!(notice, IndexNotice::Disabled);
    assert_eq!(notice.status_text(&ZH), "索引：已禁用");
}

#[test]
fn typing_looks_again_whether_the_index_was_switched_on() {
    let is_on = Arc::new(Mutex::new(false));
    let mut page = Page::new("enabled", index_of(&[(r"C:\", &[file(None, "a.txt")])]));
    let current = is_on.clone();
    page.sources.index_status = Arc::new(move || {
        let state = if *current.lock().unwrap() {
            "ready"
        } else {
            "disabled"
        };
        status(state, 1)
    });
    assert_eq!(page.search("a").total, 0);
    *is_on.lock().unwrap() = true;
    assert_eq!(page.search("a.").total, 1);
}

#[test]
fn a_content_search_asks_once_for_each_indexed_drive() {
    let mut page = Page::new(
        "content",
        index_of(&[
            (r"C:\", &[file(None, "a.txt")]),
            (r"D:\work\one", &[file(None, "b.txt")]),
            (r"D:\work\two", &[file(None, "c.txt")]),
        ]),
    );
    let asked: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let log = asked.clone();
    page.sources.content_on_drive = Arc::new(move |drive, term, _, _| {
        assert_eq!(term, "needle");
        log.lock().unwrap().push(drive.to_owned());
        answer(if drive == Path::new(r"C:\") {
            &[r"C:\in the root.txt"]
        } else {
            &[r"D:\work\one\deep.txt"]
        })
    });
    let found = page.search("content:needle");
    assert_eq!(
        shown(&found),
        [
            (r"C:\in the root.txt", r"C:\"),
            (r"D:\work\one\deep.txt", r"D:\work\one"),
        ]
    );
    assert!(!found.is_incomplete);
    let drives = [r"C:\", r"D:\"].map(PathBuf::from);
    assert_eq!(*asked.lock().unwrap(), drives);
}

#[test]
fn a_content_search_asks_only_once_for_a_drive_in_two_indexes() {
    let indexes = [r"C:\", r"D:\one", r"D:\two"].map(|root| index_of(&[(root, &[])]));
    let mut page = Page::with_indexes("content-in-two", indexes.to_vec());
    let asked: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let log = asked.clone();
    page.sources.content_on_drive = Arc::new(move |drive, _, _, _| {
        log.lock().unwrap().push(drive.to_owned());
        answer(&[])
    });
    page.search("content:needle");
    let drives = [r"C:\", r"D:\"].map(PathBuf::from);
    assert_eq!(*asked.lock().unwrap(), drives);
}

#[test]
fn a_drive_without_an_answer_makes_the_content_results_incomplete() {
    let index = index_of(&[
        (r"C:\", &[file(None, "a.txt")]),
        (r"D:\", &[file(None, "b.txt")]),
    ]);
    let mut page = Page::new("incomplete", index);
    page.sources.content_on_drive = Arc::new(|drive, _, _, _| {
        if drive == Path::new(r"C:\") {
            no_answer()
        } else {
            answer(&[r"D:\found.txt"])
        }
    });
    let found = page.search("content:needle");
    assert!(found.done && found.is_incomplete);
    assert_eq!(found.source, "wsearch");
    assert_eq!(shown(&found), [(r"D:\found.txt", r"D:\")]);
    assert!(!page.search("b").is_incomplete);
}

#[test]
fn more_files_than_are_read_make_the_content_results_incomplete() {
    let index = index_of(&[(r"C:\", &[file(None, "a.txt")])]);
    for (hits, is_incomplete) in [
        (MOST_CONTENT_HITS_ON_A_DRIVE - 1, false),
        (MOST_CONTENT_HITS_ON_A_DRIVE, true),
    ] {
        let mut page = Page::new("too-many", index.clone());
        page.sources.content_on_drive =
            Arc::new(move |_, _, _, _| answer(&vec![r"C:\found.txt"; hits]));
        let found = page.search("content:needle");
        assert_eq!(found.is_incomplete, is_incomplete, "{hits}");
    }
}

#[test]
fn a_content_search_without_windows_search_does_not_read_the_files() {
    let dir = TestDir::new("imp019-computer", "not-read");
    std::fs::write(
        dir.path().join("a.txt"),
        "only the file itself has this word",
    )
    .unwrap();
    let result = oriel_shell::wsearch::search_indexed_only(
        dir.path(),
        "itself",
        false,
        10,
        Arc::new(|| false),
    );
    assert!(result.hits.is_empty());
    assert_eq!(result.backend, ContentBackend::WindowsSearch);
}

fn saved_picks(store: &SettingsStore, key: &str) -> Vec<(String, String)> {
    decode_search_picks(store.snapshot().string_value(key).unwrap_or("[]"))
}

fn pick(page: &Page, query: &str, path: &str) {
    let pick = SearchScope::Computer.pick_for(query, Path::new(path));
    page.owner.pick(pick.unwrap());
}

/// The search thread saves the picks some time after they were made.
fn wait_for_pick(store: &SettingsStore, query: &str) -> Vec<(String, String)> {
    let started = Instant::now();
    loop {
        let picks = saved_picks(store, SEARCH_WINDOW_PICKS_JSON);
        if picks.iter().any(|(saved, _)| saved == query) {
            return picks;
        }
        assert!(started.elapsed() < LONGEST_WAIT, "not saved");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_pick_in_the_search_window_comes_first_here_too() {
    let index = index_of(&[(
        r"D:\Docs",
        &[file(None, "report a.pdf"), file(None, "report b.pdf")],
    )]);
    let mut page = Page::new("shared-picks", index);
    let first = |found: Snapshot| found.rows.paths[0].clone();
    let [a, b] = [r"D:\Docs\report a.pdf", r"D:\Docs\report b.pdf"].map(PathBuf::from);
    assert_eq!(first(page.search("report")), a);

    page.store()
        .save_search_window_pick("REPORT", b.to_str().unwrap())
        .unwrap();
    // Each new search reads them again.
    page.run += 1;
    assert_eq!(first(page.search("report")), b);
}

#[test]
fn picks_of_both_windows_are_kept_and_the_oldest_goes_first() {
    let mut page = Page::new(
        "bounded-picks",
        index_of(&[(r"D:\", &[file(None, "a.txt")])]),
    );
    let store = page.store();
    store.save_search_pick("IN A FOLDER", r"sub\a.txt").unwrap();
    page.search("a");

    for n in 0..129 {
        pick(&page, &format!("page {n}"), r"D:\a.txt");
        wait_for_pick(&store, &format!("PAGE {n}"));
        store
            .save_search_window_pick(&format!("WINDOW {n}"), r"D:\a.txt")
            .unwrap();
    }
    let picks = saved_picks(&store, SEARCH_WINDOW_PICKS_JSON);
    let has = |query: &str| picks.iter().any(|(saved, _)| saved == query);
    assert_eq!(picks.len(), 256);
    assert!(!has("PAGE 0") && !has("WINDOW 0"));
    assert!(has("PAGE 1") && has("WINDOW 1") && has("PAGE 128") && has("WINDOW 128"));

    let in_folders = saved_picks(&store, SEARCH_PICKS_JSON);
    assert_eq!(in_folders, [("IN A FOLDER".into(), r"sub\a.txt".into())]);
}

#[test]
fn picks_made_at_the_same_time_in_both_windows_are_all_kept() {
    let mut page = Page::new(
        "picks-at-once",
        index_of(&[(r"D:\", &[file(None, "a.txt")])]),
    );
    let store = page.store();
    page.search("a");

    let other = store.clone();
    let search_window = std::thread::spawn(move || {
        for n in 0..80 {
            other
                .save_search_window_pick(&format!("WINDOW {n}"), r"D:\a.txt")
                .unwrap();
        }
    });
    for n in 0..80 {
        pick(&page, &format!("page {n}"), r"D:\a.txt");
    }
    search_window.join().unwrap();
    assert_eq!(wait_for_pick(&store, "PAGE 79").len(), 160);
}
