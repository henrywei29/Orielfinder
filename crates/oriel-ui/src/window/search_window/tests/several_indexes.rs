use super::*;
use crate::window::index::IndexId;

const REMOVABLE: IndexId = IndexId(1);

type Snapshots = Vec<(IndexId, Arc<IndexSnapshot>)>;

/// The indexes of a computer whose drives come and go.
#[derive(Clone, Default)]
struct Indexes {
    all: Arc<Mutex<Snapshots>>,
}

impl Indexes {
    fn of(main: Arc<IndexSnapshot>, removable: Arc<IndexSnapshot>) -> Self {
        let indexes = Self::default();
        indexes.put(IndexId::MAIN, main);
        indexes.put(REMOVABLE, removable);
        indexes
    }

    fn put(&self, id: IndexId, snapshot: Arc<IndexSnapshot>) {
        self.remove(id);
        self.all.lock().unwrap().push((id, snapshot));
    }

    fn remove(&self, id: IndexId) {
        self.all.lock().unwrap().retain(|(other, _)| *other != id);
    }

    /// The main index is always there, but it can have nothing to search yet.
    fn source(&self) -> IndexSource {
        let (ids, snapshots) = (self.all.clone(), self.all.clone());
        IndexSource {
            ids: Arc::new(move || {
                let all = ids.lock().unwrap();
                let others = all.iter().map(|(id, _)| *id);
                let others = others.filter(|id| *id != IndexId::MAIN);
                std::iter::once(IndexId::MAIN).chain(others).collect()
            }),
            snapshot: Arc::new(move |id| {
                let all = snapshots.lock().unwrap();
                let found = all.iter().find(|(other, _)| *other == id);
                found.map(|(_, snapshot)| snapshot.clone())
            }),
        }
    }

    fn open(&self, store: SettingsStore, perf: &PerfLog) -> Harness {
        self.open_with(store, perf, |_| {})
    }

    fn open_with(
        &self,
        store: SettingsStore,
        perf: &PerfLog,
        change: impl FnOnce(&mut EngineConfig),
    ) -> Harness {
        let mut config = EngineConfig {
            indexes: self.source(),
            status_source: Arc::new(|| ready_status(1)),
            batch_budget: Duration::ZERO,
            perf_sink: perf.sink(),
            ..EngineConfig::default()
        };
        change(&mut config);
        let mut h = Harness::new(store, config);
        h.engine.opened(Instant::now()).unwrap();
        h
    }
}

/// A second goes by between two looks at it, so no results are held back.
fn hurrying_clock() -> ClockFn {
    let (start, looks) = (Instant::now(), AtomicUsize::new(0));
    Arc::new(move || start + Duration::from_secs(looks.fetch_add(1, Ordering::Relaxed) as u64))
}

/// The number of entries of each catalog that was built.
fn built(perf: &PerfLog) -> Vec<usize> {
    let all = perf.all().into_iter();
    let catalogs = all.filter(|(name, _)| name == "search_window_catalog");
    let field = |fields: &[(String, String)], name: &str| {
        let found = fields.iter().find(|(field, _)| field == name);
        found.unwrap().1.clone()
    };
    catalogs
        .filter(|(_, fields)| field(fields, "event") == "built")
        .map(|(_, fields)| field(&fields, "entries").parse().unwrap())
        .collect()
}

fn paths(results: &Results) -> Vec<String> {
    let rows = results.rows.iter();
    rows.map(|row| row.address().into_owned()).collect()
}

fn search(h: &mut Harness, text: &str) -> Results {
    h.engine.search(text, Instant::now());
    h.wait_for_everything()
}

#[test]
fn unc_pick_precedes_a_local_match_and_preserves_the_containing_folder() {
    let dir = TestDir::new("imp019-mixed", "unc");
    let (_, store) = make_store(dir.path());
    let chosen = r"\\localhost\D$\工作\report z.txt";
    store.save_search_window_pick("REPORT", chosen).unwrap();
    let indexes = Indexes::of(
        snapshot_of(r"C:\", &[file("report a.txt")], 1),
        snapshot_of(r"\\localhost\D$\工作", &[file("report z.txt")], 2),
    );
    let mut h = indexes.open(store, &PerfLog::default());
    let results = search(&mut h, "report");
    assert_eq!(paths(&results)[0], chosen);
    let target = results.rows[0].file().unwrap();
    assert_eq!(target.folder_display, r"\\localhost\D$\工作");
    assert_eq!(crate::pane::menus::text_of_path(&target.path), chosen);
    assert_eq!(
        oriel_core::launch::select_parent(&target.path),
        Some((r"\\localhost\D$\工作".into(), "report z.txt".into()))
    );
    assert_eq!(crate::window::search::scope::pick_key(chosen), chosen);
}

#[test]
fn file_priority_is_the_same_across_indexes() {
    let dir = TestDir::new("imp064", "indexes");
    let (_, store) = make_store(dir.path());
    let indexes = Indexes::of(
        snapshot_of(r"C:\", &[file("obs.md"), file("obs.dll")], 1),
        snapshot_of(r"E:\", &[file("obs.appref-ms"), file("obs64.exe")], 2),
    );
    let mut h = indexes.open(store, &PerfLog::default());
    assert_eq!(
        names(&search(&mut h, "obs")),
        ["obs64.exe", "obs.appref-ms", "obs.md", "obs.dll"]
    );
}

#[test]
fn files_of_two_indexes_come_in_the_order_of_a_single_one() {
    let main = [
        file("report"),
        file("report 2026.txt"),
        file("my report.txt"),
        file("annualreport.txt"),
        folder("deep"),
        inside(4, file("report 2026.txt")),
        file("reprot.txt"),
    ];
    let removable = [
        file("report.txt"),
        file("Report a.txt"),
        file("old report.txt"),
        file("report 2025.txt"),
        file("report"),
        file("a report with a long name.txt"),
        file("monthlyreport.txt"),
    ];
    let one_index = Arc::new(IndexSnapshot::synthetic_for_test(
        &[
            (Path::new(r"C:\"), &main[..]),
            (Path::new(r"E:\"), &removable[..]),
        ],
        1,
    ));
    let two_indexes = Indexes::of(
        snapshot_of(r"C:\", &main, 2),
        snapshot_of(r"E:\", &removable, 3),
    );
    // Once without and once with something that the user opened the last time.
    for (name, picked) in [("no-pick", None), ("pick", Some(r"E:\monthlyreport.txt"))] {
        let dir = TestDir::new("imp019-mixed", name);
        let (_, store) = make_store(dir.path());
        store.note_recent_file(Path::new(r"E:\old report.txt"));
        if let Some(path) = picked {
            store.save_search_window_pick("REPORT", path).unwrap();
        }
        let mut expected = Harness::new(store.clone(), ready_config(one_index.clone()));
        expected.engine.opened(Instant::now()).unwrap();
        let mut h = two_indexes.open(store, &PerfLog::default());
        for text in ["report", "r", "2026", "reprot"] {
            let expected = search(&mut expected, text);
            let mixed = search(&mut h, text);
            assert_eq!(paths(&mixed), paths(&expected), "{text}, {picked:?}");
            assert_eq!(mixed.total_matches, expected.total_matches, "{text}");
        }
        if let Some(path) = picked {
            assert_eq!(paths(&search(&mut h, "report"))[0], path);
        }
    }
}

#[test]
fn only_the_index_that_has_changed_is_built_again() {
    let dir = TestDir::new("imp019-one-changed", "search-window");
    let (_, store) = make_store(dir.path());
    let main = filler_files("main", 5);
    let indexes = Indexes::of(
        snapshot_of(r"C:\", &main, 1),
        snapshot_of(r"E:\", &[file("old.txt")], 2),
    );
    let perf = PerfLog::default();
    let mut h = indexes.open(store, &perf);
    h.run_until_idle();
    // Each catalog also has a row for its drive.
    let mut first = built(&perf);
    first.sort_unstable();
    assert_eq!(first, [2, 6]);

    h.engine.closed();
    let changed = [file("old.txt"), file("new.txt")];
    indexes.put(REMOVABLE, snapshot_of(r"E:\", &changed, 3));
    h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    assert_eq!(built(&perf)[2..], [3]);
    assert_eq!(paths(&search(&mut h, "new")), [r"E:\new.txt"]);
    assert_eq!(search(&mut h, "main").rows.len(), 5);
}

#[test]
fn a_single_notice_after_reconnecting_replaces_the_visible_files() {
    let dir = TestDir::new("imp019-one-notice", "search-window");
    let (_, store) = make_store(dir.path());
    let indexes = Indexes::of(
        snapshot_of(r"C:\", &[file("main.txt")], 1),
        snapshot_of(r"E:\", &[file("old.txt")], 2),
    );
    let perf = PerfLog::default();
    let mut h = indexes.open(store, &perf);
    assert!(paths(&search(&mut h, "txt")).contains(&r"E:\old.txt".into()));
    indexes.remove(REMOVABLE);
    indexes.put(REMOVABLE, snapshot_of(r"F:\", &[file("new.txt")], 3));
    h.engine.index_changed();
    h.run_until_idle();
    let mut visible = paths(&h.engine.take().unwrap());
    visible.sort();
    assert_eq!(visible, [r"C:\main.txt", r"F:\new.txt"]);
    assert_eq!(built(&perf).len(), 3);
}

#[test]
fn a_late_snapshot_cannot_replace_a_reconnected_drive() {
    let dir = TestDir::new("imp019-reconnected", "search-window");
    let (_, store) = make_store(dir.path());
    let indexes = Indexes::default();
    indexes.put(IndexId::MAIN, snapshot_of(r"C:\", &[], 1));
    let (started, waiting) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let paused = Mutex::new(paused);
    let first = AtomicBool::new(true);
    let mut h = indexes.open_with(store, &PerfLog::default(), |config| {
        let load = config.indexes.snapshot.clone();
        config.indexes.snapshot = Arc::new(move |id| {
            let snapshot = load(id);
            if id == REMOVABLE && first.swap(false, Ordering::Relaxed) {
                started.send(()).unwrap();
                paused.lock().unwrap().recv_timeout(TIMEOUT).unwrap();
            }
            snapshot
        });
    });
    h.run_until_idle();
    indexes.put(REMOVABLE, snapshot_of(r"E:\", &[file("old.txt")], 2));
    h.engine.index_changed();
    h.step();
    waiting.recv_timeout(TIMEOUT).unwrap();
    indexes.remove(REMOVABLE);
    h.engine.index_changed();
    h.step();
    indexes.put(REMOVABLE, snapshot_of(r"E:\", &[file("new.txt")], 3));
    h.engine.index_changed();
    h.run_until_idle();
    h.step_after(|| resume.send(()).unwrap());
    h.run_until_idle();
    assert_eq!(paths(&search(&mut h, "txt")), [r"E:\new.txt"]);
}

#[test]
fn the_files_of_an_index_that_is_gone_disappear_at_once() {
    let dir = TestDir::new("imp019-gone", "search-window");
    let (_, store) = make_store(dir.path());
    let indexes = Indexes::of(
        snapshot_of(r"C:\", &[file("photo c.jpg")], 1),
        snapshot_of(r"E:\", &[file("photo e.jpg")], 2),
    );
    let perf = PerfLog::default();
    let mut h = indexes.open(store, &perf);
    let both = search(&mut h, "photo");
    assert_eq!(paths(&both), [r"C:\photo c.jpg", r"E:\photo e.jpg"]);

    indexes.remove(REMOVABLE);
    h.engine.index_changed();
    h.step();
    let left = h.engine.take().expect("the text must be answered again");
    assert_eq!(left.generation, both.generation);
    assert_eq!(paths(&left), [r"C:\photo c.jpg"]);
    assert!(left.complete);

    // The drive is back while the window is still open.
    indexes.put(REMOVABLE, snapshot_of(r"E:\", &[file("photo e.jpg")], 2));
    h.engine.index_changed();
    assert_eq!(paths(&h.wait_for_everything()), paths(&both));
    assert_eq!(built(&perf), [2, 2, 2]);
}

/// While more is still to come, a good first row usually stays where it is.
#[test]
fn a_first_row_from_an_index_that_is_gone_does_not_stay() {
    let dir = TestDir::new("imp019-gone-first", "search-window");
    let (_, store) = make_store(dir.path());
    let mut main = filler_files("filler", 5000);
    main.push(file("photo late.jpg"));
    let indexes = Indexes::of(
        snapshot_of(r"C:\", &main, 1),
        snapshot_of(r"E:\", &[file("photo.jpg")], 2),
    );
    let mut h = indexes.open_with(store, &PerfLog::default(), |config| {
        config.clock = hurrying_clock();
    });
    h.await_snapshot_delivery();
    h.engine.search("photo", Instant::now());
    // One batch of each index.
    h.step();
    h.step();
    let early = h.engine.take().unwrap();
    assert!(early.first_is_settled && !early.complete);
    assert_eq!(paths(&early), [r"E:\photo.jpg"]);

    indexes.remove(REMOVABLE);
    h.engine.index_changed();
    h.step();
    let rows = h.engine.take().map(|results| paths(&results));
    assert_eq!(rows.unwrap_or_default(), [""; 0]);
    assert_eq!(paths(&h.wait_for_everything()), [r"C:\photo late.jpg"]);
}

#[test]
fn a_small_index_does_not_wait_for_a_large_one() {
    let dir = TestDir::new("imp019-small-first", "search-window");
    let (_, store) = make_store(dir.path());
    let large = filler_files("filler", 20_000);
    let indexes = Indexes::default();
    indexes.put(IndexId::MAIN, snapshot_of(r"C:\", &large, 1));
    let perf = PerfLog::default();
    let mut h = indexes.open_with(store, &perf, |config| config.clock = hurrying_clock());
    h.await_snapshot_delivery();
    // Give the large catalog a lead so a tie cannot decide which one gets the next batch.
    h.step();
    indexes.put(REMOVABLE, snapshot_of(r"E:\", &[file("target.txt")], 2));
    h.engine.index_changed();
    h.await_snapshot_delivery();
    h.engine.search("target", Instant::now());
    h.step();
    h.step();
    assert_eq!(built(&perf), [2]);
    let early = h.engine.take().unwrap();
    assert_eq!(paths(&early), [r"E:\target.txt"]);
    assert!(!early.complete);
    assert!(h.wait_for_everything().complete);
    assert_eq!(built(&perf), [2, 20_001]);
}

#[test]
fn another_index_does_not_hide_that_the_main_one_is_missing() {
    let dir = TestDir::new("imp019-main-missing", "search-window");
    let (_, store) = make_store(dir.path());
    let indexes = Indexes::default();
    indexes.put(REMOVABLE, snapshot_of(r"E:\", &[file("target.txt")], 1));
    let building = StatusLine {
        state: "building",
        entries: 700,
    };
    let mut h = indexes.open_with(store, &PerfLog::default(), |config| {
        config.status_source = Arc::new(move || building);
    });
    let results = search(&mut h, "target");
    assert_eq!(paths(&results), [r"E:\target.txt"]);
    assert_eq!(results.status, IndexStatus::Building { entries: 700 });
}

#[test]
fn a_file_in_two_indexes_is_shown_once() {
    let dir = TestDir::new("imp019-twice", "search-window");
    let (_, store) = make_store(dir.path());
    let indexes = Indexes::of(
        snapshot_of(r"C:\Data", &[file("same.txt"), file("same too.txt")], 1),
        snapshot_of(r"C:\data", &[file("SAME.txt")], 2),
    );
    let results = search(&mut indexes.open(store, &PerfLog::default()), "same");
    assert_eq!(
        paths(&results),
        [r"C:\Data\same.txt", r"C:\Data\same too.txt"]
    );
    assert_eq!(results.total_matches, 2);
}

/// Each of them is small enough to stay, but not both together.
#[test]
fn all_catalogs_count_for_the_memory_and_go_together() {
    let indexes = Indexes::of(
        snapshot_of(r"C:\", &filler_files("main", 300), 1),
        snapshot_of(r"E:\", &filler_files("other", 200), 2),
    );
    let released_with = |limit: usize| {
        let dir = TestDir::new("imp019-memory", "search-window");
        let (_, store) = make_store(dir.path());
        let clock = TestClock::new();
        let perf = PerfLog::default();
        let mut h = indexes.open_with(store, &perf, |config| {
            config.clock = clock.clock_fn();
            config.max_retained_bytes = limit;
            config.idle_release_after = Duration::from_secs(600);
        });
        h.run_until_idle();
        h.engine.closed();
        h.step();
        clock.advance(Duration::from_secs(601));
        h.step();
        let catalogs = perf.all().into_iter();
        let catalogs = catalogs.filter(|(name, _)| name == "search_window_catalog");
        let numbers = catalogs.map(|(_, fields)| {
            let field = |name: &str| {
                let found = fields.iter().find(|(field, _)| field == name);
                found.unwrap().1.clone()
            };
            (field("event"), field("bytes").parse::<usize>().unwrap())
        });
        let events = numbers.collect::<Vec<_>>();
        if events.iter().any(|(event, _)| event == "released") {
            h.engine.opened(Instant::now()).unwrap();
            h.run_until_idle();
            assert_eq!(built(&perf).len(), 4, "both catalogs must be built again");
        }
        events
    };
    let events = released_with(usize::MAX);
    let [(_, main), (_, other)] = &events[..] else {
        panic!("two catalogs must be built and stay: {events:?}");
    };
    assert_eq!(released_with(main + other).len(), 2);
    let events = released_with(main + other - 1);
    assert_eq!(events[2..], [("released".to_owned(), main + other)]);
}
