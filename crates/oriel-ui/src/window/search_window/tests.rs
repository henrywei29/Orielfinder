use super::{
    boosts::{collect_recent_boost_pairs, BoostTable, BoostTrie},
    engine::{ClockFn, Engine, EngineConfig, IndexSource, PerfSink, Wanted},
    input::Action,
    pending::{PendingAction, RowAction},
    rows::{IndexStatus, Results, Row, Setting, Target},
    system_items::SystemSource,
    thread::shown,
    worker::Worker,
    RECENT_RESULT_LIMIT,
};
use crate::window::{index::StatusLine, search::worker::boost_for};
use oriel_core::{
    settings::{
        decode_search_picks, RecentItem, Settings, SettingsStore, KEY_SEARCH_WINDOW_ACTIONS_JSON,
        KEY_SEARCH_WINDOW_COMMANDS_JSON, KEY_SEARCH_WINDOW_WEB_ENABLED, KEY_SEARCH_WINDOW_WEB_JSON,
        SEARCH_PICKS_JSON, SEARCH_WINDOW_PICKS_JSON,
    },
    test_root::TestDir,
};
use oriel_fs::index::{IndexConfig, IndexEvent, IndexService, IndexSnapshot, SyntheticRow};
use oriel_search::EntryId;
use oriel_shell::{
    system_items::{Program, Programs, WindowsSetting},
    ItemId,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

mod commands;
mod file_priority;
mod saved_filters;
mod several_indexes;
mod suggestions;

const TIMEOUT: Duration = Duration::from_secs(15);

pub(super) fn file(name: &str) -> SyntheticRow {
    SyntheticRow {
        parent: None,
        name: name.to_owned(),
        is_dir: false,
        hidden: false,
        size: 100,
        modified_ticks: 100,
    }
}

pub(super) fn folder(name: &str) -> SyntheticRow {
    SyntheticRow {
        parent: None,
        name: name.to_owned(),
        is_dir: true,
        hidden: false,
        size: 0,
        modified_ticks: 100,
    }
}

fn inside(parent: usize, mut row: SyntheticRow) -> SyntheticRow {
    row.parent = Some(parent);
    row
}

fn filler_files(prefix: &str, count: usize) -> Vec<SyntheticRow> {
    (0..count)
        .map(|i| file(&format!("{prefix}_{i:04}.dat")))
        .collect()
}

fn snapshot_of(root: &str, rows: &[SyntheticRow], version: u64) -> Arc<IndexSnapshot> {
    Arc::new(IndexSnapshot::synthetic_for_test(
        &[(Path::new(root), rows)],
        version,
    ))
}

fn ready_status(entries: usize) -> StatusLine {
    StatusLine {
        state: "ready",
        entries,
    }
}

fn ready_config(snapshot: Arc<IndexSnapshot>) -> EngineConfig {
    EngineConfig {
        indexes: IndexSource::only_main(move || Some(snapshot.clone())),
        status_source: Arc::new(|| ready_status(1)),
        batch_budget: Duration::ZERO,
        recent_fetcher: Some(Arc::new(|history, done| done(history.local().to_vec()))),
        ..EngineConfig::default()
    }
}

fn make_store(dir: &Path) -> (PathBuf, SettingsStore) {
    let settings_file = dir.join("settings.json");
    // Looking for their programs would wake the worker once more. They have their own tests.
    let mut settings = Settings::default();
    settings.set_string(KEY_SEARCH_WINDOW_COMMANDS_JSON, "[]");
    let store = SettingsStore::new(&settings, settings_file.clone());
    (settings_file, store)
}

pub(super) fn clean_test_path(path: &Path) -> PathBuf {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    PathBuf::from(canonical.to_string_lossy().trim_start_matches(r"\\?\"))
}

fn wait_take(engine: &Engine, rx: &mpsc::Receiver<()>, generation: u64) -> Results {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(res) = engine.take() {
            if res.generation == generation && res.complete {
                return res;
            }
        }
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .expect("timed out waiting for background Engine result");
        rx.recv_timeout(remaining)
            .expect("notify channel closed before result arrived");
    }
}

type CapturedEvent = (String, Vec<(String, String)>);

#[derive(Clone, Default)]
struct PerfLog {
    events: Arc<Mutex<Vec<CapturedEvent>>>,
}

impl PerfLog {
    fn sink(&self) -> PerfSink {
        let events = self.events.clone();
        Arc::new(move |name, fields| {
            let owned = fields
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
            events.lock().unwrap().push((name.to_owned(), owned));
        })
    }

    fn catalog_count(&self, kind: &str) -> usize {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, fields)| {
                name == "search_window_catalog"
                    && fields.iter().any(|(k, v)| k == "event" && v == kind)
            })
            .count()
    }

    fn all(&self) -> Vec<CapturedEvent> {
        self.events.lock().unwrap().clone()
    }
}

struct TestClock {
    now: Mutex<Instant>,
}

impl TestClock {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            now: Mutex::new(Instant::now()),
        })
    }

    fn clock_fn(self: &Arc<Self>) -> ClockFn {
        let clock = self.clone();
        Arc::new(move || *clock.now.lock().unwrap())
    }

    fn now(&self) -> Instant {
        *self.now.lock().unwrap()
    }

    fn advance(&self, delta: Duration) {
        *self.now.lock().unwrap() += delta;
    }
}

/// Step-by-step single-threaded driver around `(Engine, Worker)` so streaming and lifecycle
/// tests need no thread gates or timing sleeps.
struct Harness {
    engine: Engine,
    worker: Worker,
    wake_rx: mpsc::Receiver<()>,
}

impl Harness {
    fn new(store: SettingsStore, mut config: EngineConfig) -> Self {
        if config.recent_fetcher.is_none() {
            config.recent_fetcher = Some(Arc::new(|history, done| done(history.local().to_vec())));
        }
        let (engine, worker, wake_rx) = Engine::manual(store, config);
        Self {
            engine,
            worker,
            wake_rx,
        }
    }

    fn step(&mut self) {
        // The real worker uses up its wake-up before looking into the inbox.
        while self.wake_rx.try_recv().is_ok() {}
        self.worker.process_inbox();
        self.worker.advance_one_step();
    }

    /// Takes a step as soon as what `deliver` sends has arrived.
    fn step_after(&mut self, deliver: impl FnOnce()) {
        // An older wake-up would look like the arrival.
        while self.wake_rx.try_recv().is_ok() {}
        deliver();
        self.wake_rx.recv_timeout(TIMEOUT).unwrap();
        self.step();
    }

    /// Wait for the short-lived snapshot-loader helper thread to deliver into `Inbox`
    /// without advancing catalog batches yet.
    fn await_snapshot_delivery(&mut self) {
        self.worker.process_inbox();
        let deadline = Instant::now() + TIMEOUT;
        while self.worker.is_loading_snapshot() {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("timed out waiting for snapshot loader thread");
            let _ = self.wake_rx.recv_timeout(remaining);
            self.worker.process_inbox();
        }
    }

    fn run_until_idle(&mut self) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.step();
            if !self.worker.is_loading_snapshot() && !self.worker.has_background_work() {
                return;
            }
            if self.worker.is_loading_snapshot() && !self.worker.has_background_work() {
                let remaining = deadline
                    .checked_duration_since(Instant::now())
                    .expect("timed out waiting for async snapshot in run_until_idle");
                let _ = self.wake_rx.recv_timeout(remaining);
            }
        }
    }
}

impl Harness {
    /// Goes on until nothing more can come for the current text.
    fn wait_for_everything(&mut self) -> Results {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.step();
            if let Some(results) = self.engine.take().filter(|results| results.complete) {
                return results;
            }
            assert!(Instant::now() < deadline, "the results never got complete");
            if !self.worker.has_background_work() {
                let _ = self.wake_rx.recv_timeout(Duration::from_millis(100));
            }
        }
    }
}

fn utf16_substrings(name: &str, ranges: &[std::ops::Range<usize>]) -> Vec<String> {
    let units: Vec<u16> = name.encode_utf16().collect();
    ranges
        .iter()
        .map(|range| String::from_utf16(&units[range.clone()]).expect("valid UTF-16 boundary"))
        .collect()
}

// Real IndexService + real background worker thread

#[test]
fn two_indexed_roots_return_existing_paths_and_drive_root_has_backslash() {
    let dir = TestDir::new("imp019-two-roots", "search-window");
    let base = clean_test_path(dir.path());
    let root_a = base.join("root_a");
    let root_b = base.join("root_b");
    fs::create_dir_all(root_a.join("docs")).unwrap();
    fs::create_dir_all(root_b.join("code")).unwrap();
    let alpha_file = root_a.join("docs").join("alpha_plan.txt");
    let beta_file = root_b.join("code").join("beta_module.rs");
    fs::write(&alpha_file, b"alpha").unwrap();
    fs::write(&beta_file, b"beta").unwrap();

    let (state_tx, state_rx) = mpsc::channel();
    let service = Arc::new(
        IndexService::start(
            IndexConfig {
                roots: Some(vec![root_a.clone(), root_b.clone()]),
                excluded: Vec::new(),
                file: base.join("index.bin"),
                ..Default::default()
            },
            move |event| {
                if let IndexEvent::State(state) = event {
                    let _ = state_tx.send(state);
                }
            },
        )
        .unwrap(),
    );
    while !state_rx.recv_timeout(TIMEOUT).unwrap().ready {}

    let (_, store) = make_store(&base);
    let (notify_tx, notify_rx) = mpsc::channel();
    let svc = service.clone();
    let mut engine = Engine::with_config(
        store,
        EngineConfig {
            indexes: IndexSource::only_main(move || svc.snapshot()),
            status_source: Arc::new(|| ready_status(10)),
            notify: Arc::new(move || notify_tx.send(()).is_ok()),
            ..EngineConfig::default()
        },
    );
    let _ = engine.opened(Instant::now()).unwrap();

    for query in ["alpha_plan.txt", "beta_module.rs", "root_a", "root_b"] {
        let gen = engine.search(query, Instant::now());
        let res = wait_take(&engine, &notify_rx, gen);
        assert_eq!(res.status, IndexStatus::Ready);
        assert!(!res.rows.is_empty(), "missing hit for {query}");
        for row in &res.rows {
            let path = &row.file().unwrap().path;
            assert!(path.exists(), "missing on disk: {}", path.display());
        }
    }

    let drive_prefix = base
        .components()
        .next()
        .unwrap()
        .as_os_str()
        .to_string_lossy()
        .into_owned();
    let gen_drive = engine.search(&format!("folder:{drive_prefix}"), Instant::now());
    let res_drive = wait_take(&engine, &notify_rx, gen_drive);
    let drive_row = res_drive
        .rows
        .iter()
        .find(|r| r.name.eq_ignore_ascii_case(&drive_prefix))
        .expect("drive root row must be searchable");
    let drive = drive_row.file().unwrap();
    assert_eq!(drive.path, PathBuf::from(format!("{drive_prefix}\\")));
    assert!(oriel_fs::is_drive_root(&drive.path));
    assert!(drive.path.exists());
    assert_eq!(drive.folder_display, "");
    service.release();
}

// Async snapshot loading without stalling the worker

#[test]
fn opened_returns_generation_for_initial_recent_results() {
    let dir = TestDir::new("imp019-open-gen", "search-window");
    let (_, store) = make_store(dir.path());
    store.note_recent_file(Path::new(r"D:\Docs\recent_one.pdf"));

    let mut h = Harness::new(
        store,
        ready_config(snapshot_of(r"D:\Docs", &[file("a.txt")], 1)),
    );
    let open_gen = h.engine.opened(Instant::now()).unwrap();
    assert_eq!(open_gen, 1);

    h.step();
    let initial = h.engine.take().expect("opened must publish empty search");
    assert_eq!(initial.generation, open_gen);
    assert_eq!(initial.text, "");
    assert_eq!(initial.rows.len(), 1);
    assert_eq!(initial.rows[0].name, "recent_one.pdf");
    h.run_until_idle();
}

#[test]
fn slow_snapshot_reload_answers_immediately_from_existing_catalog() {
    let dir = TestDir::new("imp019-async-existing", "search-window");
    let (_, store) = make_store(dir.path());
    let v1 = snapshot_of(r"D:\Docs", &[file("cached_report.pdf")], 1);
    let v2 = snapshot_of(
        r"D:\Docs",
        &[file("cached_report.pdf"), file("new_report.pdf")],
        2,
    );

    let (release_tx, release_rx) = mpsc::channel::<Option<Arc<IndexSnapshot>>>();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let block_reload = Arc::new(AtomicBool::new(false));

    let v1_initial = v1;
    let rx_for_src = release_rx.clone();
    let block_flag = block_reload.clone();
    let mut h = Harness::new(
        store,
        EngineConfig {
            indexes: IndexSource::only_main(move || {
                if block_flag.load(Ordering::Acquire) {
                    rx_for_src.lock().unwrap().recv_timeout(TIMEOUT).unwrap()
                } else {
                    Some(v1_initial.clone())
                }
            }),
            status_source: Arc::new(|| ready_status(1)),
            ..EngineConfig::default()
        },
    );

    // Build initial catalog v1.
    let _ = h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    let _ = h.engine.take();
    h.engine.closed();
    h.step();

    // Reopen while snapshot reload is blocked on simulated slow disk I/O.
    block_reload.store(true, Ordering::Release);
    let _ = h.engine.opened(Instant::now()).unwrap();
    let gen = h.engine.search("report", Instant::now());
    h.step();

    // Must answer immediately from v1 without waiting for the snapshot thread, then sleep.
    assert!(h.worker.is_loading_snapshot());
    assert!(!h.worker.has_background_work());
    let immediate = h
        .engine
        .take()
        .expect("existing catalog must answer immediately");
    assert_eq!(immediate.generation, gen);
    assert_eq!(immediate.rows.len(), 1);
    assert_eq!(immediate.rows[0].name, "cached_report.pdf");

    // Once the slow disk load finishes with v2, replacement builds and updates the query.
    release_tx.send(Some(v2)).unwrap();
    h.run_until_idle();
    let refreshed = h
        .engine
        .take()
        .expect("replacement catalog must re-answer current query");
    assert_eq!(refreshed.generation, gen);
    assert_eq!(refreshed.rows.len(), 2);
}

#[test]
fn slow_initial_snapshot_waits_quietly_without_flashing_unavailable() {
    let dir = TestDir::new("imp019-async-cold", "search-window");
    let (_, store) = make_store(dir.path());
    store.note_recent_file(Path::new(r"D:\Recent\quick.txt"));

    let (snap_tx, snap_rx) = mpsc::channel::<Option<Arc<IndexSnapshot>>>();
    let snap_rx = Arc::new(Mutex::new(snap_rx));
    let running = Arc::new(AtomicUsize::new(0));
    let most_running = Arc::new(AtomicUsize::new(0));

    let running_now = running.clone();
    let most_seen = most_running.clone();
    let mut h = Harness::new(
        store,
        EngineConfig {
            indexes: IndexSource::only_main(move || {
                let count = running_now.fetch_add(1, Ordering::AcqRel) + 1;
                most_seen.fetch_max(count, Ordering::AcqRel);
                let snapshot = snap_rx.lock().unwrap().recv_timeout(TIMEOUT).unwrap();
                running_now.fetch_sub(1, Ordering::AcqRel);
                snapshot
            }),
            status_source: Arc::new(|| ready_status(1)),
            ..EngineConfig::default()
        },
    );

    // 1. Empty query on open still returns recent items immediately while snapshot is loading.
    let open_gen = h.engine.opened(Instant::now()).unwrap();
    h.step();
    let recent = h
        .engine
        .take()
        .expect("recent items must not wait for snapshot");
    assert_eq!(recent.generation, open_gen);
    assert_eq!(recent.rows.len(), 1);

    // 2. Typing a text query while no catalog exists and snapshot is still loading must NOT
    //    emit an unavailable result, and `has_background_work` must be false (sleeps, no spin).
    let query_gen = h.engine.search("target", Instant::now());
    h.step();
    assert!(h.worker.is_loading_snapshot());
    assert!(!h.worker.has_background_work());
    assert!(
        h.engine.take().is_none(),
        "must wait for loading snapshot instead of flashing unavailable"
    );

    // Queue an `index_changed` while the first fetch is still in flight; it must queue one
    // follow-up fetch rather than spawning a second concurrent loader thread.
    h.engine.index_changed();
    h.step();

    // First fetch returns `None`, which triggers the queued second fetch; still no unavailable flash.
    snap_tx.send(None).unwrap();
    let _ = h.wake_rx.recv_timeout(TIMEOUT);
    h.step();
    assert!(h.worker.is_loading_snapshot());
    assert!(h.engine.take().is_none());

    // Second fetch delivers the snapshot; query immediately builds and answers.
    snap_tx
        .send(Some(snapshot_of(r"D:\Data", &[file("target_hit.md")], 1)))
        .unwrap();
    h.run_until_idle();
    let found = h.engine.take().expect("snapshot arrival must answer query");
    assert_eq!(found.generation, query_gen);
    assert_eq!(found.status, IndexStatus::Ready);
    assert_eq!(found.rows.len(), 1);
    assert_eq!(found.rows[0].name, "target_hit.md");
    assert_eq!(most_running.load(Ordering::Acquire), 1);
}

#[test]
fn recent_items_are_not_sent_again_while_the_catalog_is_being_built() {
    let dir = TestDir::new("imp019-recent-once", "search-window");
    let (_, store) = make_store(dir.path());
    store.note_recent_file(Path::new(r"D:\Docs\recent_one.pdf"));
    let rows = filler_files("filler", 5000);
    let mut h = Harness::new(store, ready_config(snapshot_of(r"D:\Docs", &rows, 1)));
    h.engine.opened(Instant::now()).unwrap();
    h.await_snapshot_delivery();
    h.step();
    assert!(h.engine.take().is_some());

    let mut steps = 0;
    while h.worker.has_background_work() {
        h.step();
        steps += 1;
        assert!(h.engine.take().is_none(), "sent again in step {steps}");
    }
    assert!(steps > 1, "the catalog must take several steps to build");
}

// Progressive streaming & rapid typing

#[test]
fn streaming_build_returns_early_matches_then_matches_one_shot_order() {
    let dir = TestDir::new("imp019-streaming", "search-window");
    let (_, store) = make_store(dir.path());
    let mut rows = vec![file("target_early_batch.pdf")];
    rows.extend(filler_files("filler", 2500));
    rows.push(file("target.pdf"));
    let snap = snapshot_of(r"D:\Stream", &rows, 1);

    let mut streaming = Harness::new(store.clone(), ready_config(snap.clone()));
    let _ = streaming.engine.opened(Instant::now()).unwrap();
    streaming.await_snapshot_delivery();

    let gen = streaming.engine.search("target", Instant::now());
    streaming.step();
    let first_batch = streaming.engine.take().expect("first batch must publish");
    assert!(!first_batch.complete);
    assert_eq!(first_batch.rows.len(), 1);
    assert_eq!(first_batch.rows[0].name, "target_early_batch.pdf");

    streaming.run_until_idle();
    let final_streamed = streaming
        .engine
        .take()
        .expect("completion must publish final order");
    assert!(final_streamed.complete);

    let mut oneshot = Harness::new(store, ready_config(snap));
    let _ = oneshot.engine.opened(Instant::now()).unwrap();
    oneshot.run_until_idle();
    let _ = oneshot.engine.take();
    let check_gen = oneshot.engine.search("target", Instant::now());
    oneshot.step();
    let expected = oneshot.engine.take().unwrap();
    assert_eq!(expected.generation, check_gen);
    assert_eq!(final_streamed.total_matches, expected.total_matches);
    assert_eq!(final_streamed.rows, expected.rows);
    assert_eq!(final_streamed.rows[0].name, "target.pdf");
    assert_eq!(final_streamed.generation, gen);
}

#[test]
fn rapid_typing_skips_unstarted_queries() {
    let dir = TestDir::new("imp019-rapid", "search-window");
    let (_, store) = make_store(dir.path());
    let rows = [
        file("alpha_1.txt"),
        file("alpha_2.txt"),
        file("alpha_target.txt"),
    ];
    let perf = PerfLog::default();
    let mut config = ready_config(snapshot_of(r"D:\Rapid", &rows, 1));
    config.perf_sink = perf.sink();

    let mut h = Harness::new(store, config);
    let _ = h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    let _ = h.engine.take();

    let g1 = h.engine.search("a", Instant::now());
    let g2 = h.engine.search("al", Instant::now());
    let g3 = h.engine.search("alp", Instant::now());
    let g4 = h.engine.search("alpha_target", Instant::now());
    assert!(g1 < g2 && g2 < g3 && g3 < g4);

    h.step();
    let answer = h.engine.take().unwrap();
    assert_eq!(answer.generation, g4);
    assert_eq!(answer.text, "alpha_target");
    assert_eq!(answer.rows.len(), 1);
    assert_eq!(answer.rows[0].name, "alpha_target.txt");
}

// The first row stays while results arrive (the rules have their tests in `found`)

#[test]
fn streaming_search_keeps_settled_first_row_until_query_changes_or_build_completes() {
    let dir = TestDir::new("imp019-settle-stream", "search-window");
    let (_, store) = make_store(dir.path());
    let mut rows = vec![file("report_longer_early.txt")];
    rows.extend(filler_files("batch_a", 1100));
    rows.push(file("report_a.txt"));
    rows.extend(filler_files("batch_b", 2200));

    let clock = TestClock::new();
    let mut config = ready_config(snapshot_of(r"D:\Settle", &rows, 1));
    config.clock = clock.clock_fn();
    let mut h = Harness::new(store, config);

    let _ = h.engine.opened(clock.now()).unwrap();
    h.await_snapshot_delivery();

    let g1 = h.engine.search("report", clock.now());
    h.step();
    let p1 = h.engine.take().unwrap();
    assert!(!p1.complete && p1.first_is_settled);
    assert_eq!(p1.rows[0].name, "report_longer_early.txt");

    clock.advance(Duration::from_millis(120));
    h.step();
    let p2 = h.engine.take().unwrap();
    assert_eq!(p2.generation, g1);
    assert!(!p2.complete && p2.first_is_settled);
    assert_eq!(p2.rows[0].name, "report_longer_early.txt");
    assert_eq!(p2.rows[1].name, "report_a.txt");

    // Changing query text mid-stream resets pinning immediately.
    let g2 = h.engine.search("report_", clock.now());
    h.step();
    let changed = h.engine.take().unwrap();
    assert_eq!(changed.generation, g2);
    assert!(!changed.complete);
    assert_eq!(changed.rows[0].name, "report_a.txt");

    h.run_until_idle();
    let done = h.engine.take().unwrap();
    assert!(done.complete && done.first_is_settled);
    assert_eq!(done.rows[0].name, "report_a.txt");
    assert_eq!(done.rows[1].name, "report_longer_early.txt");
}

// Picks & recency boosts

#[test]
fn recorded_pick_ranks_first_immediately() {
    let dir = TestDir::new("imp019-pick-now", "search-window");
    let (_, store) = make_store(dir.path());
    let rows = [file("report_a.pdf"), file("report_z_chosen.pdf")];
    let mut h = Harness::new(store, ready_config(snapshot_of(r"D:\Docs", &rows, 1)));

    let _ = h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    let _ = h.engine.take();

    let _ = h.engine.search("report", Instant::now());
    h.step();
    let before = h.engine.take().unwrap();
    assert_eq!(before.rows[0].name, "report_a.pdf");

    let chosen = r"D:\Docs\report_z_chosen.pdf";
    h.engine.record_pick("  RePoRt ", chosen);
    let _ = h.engine.search("report", Instant::now());
    h.step();
    let after = h.engine.take().unwrap();
    assert_eq!(after.rows[0].address(), chosen);
}

#[test]
fn recorded_pick_persists_across_reopen_without_touching_pane_picks() {
    let dir = TestDir::new("imp019-pick-persist", "search-window");
    let (settings_file, store) = make_store(dir.path());
    store
        .save_search_pick("REPORT", r"relative\pane_only.pdf")
        .unwrap();

    let snap = snapshot_of(
        r"D:\Docs",
        &[file("report_a.pdf"), file("report_z_chosen.pdf")],
        1,
    );
    let chosen = r"D:\Docs\report_z_chosen.pdf";
    {
        let mut h = Harness::new(store, ready_config(snap.clone()));
        let _ = h.engine.opened(Instant::now()).unwrap();
        h.run_until_idle();
        h.engine.record_pick("report", chosen);
        h.step();
    }

    let (reloaded, warning) = Settings::load(&settings_file).unwrap();
    assert!(warning.is_none());
    assert_eq!(
        decode_search_picks(reloaded.string_value(SEARCH_PICKS_JSON).unwrap()),
        vec![("REPORT".into(), r"relative\pane_only.pdf".into())]
    );
    assert_eq!(
        decode_search_picks(reloaded.string_value(SEARCH_WINDOW_PICKS_JSON).unwrap()),
        vec![("REPORT".into(), r"D:\Docs\report_z_chosen.pdf".into())]
    );

    let reopened_store = SettingsStore::new(&reloaded, settings_file);
    let mut h2 = Harness::new(reopened_store, ready_config(snap));
    let _ = h2.engine.opened(Instant::now()).unwrap();
    h2.run_until_idle();
    let _ = h2.engine.take();
    let _ = h2.engine.search("report", Instant::now());
    h2.step();
    assert_eq!(h2.engine.take().unwrap().rows[0].address(), chosen);
}

#[test]
fn unc_recent_boost_uses_the_share_as_one_ancestor() {
    let pairs = [(r"\\LOCALHOST\D$\WORK".to_owned(), 1.0)];
    let mut table = BoostTable::new(BoostTrie::from_pairs(&pairs));
    let mut corpus = oriel_search::Corpus::default();
    let mut root = oriel_search::AppendEntry::new(r"\\localhost\D$", None);
    root.flags = crate::window::search::worker::entry_flags(16);
    let child = oriel_search::AppendEntry::new("work", Some(EntryId(0)));
    corpus.append_batch([root, child]).unwrap();
    table.extend_to(&corpus);
    assert_eq!(table.get(EntryId(1)), 1.0);
}

#[test]
fn boost_table_matches_boost_for_on_every_row() {
    let dir = TestDir::new("imp019-boost-eq", "search-window");
    let (_, store) = make_store(dir.path());
    // Visited before its parent, so the parent's boost is the higher one.
    store.note_recent_folder(Path::new(r"D:\Work\Alpha"));
    store.note_recent_folder(Path::new(r"d:\work"));
    store.note_recent_folder(Path::new(r"D:\资料"));
    store.note_recent_folder(Path::new(r"D:\Work\Beta"));
    store.note_recent_file(Path::new(r"E:\Notes\pinned.txt"));

    let rows_d = [
        folder("Work"),
        inside(0, folder("Alpha")),
        inside(1, file("same.txt")),
        inside(0, folder("Beta")),
        inside(3, file("same.txt")),
        folder("Worker"),
        inside(5, file("same.txt")),
        folder("资料"),
        inside(7, file("季度.pdf")),
    ];
    let rows_e = [
        folder("Notes"),
        inside(0, file("pinned.txt")),
        inside(0, file("sibling.txt")),
    ];
    let snapshot = IndexSnapshot::synthetic_for_test(
        &[(Path::new(r"D:\"), &rows_d), (Path::new(r"E:\"), &rows_e)],
        1,
    );

    let pairs = collect_recent_boost_pairs(&store);
    let mut table = BoostTable::new(BoostTrie::from_pairs(&pairs));
    let mut corpus = oriel_search::Corpus::default();
    let mut cursor = snapshot.everything(true);
    let mut walk_rows = Vec::new();
    while let Some(batch) = cursor.next_batch(&snapshot) {
        walk_rows.extend(batch);
    }
    // Append in 2-row slices to verify incremental continuation (`extend_to`).
    for chunk in walk_rows.chunks(2) {
        let entries: Vec<_> = chunk
            .iter()
            .map(|r| {
                let mut e = oriel_search::AppendEntry::new(
                    r.name.clone(),
                    r.parent.map(|p| EntryId(p as u32)),
                );
                e.flags = crate::window::search::worker::entry_flags(r.attributes);
                e
            })
            .collect();
        corpus.append_batch(entries).unwrap();
        table.extend_to(&corpus);
    }

    for idx in 0..corpus.len() {
        let id = EntryId(idx as u32);
        let raw = corpus.entry_path(id, '\\');
        let path = if raw.len() == 2 && raw.as_bytes()[1] == b':' {
            PathBuf::from(format!("{raw}\\"))
        } else {
            PathBuf::from(&raw)
        };
        assert_eq!(
            table.get(id).to_bits(),
            boost_for(&path, &pairs).to_bits(),
            "boost mismatch at {}",
            path.display()
        );
    }
}

#[test]
fn reopen_refreshes_recent_folder_boosts() {
    let dir = TestDir::new("imp019-boost-reopen", "search-window");
    let (_, store) = make_store(dir.path());
    store.note_recent_folder(Path::new(r"D:\Alpha"));

    let rows = [
        folder("Alpha"),
        inside(0, file("same.txt")),
        folder("Beta"),
        inside(2, file("same.txt")),
    ];
    let mut h = Harness::new(store.clone(), ready_config(snapshot_of(r"D:\", &rows, 1)));
    let _ = h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    let _ = h.engine.take();

    let _ = h.engine.search("same.txt", Instant::now());
    h.step();
    assert_eq!(
        h.engine.take().unwrap().rows[0].address(),
        r"D:\Alpha\same.txt"
    );

    h.engine.closed();
    store.note_recent_folder(Path::new(r"D:\Beta"));
    let _ = h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    let _ = h.engine.take();

    let _ = h.engine.search("same.txt", Instant::now());
    h.step();
    assert_eq!(
        h.engine.take().unwrap().rows[0].address(),
        r"D:\Beta\same.txt"
    );
}

// Catalog refresh, snapshot Arc release, and idle memory eviction

#[test]
fn unchanged_content_version_after_eviction_does_not_rebuild() {
    let dir = TestDir::new("imp019-same-version", "search-window");
    let (_, store) = make_store(dir.path());
    let first_arc = snapshot_of(r"D:\Docs", &[file("doc.txt")], 7);
    let reloaded_arc = snapshot_of(r"D:\Docs", &[file("doc.txt")], 7);
    assert!(!Arc::ptr_eq(&first_arc, &reloaded_arc));

    let current = Arc::new(Mutex::new(first_arc));
    let reader = current.clone();
    let perf = PerfLog::default();
    let mut h = Harness::new(
        store,
        EngineConfig {
            indexes: IndexSource::only_main(move || Some(reader.lock().unwrap().clone())),
            status_source: Arc::new(|| ready_status(1)),
            perf_sink: perf.sink(),
            ..EngineConfig::default()
        },
    );

    let _ = h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    assert_eq!(perf.catalog_count("built"), 1);

    h.engine.closed();
    *current.lock().unwrap() = reloaded_arc;
    let _ = h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    assert_eq!(perf.catalog_count("built"), 1);
}

#[test]
fn changed_content_version_answers_from_old_catalog_until_replacement_finishes() {
    let dir = TestDir::new("imp019-swap-version", "search-window");
    let (_, store) = make_store(dir.path());
    let v1 = snapshot_of(r"D:\Docs", &[file("shared_old.txt")], 1);
    let mut v2_rows = vec![file("shared_old.txt")];
    v2_rows.extend(filler_files("pad", 1500));
    v2_rows.push(file("shared_new.txt"));
    let v2 = snapshot_of(r"D:\Docs", &v2_rows, 2);

    let current = Arc::new(Mutex::new(v1));
    let reader = current.clone();
    let perf = PerfLog::default();
    let mut h = Harness::new(
        store,
        EngineConfig {
            indexes: IndexSource::only_main(move || Some(reader.lock().unwrap().clone())),
            status_source: Arc::new(|| ready_status(1)),
            batch_budget: Duration::ZERO,
            perf_sink: perf.sink(),
            ..EngineConfig::default()
        },
    );

    let _ = h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    let _ = h.engine.take();
    assert_eq!(perf.catalog_count("built"), 1);

    // Switch to multi-batch v2, reopen, and search before replacement completes.
    h.engine.closed();
    *current.lock().unwrap() = v2;
    let _ = h.engine.opened(Instant::now()).unwrap();
    h.await_snapshot_delivery();
    let gen = h.engine.search("shared", Instant::now());

    // Step 1 answers from v1 immediately while v2 has only ingested its first batch.
    h.step();
    let old_answer = h.engine.take().unwrap();
    assert_eq!(old_answer.generation, gen);
    assert_eq!(old_answer.rows.len(), 1);
    assert_eq!(old_answer.rows[0].name, "shared_old.txt");
    assert_eq!(perf.catalog_count("built"), 1);

    // Finish remaining slices of v2 -> swaps in and re-answers `gen` once with the new file.
    h.run_until_idle();
    assert_eq!(perf.catalog_count("built"), 2);
    let new_answer = h.engine.take().unwrap();
    assert_eq!(new_answer.generation, gen);
    assert_eq!(new_answer.rows.len(), 2);
}

#[test]
fn completed_build_releases_snapshot_arc() {
    let dir = TestDir::new("imp019-drop-arc", "search-window");
    let (_, store) = make_store(dir.path());
    let snap = snapshot_of(r"D:\Arc", &[file("one.txt")], 1);
    let weak = Arc::downgrade(&snap);
    let slot = Arc::new(Mutex::new(Some(snap)));
    let reader = slot.clone();

    let mut h = Harness::new(
        store,
        EngineConfig {
            indexes: IndexSource::only_main(move || reader.lock().unwrap().clone()),
            status_source: Arc::new(|| ready_status(1)),
            ..EngineConfig::default()
        },
    );
    let _ = h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();

    *slot.lock().unwrap() = None;
    assert!(
        weak.upgrade().is_none(),
        "Catalog must drop Arc<IndexSnapshot> upon build completion"
    );
}

#[test]
fn small_catalog_is_retained_after_close() {
    let dir = TestDir::new("imp019-keep-small", "search-window");
    let (_, store) = make_store(dir.path());
    let clock = TestClock::new();
    let perf = PerfLog::default();
    let mut config = ready_config(snapshot_of(r"D:\Small", &[file("keep.txt")], 1));
    config.clock = clock.clock_fn();
    config.max_retained_bytes = 64 * 1024 * 1024;
    config.idle_release_after = Duration::from_secs(600);
    config.perf_sink = perf.sink();

    let mut h = Harness::new(store, config);
    let _ = h.engine.opened(clock.now()).unwrap();
    h.run_until_idle();
    assert_eq!(perf.catalog_count("built"), 1);

    h.engine.closed();
    h.step();
    clock.advance(Duration::from_secs(24 * 3600));
    h.step();
    assert_eq!(perf.catalog_count("released"), 0);

    let _ = h.engine.opened(clock.now()).unwrap();
    h.run_until_idle();
    assert_eq!(perf.catalog_count("built"), 1);
}

#[test]
fn large_catalog_reused_before_timeout_and_released_after_idle() {
    let dir = TestDir::new("imp019-release-large", "search-window");
    let (_, store) = make_store(dir.path());

    // 1. Reopening before the 10-minute deadline reuses the large catalog without rebuilding.
    let clock = TestClock::new();
    let perf = PerfLog::default();
    let mut config = ready_config(snapshot_of(r"D:\Large", &[file("big.txt")], 1));
    config.clock = clock.clock_fn();
    config.max_retained_bytes = 1;
    config.idle_release_after = Duration::from_secs(600);
    config.perf_sink = perf.sink();

    let mut h = Harness::new(store.clone(), config);
    let _ = h.engine.opened(clock.now()).unwrap();
    h.run_until_idle();
    assert_eq!(perf.catalog_count("built"), 1);

    h.engine.closed();
    h.step();
    clock.advance(Duration::from_secs(599));
    let _ = h.engine.opened(clock.now()).unwrap();
    h.run_until_idle();
    assert_eq!(perf.catalog_count("released"), 0);
    assert_eq!(perf.catalog_count("built"), 1);
    drop(h);

    // 2. Real background worker thread wakes via `recv_timeout` once the deadline elapses.
    let (notify_tx, notify_rx) = mpsc::channel();
    let (released_tx, released_rx) = mpsc::channel();
    let live_perf = PerfLog::default();
    let perf_delegate = live_perf.sink();
    let snap = snapshot_of(r"D:\LargeLive", &[file("big_live.txt")], 1);

    let mut engine = Engine::with_config(
        store,
        EngineConfig {
            indexes: IndexSource::only_main(move || Some(snap.clone())),
            status_source: Arc::new(|| ready_status(1)),
            max_retained_bytes: 1,
            idle_release_after: Duration::from_millis(25),
            notify: Arc::new(move || notify_tx.send(()).is_ok()),
            perf_sink: Arc::new(move |name, fields| {
                perf_delegate(name, fields);
                if name == "search_window_catalog" && fields.contains(&("event", "released")) {
                    let _ = released_tx.send(());
                }
            }),
            ..EngineConfig::default()
        },
    );

    let _ = engine.opened(Instant::now()).unwrap();
    let g1 = engine.search("big_live", Instant::now());
    let _ = wait_take(&engine, &notify_rx, g1);
    assert_eq!(live_perf.catalog_count("built"), 1);

    engine.closed();
    released_rx
        .recv_timeout(TIMEOUT)
        .expect("worker must wake on recv_timeout and release large catalog");
    assert_eq!(live_perf.catalog_count("released"), 1);

    let _ = engine.opened(Instant::now()).unwrap();
    let g2 = engine.search("big_live", Instant::now());
    let res = wait_take(&engine, &notify_rx, g2);
    assert_eq!(res.rows.len(), 1);
    assert_eq!(live_perf.catalog_count("built"), 2);
}

// Index statuses & `index_changed`

#[test]
fn missing_snapshot_reports_error_building_and_disabled_statuses() {
    let dir = TestDir::new("imp019-status-kinds", "search-window");
    let (_, store) = make_store(dir.path());
    let status = Arc::new(Mutex::new(StatusLine {
        state: "error",
        entries: 0,
    }));
    let status_reader = status.clone();

    let mut h = Harness::new(
        store,
        EngineConfig {
            indexes: IndexSource::only_main(|| None),
            status_source: Arc::new(move || *status_reader.lock().unwrap()),
            ..EngineConfig::default()
        },
    );

    for (raw, expected) in [
        (
            StatusLine {
                state: "error",
                entries: 0,
            },
            IndexStatus::Error,
        ),
        (
            StatusLine {
                state: "building",
                entries: 512,
            },
            IndexStatus::Building { entries: 512 },
        ),
        (
            StatusLine {
                state: "disabled",
                entries: 0,
            },
            IndexStatus::Disabled,
        ),
    ] {
        *status.lock().unwrap() = raw;
        let _ = h.engine.opened(Instant::now()).unwrap();
        h.run_until_idle();
        let _ = h.engine.take();

        let gen = h.engine.search("anything", Instant::now());
        h.run_until_idle();
        let res = h.engine.take().unwrap();
        assert_eq!(res.generation, gen);
        assert_eq!(res.status, expected);
        assert!(res.rows.is_empty());
        h.engine.closed();
        h.step();
    }
}

#[test]
fn index_changed_fetches_snapshot_only_when_catalog_is_missing() {
    let dir = TestDir::new("imp019-index-changed", "search-window");
    let (_, store) = make_store(dir.path());
    let status = Arc::new(Mutex::new(StatusLine {
        state: "building",
        entries: 50,
    }));
    let snap_slot: Arc<Mutex<Option<Arc<IndexSnapshot>>>> = Arc::new(Mutex::new(None));
    let snapshot_calls = Arc::new(AtomicUsize::new(0));

    let status_reader = status.clone();
    let snap_reader = snap_slot.clone();
    let calls = snapshot_calls.clone();
    let mut h = Harness::new(
        store,
        EngineConfig {
            indexes: IndexSource::only_main(move || {
                calls.fetch_add(1, Ordering::AcqRel);
                snap_reader.lock().unwrap().clone()
            }),
            status_source: Arc::new(move || *status_reader.lock().unwrap()),
            ..EngineConfig::default()
        },
    );

    let _ = h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    let _ = h.engine.take();
    assert_eq!(snapshot_calls.load(Ordering::Acquire), 1);

    // Searching while building must NOT look for a snapshot again before `index_changed`.
    let gen = h.engine.search("ready_doc", Instant::now());
    h.run_until_idle();
    assert_eq!(
        h.engine.take().unwrap().status,
        IndexStatus::Building { entries: 50 }
    );
    assert_eq!(snapshot_calls.load(Ordering::Acquire), 1);

    // Index finishes building and notifies `index_changed()`.
    *snap_slot.lock().unwrap() = Some(snapshot_of(r"D:\Ready", &[file("ready_doc.md")], 1));
    *status.lock().unwrap() = ready_status(1);
    h.engine.index_changed();
    h.run_until_idle();

    let recovered = h.engine.take().unwrap();
    assert_eq!(recovered.generation, gen);
    assert_eq!(recovered.status, IndexStatus::Ready);
    assert_eq!(recovered.rows.len(), 1);
    assert_eq!(recovered.rows[0].name, "ready_doc.md");
    assert_eq!(snapshot_calls.load(Ordering::Acquire), 2);

    // Subsequent `index_changed()` while a catalog is already active must not re-fetch.
    h.engine.index_changed();
    h.run_until_idle();
    assert_eq!(snapshot_calls.load(Ordering::Acquire), 2);
}

// Empty/whitespace recent items & `content:` queries

#[test]
fn blank_and_whitespace_queries_return_recent_items_even_when_index_disabled() {
    let dir = TestDir::new("imp019-recent-disabled", "search-window");
    let (_, store) = make_store(dir.path());
    store.note_recent_folder(Path::new(r"Z:\OfflineShare\ProjectA"));
    store.note_recent_file(Path::new(r"Z:\OfflineShare\notes.txt"));

    let mut h = Harness::new(
        store,
        EngineConfig {
            indexes: IndexSource::only_main(|| None),
            status_source: Arc::new(|| StatusLine {
                state: "disabled",
                entries: 0,
            }),
            ..EngineConfig::default()
        },
    );

    let g_open = h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    let empty_res = h.engine.take().unwrap();
    assert_eq!(empty_res.generation, g_open);
    assert_eq!(empty_res.status, IndexStatus::Disabled);
    assert_eq!(empty_res.rows.len(), 2);

    let g_spaces = h.engine.search("   \t  ", Instant::now());
    h.step();
    let spaces_res = h.engine.take().unwrap();
    assert_eq!(spaces_res.generation, g_spaces);
    assert_eq!(spaces_res.rows, empty_res.rows);
}

#[test]
fn merged_recent_items_respect_hidden_entries_and_thirty_item_cap() {
    let dir = TestDir::new("imp019-recent-merge", "search-window");
    let (_, store) = make_store(dir.path());
    store.note_recent_file(Path::new(r"D:\Docs\local_keep.txt"));
    store.note_recent_file(Path::new(r"D:\Docs\hidden_item.txt"));
    store.remove_recent_item(Path::new(r"D:\Docs\hidden_item.txt"));

    let (merge_tx, merge_rx) = mpsc::channel::<Vec<RecentItem>>();
    let merge_rx = Arc::new(Mutex::new(merge_rx));
    let rx_for_fetcher = merge_rx.clone();

    let mut h = Harness::new(
        store,
        EngineConfig {
            indexes: IndexSource::only_main(|| None),
            status_source: Arc::new(|| StatusLine {
                state: "disabled",
                entries: 0,
            }),
            recent_fetcher: Some(Arc::new(move |history, done| {
                let rx = rx_for_fetcher.clone();
                std::thread::spawn(move || {
                    let links = rx.lock().unwrap().recv_timeout(TIMEOUT).unwrap();
                    let mut combined = history.local().to_vec();
                    combined.extend(
                        links
                            .into_iter()
                            .filter(|item| history.accepts_link(&item.path, item.time)),
                    );
                    done(combined);
                });
            })),
            ..EngineConfig::default()
        },
    );

    let open_gen = h.engine.opened(Instant::now()).unwrap();
    h.step();
    let local_only = h.engine.take().unwrap();
    assert_eq!(local_only.generation, open_gen);
    assert_eq!(local_only.rows.len(), 1);
    assert_eq!(local_only.rows[0].name, "local_keep.txt");

    let mut links = vec![RecentItem {
        path: PathBuf::from(r"D:\Docs\hidden_item.txt"),
        time: 1,
        is_dir: false,
    }];
    let base_time = u64::MAX / 2;
    for i in 0..35u64 {
        links.push(RecentItem {
            path: PathBuf::from(format!(r"Z:\Remote\win_{i:02}.docx")),
            time: base_time + i,
            is_dir: i.is_multiple_of(5),
        });
    }
    merge_tx.send(links).unwrap();
    let _ = h.wake_rx.recv_timeout(TIMEOUT);
    h.step();

    let merged = h.engine.take().unwrap();
    assert_eq!(merged.generation, open_gen);
    assert_eq!(merged.rows.len(), RECENT_RESULT_LIMIT);
    assert_eq!(merged.rows[0].name, "win_34.docx");
    assert_eq!(merged.rows[1].name, "win_33.docx");
    assert!(!merged.rows.iter().any(|r| r.name == "hidden_item.txt"));
}

#[test]
fn content_queries_return_empty_without_listing_index() {
    let dir = TestDir::new("imp019-content", "search-window");
    let (_, store) = make_store(dir.path());
    let rows = [
        file("content.txt"),
        file("annual_report.pdf"),
        file("预算.xlsx"),
        file("预算_content.xlsx"),
    ];
    let mut config = ready_config(snapshot_of(r"D:\Lib", &rows, 1));
    config.system_source = Some(fast_lists(&["预算工具", "Content Viewer"]));
    let mut h = Harness::new(store, config);

    let _ = h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    let _ = h.engine.take();

    for query in [
        "content:secret",
        "annual content:secret",
        r#"CONTENT:"multi word""#,
        "content:",
        "content：",
        "content：预算",
        "预算 content：",
    ] {
        let res = everything_for(&mut h, query);
        assert!(
            res.rows.is_empty() && res.total_matches == 0,
            "unexpected hits for {query:?}"
        );
    }

    assert_eq!(everything_for(&mut h, "content.txt").rows.len(), 1);
}

// UTF-16 ranges, notification `posted` reset, and perf event privacy

#[test]
fn matched_utf16_ranges_handle_hanzi_and_surrogate_pair_emoji() {
    let dir = TestDir::new("imp019-utf16", "search-window");
    let (_, store) = make_store(dir.path());
    let rows = [
        file("😀年度报告_2026🚀.pdf"),
        file("🔥VisualStudioCode_测试.rs"),
    ];
    let mut h = Harness::new(store, ready_config(snapshot_of(r"D:\Utf16", &rows, 1)));
    let _ = h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    let _ = h.engine.take();

    for (query, expected) in [
        ("报告", vec!["报告"]),
        ("baogao", vec!["报告"]),
        ("2026", vec!["2026"]),
        ("😀", vec!["😀"]),
        ("🚀", vec!["🚀"]),
        ("报告 🚀", vec!["报告", "🚀"]),
        ("*2026🚀*", vec!["2026🚀"]),
        ("vsc", vec!["V", "S", "C"]),
    ] {
        let _ = h.engine.search(query, Instant::now());
        h.step();
        let res = h.engine.take().unwrap();
        assert_eq!(res.rows.len(), 1, "query={query}");
        let actual = utf16_substrings(&res.rows[0].name, &res.rows[0].matched_utf16);
        let expected: Vec<String> = expected.into_iter().map(str::to_owned).collect();
        assert_eq!(actual, expected, "query={query}");
    }
}

#[test]
fn a_notification_that_failed_is_tried_again_and_a_delivered_one_is_not_repeated() {
    let dir = TestDir::new("imp019-posted-reset", "search-window");
    let (_, store) = make_store(dir.path());
    let window_exists = Arc::new(AtomicBool::new(false));
    let attempts = Arc::new(AtomicUsize::new(0));

    let exists = window_exists.clone();
    let counter = attempts.clone();
    let mut config = ready_config(snapshot_of(r"D:\Notify", &[file("a.txt")], 1));
    config.notify = Arc::new(move || {
        counter.fetch_add(1, Ordering::AcqRel);
        exists.load(Ordering::Acquire)
    });
    let mut h = Harness::new(store, config);
    h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    let failed = attempts.load(Ordering::Acquire);
    assert!(failed > 0);
    let attempts_after_search = |text: &str, h: &mut Harness| {
        h.engine.search(text, Instant::now());
        h.step();
        attempts.load(Ordering::Acquire) - failed
    };

    window_exists.store(true, Ordering::Release);
    assert_eq!(attempts_after_search("a", &mut h), 1);
    // The window has been told and has not taken the results yet.
    assert_eq!(attempts_after_search("a.txt", &mut h), 1);
    h.engine.take().unwrap();
    assert_eq!(attempts_after_search("a", &mut h), 2);
}

#[test]
fn perf_events_exclude_queries_filenames_and_paths() {
    let dir = TestDir::new("imp019-perf-privacy", "search-window");
    let (_, store) = make_store(dir.path());
    store.note_recent_file(Path::new(r"D:\SecretVaultDir\PrivateRecentDoc.docx"));

    let perf = PerfLog::default();
    let clock = TestClock::new();
    let mut config = ready_config(snapshot_of(
        r"D:\SecretVaultDir",
        &[file("ConfidentialSalary_2026.xlsx")],
        1,
    ));
    config.clock = clock.clock_fn();
    config.max_retained_bytes = 1;
    config.idle_release_after = Duration::from_secs(60);
    config.perf_sink = perf.sink();

    let mut h = Harness::new(store, config);
    let _ = h.engine.opened(clock.now()).unwrap();
    h.run_until_idle();
    let _ = h.engine.take();

    let _ = h.engine.search("ConfidentialSalary", clock.now());
    h.step();
    assert_eq!(h.engine.take().unwrap().rows.len(), 1);

    h.engine.closed();
    h.step();
    clock.advance(Duration::from_secs(61));
    h.step();

    let captured = perf.all();
    assert!(perf.catalog_count("built") == 1);
    assert!(perf.catalog_count("released") == 1);
    assert!(captured.iter().any(|(n, _)| n == "search_window_query"));

    let forbidden = [
        "Confidential",
        "Salary",
        "SecretVault",
        "PrivateRecent",
        "xlsx",
        "docx",
        "D:\\",
    ];
    for (event_name, fields) in &captured {
        assert!(matches!(
            event_name.as_str(),
            "search_window_query" | "search_window_catalog"
        ));
        for (k, v) in fields {
            for secret in forbidden {
                assert!(
                    !k.to_ascii_lowercase()
                        .contains(&secret.to_ascii_lowercase())
                        && !v
                            .to_ascii_lowercase()
                            .contains(&secret.to_ascii_lowercase()),
                    "perf event {event_name} ({k}={v}) leaked {secret:?}"
                );
            }
        }
    }
}

// Programs and settings

fn program(name: &str) -> Program {
    Program {
        name: name.into(),
        app_id: name.into(),
        file: None,
        item: ItemId::desktop_for_test(),
    }
}

fn programs(names: &[&str]) -> Programs {
    Programs {
        programs: names.iter().map(|name| program(name)).collect(),
        ..Programs::default()
    }
}

fn setting(name: &str) -> Setting {
    Setting::Windows(WindowsSetting {
        name: name.into(),
        keywords: Vec::new(),
        link: format!("ms-settings:{name}"),
        glyph: None,
        is_page: true,
    })
}

/// Lists that are there at once.
fn fast_lists(program_names: &'static [&'static str]) -> SystemSource {
    SystemSource {
        programs: Arc::new(|| programs(program_names)),
        settings: Arc::new(|| vec![setting("Display")]),
    }
}

/// Lists that arrive when the test sends them.
struct SlowLists {
    programs: mpsc::Sender<Programs>,
    settings: mpsc::Sender<Vec<Setting>>,
}

fn slow_lists() -> (SlowLists, SystemSource) {
    fn sent_later<T: Send + 'static>() -> (mpsc::Sender<T>, Arc<dyn Fn() -> T + Send + Sync>) {
        let (sender, receiver) = mpsc::channel();
        let receiver = Mutex::new(receiver);
        let receive = move || receiver.lock().unwrap().recv_timeout(TIMEOUT).unwrap();
        (sender, Arc::new(receive))
    }
    let (send_programs, programs) = sent_later();
    let (send_settings, settings) = sent_later();
    let lists = SlowLists {
        programs: send_programs,
        settings: send_settings,
    };
    (lists, SystemSource { programs, settings })
}

fn names(results: &Results) -> Vec<&str> {
    results.rows.iter().map(|row| row.name.as_str()).collect()
}

fn without_index() -> EngineConfig {
    EngineConfig {
        indexes: IndexSource::only_main(|| None),
        status_source: Arc::new(|| StatusLine {
            state: "disabled",
            entries: 0,
        }),
        ..EngineConfig::default()
    }
}

#[test]
fn programs_and_settings_are_found_without_an_index() {
    let dir = TestDir::new("imp019-lists-only", "search-window");
    let (_, store) = make_store(dir.path());
    let config = EngineConfig {
        system_source: Some(fast_lists(&["Disk Cleanup"])),
        ..without_index()
    };
    let mut h = Harness::new(store, config);
    h.engine.opened(Instant::now()).unwrap();
    h.engine.search("dis", Instant::now());
    let results = h.wait_for_everything();
    assert_eq!(names(&results), ["Disk Cleanup", "Display"]);
    assert_eq!(results.status, IndexStatus::Disabled);
}

#[test]
fn files_are_shown_before_the_programs_have_arrived() {
    let dir = TestDir::new("imp019-late-programs", "search-window");
    let (_, store) = make_store(dir.path());
    let (lists, source) = slow_lists();
    let snapshot = snapshot_of(r"D:\Docs", &[file("calc.txt"), file("calc_old.txt")], 1);
    let config = EngineConfig {
        system_source: Some(source),
        ..ready_config(snapshot)
    };
    let mut h = Harness::new(store, config);
    h.engine.opened(Instant::now()).unwrap();
    h.engine.search("calc", Instant::now());
    h.run_until_idle();
    let files = h.engine.take().unwrap();
    assert_eq!(names(&files), ["calc.txt", "calc_old.txt"]);
    assert!(!files.complete && !files.first_is_settled);

    // Once programs arrive, matching programs outrank files right away.
    h.step_after(|| lists.programs.send(programs(&["Calculator"])).unwrap());
    let with_programs = h.engine.take().unwrap();
    assert_eq!(
        names(&with_programs),
        ["Calculator", "calc.txt", "calc_old.txt"]
    );
    assert!(with_programs.first_is_settled && !with_programs.complete);

    lists.settings.send(vec![setting("Calculation")]).unwrap();
    assert_eq!(
        names(&h.wait_for_everything()),
        ["Calculator", "calc.txt", "Calculation", "calc_old.txt"]
    );
}

/// The window is open, and all programs and files have arrived.
fn opened_with(
    store: SettingsStore,
    system_source: SystemSource,
    snapshot: Arc<IndexSnapshot>,
) -> Harness {
    let config = EngineConfig {
        system_source: Some(system_source),
        ..ready_config(snapshot)
    };
    let mut h = Harness::new(store, config);
    h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    let _ = h.engine.take();
    h
}

fn everything_for(h: &mut Harness, text: &str) -> Results {
    h.engine.search(text, Instant::now());
    h.wait_for_everything()
}

/// The rows for this text, in the order of the window.
pub(super) fn rows_found_by_the_engine(
    text: &str,
    program_names: &'static [&'static str],
    files: &[(&str, &[SyntheticRow])],
) -> Vec<Row> {
    let dir = TestDir::new("imp019-rows-for-pictures", "search-window");
    let (_, store) = make_store(dir.path());
    let roots: Vec<_> = files
        .iter()
        .map(|(root, rows)| (Path::new(root), *rows))
        .collect();
    let snapshot = Arc::new(IndexSnapshot::synthetic_for_test(&roots, 1));
    let mut h = opened_with(store, fast_lists(program_names), snapshot);
    everything_for(&mut h, text).rows
}

#[test]
fn a_website_comes_before_a_program_with_the_same_name() {
    let dir = TestDir::new("imp019-website-first", "search-window");
    let (_, store) = make_store(dir.path());
    let snapshot = snapshot_of(r"D:\Docs", &[file("g listary.exe")], 1);
    let mut h = opened_with(store, fast_lists(&["G Listary"]), snapshot);

    h.engine.record_pick("g listary", r"D:\Docs\g listary.exe");
    let results = everything_for(&mut h, "g listary");
    assert!(matches!(results.rows[0].target, Target::Website(_)));
    assert_eq!(names(&results)[1..], ["G Listary", "g listary.exe"]);
}

#[test]
fn a_program_with_exactly_that_name_comes_before_a_file_that_was_picked() {
    let dir = TestDir::new("imp019-exact-program", "search-window");
    let (_, store) = make_store(dir.path());
    let snapshot = snapshot_of(r"D:\Downloads", &[file("Listary-Setup.exe")], 1);
    let programs = fast_lists(&["Uninstall Listary", "Listary"]);
    let mut h = opened_with(store, programs, snapshot);

    let installer = r"D:\Downloads\Listary-Setup.exe";
    h.engine.record_pick("listary", installer);
    let results = everything_for(&mut h, "listary");
    assert_eq!(
        names(&results),
        ["Listary", "Listary-Setup.exe", "Uninstall Listary"]
    );
    assert!(results.rows[0].as_program().is_some());
}

#[test]
fn what_was_picked_comes_before_other_programs() {
    let dir = TestDir::new("imp019-picked-file", "search-window");
    let (_, store) = make_store(dir.path());
    let snapshot = snapshot_of(r"D:\Docs", &[file("wechat-notes.txt")], 1);
    let mut h = opened_with(store, fast_lists(&["WeChat", "WeChat Work"]), snapshot);

    h.engine.record_pick("wech", r"D:\Docs\wechat-notes.txt");
    assert_eq!(
        names(&everything_for(&mut h, "wech")),
        ["wechat-notes.txt", "WeChat", "WeChat Work"]
    );
}

#[test]
fn programs_come_before_files_unless_there_is_a_typing_mistake() {
    let dir = TestDir::new("imp019-programs-first", "search-window");
    let (_, store) = make_store(dir.path());
    let files = [folder("微信"), file("weixin.txt"), file("listry.txt")];
    let snapshot = snapshot_of(r"D:\Docs", &files, 1);
    let mut h = opened_with(store, fast_lists(&["企业微信", "Listary"]), snapshot);

    let results = everything_for(&mut h, "微信");
    assert_eq!(names(&results), ["企业微信", "微信"]);
    // Pinyin and its initials count as well.
    for text in ["weixin", "wx"] {
        let results = everything_for(&mut h, text);
        assert_eq!(names(&results)[0], "企业微信", "{text}");
    }
    let mistake = everything_for(&mut h, "listry");
    assert_eq!(names(&mistake), ["listry.txt", "Listary"]);
}

#[test]
fn uninstallers_come_after_programs_until_they_are_picked() {
    let dir = TestDir::new("imp019-uninstallers", "search-window");
    let (_, store) = make_store(dir.path());
    let snapshot = snapshot_of(r"D:\Folders", &[folder("微信")], 1);
    let programs = fast_lists(&[
        "卸载企业微信",
        "企业微信",
        "卸载微信输入法",
        "微信输入法",
        "卸载微信",
        "微信",
    ]);
    let mut h = opened_with(store, programs, snapshot);

    let results = everything_for(&mut h, "微信");
    assert_eq!(
        names(&results),
        [
            "微信",
            "微信输入法",
            "企业微信",
            "卸载微信",
            "卸载微信输入法",
            "卸载企业微信",
            "微信",
        ]
    );
    assert!(results.rows[0].as_program().is_some());
    assert!(results.rows[6].file().is_some_and(|file| file.is_dir));

    h.engine.record_pick("微信", &results.rows[5].address());
    assert_eq!(
        names(&everything_for(&mut h, "微信"))[..3],
        ["微信", "卸载企业微信", "微信输入法"]
    );
}

#[test]
fn an_uninstaller_is_never_the_program_with_exactly_that_name() {
    let dir = TestDir::new("imp019-uninstaller-file", "search-window");
    let (_, store) = make_store(dir.path());
    let snapshot = snapshot_of(r"D:\Docs", &[file("remove_tool.txt")], 1);
    let source = SystemSource {
        programs: Arc::new(|| Programs {
            programs: vec![Program {
                file: Some(r"C:\Tool\unins000.exe".into()),
                ..program("Remove Tool")
            }],
            ..Programs::default()
        }),
        settings: Arc::new(Vec::new),
    };
    let mut h = opened_with(store, source, snapshot);

    h.engine
        .record_pick("remove tool", r"D:\Docs\remove_tool.txt");
    assert_eq!(
        names(&everything_for(&mut h, "remove tool")),
        ["remove_tool.txt", "Remove Tool"]
    );
}

#[test]
fn settings_stay_between_files_with_exactly_that_name_and_the_others() {
    let dir = TestDir::new("imp019-settings-order", "search-window");
    let (_, store) = make_store(dir.path());
    let files = [file("display.txt"), file("display_notes.txt")];
    let snapshot = snapshot_of(r"D:\Docs", &files, 1);
    let source = SystemSource {
        programs: Arc::new(Programs::default),
        settings: Arc::new(|| vec![setting("Display settings")]),
    };
    let mut h = opened_with(store, source, snapshot);
    assert_eq!(
        names(&everything_for(&mut h, "display")),
        ["display.txt", "Display settings", "display_notes.txt"]
    );
}

#[test]
fn an_early_enter_opens_the_program_that_arrives_later() {
    let dir = TestDir::new("imp019-late-program-enter", "search-window");
    let (_, store) = make_store(dir.path());
    store.note_recent_file(Path::new(r"D:\Recent\last.txt"));
    let (lists, source) = slow_lists();
    let snapshot = snapshot_of(r"D:\Downloads", &[file("Listary-Setup.exe")], 1);
    let config = EngineConfig {
        system_source: Some(source),
        ..ready_config(snapshot)
    };
    let mut h = Harness::new(store, config);
    let _ = h.engine.opened(Instant::now()).unwrap();
    h.step();
    let recent = h.engine.take().unwrap();
    let installer = r"D:\Downloads\Listary-Setup.exe";
    h.engine.record_pick("listary", installer);

    // Enter comes while the recent files are still on the screen.
    let current = h.engine.search("listary", Instant::now());
    let mut pending = PendingAction::default();
    let action = pending.press(Action::Open, current, Some(shown(&recent)), 0);
    assert_eq!(action, None);

    // The installer was picked the last time, but better rows may still come.
    h.run_until_idle();
    let only_files = h.engine.take().unwrap();
    assert_eq!(names(&only_files), ["Listary-Setup.exe"]);
    assert!(!only_files.first_is_settled);
    assert_eq!(
        pending.results_shown(current, shown(&only_files), 0..1),
        None
    );

    let late = programs(&["Listary", "Uninstall Listary"]);
    h.step_after(|| lists.programs.send(late).unwrap());
    let with_programs = h.engine.take().unwrap();
    assert_eq!(
        names(&with_programs),
        ["Listary", "Listary-Setup.exe", "Uninstall Listary"]
    );
    assert!(with_programs.rows[0].as_program().is_some());
    assert_eq!(
        pending.results_shown(current, shown(&with_programs), 0..3),
        Some(RowAction {
            action: Action::Open,
            row: 0,
        })
    );
    lists.settings.send(Vec::new()).unwrap();
}

#[test]
fn how_long_a_list_took_is_logged_without_what_is_in_it() {
    let dir = TestDir::new("imp019-list-log", "search-window");
    let (_, store) = make_store(dir.path());
    let (lists, source) = slow_lists();
    let perf = PerfLog::default();
    let config = EngineConfig {
        system_source: Some(source),
        perf_sink: perf.sink(),
        ..without_index()
    };
    let mut h = Harness::new(store, config);
    h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    lists.programs.send(programs(&["Calculator"])).unwrap();
    lists.settings.send(vec![setting("Mouse")]).unwrap();

    let started = Instant::now();
    let logged = || {
        let events = perf.events.lock().unwrap();
        let lists = events.iter().filter(|e| e.0 == "search_window_list");
        lists.map(|e| e.1.clone()).collect::<Vec<_>>()
    };
    while logged().len() < 2 {
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(2));
    }
    for fields in logged() {
        let keys: Vec<_> = fields.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["list", "entries", "ms"]);
        assert!(["programs", "settings"].contains(&fields[0].1.as_str()));
        assert_eq!(fields[1].1, "1");
        assert!(fields[2].1.parse::<f64>().is_ok());
    }
}

/// The window before was opened for everything, so the lists may be there or on their way.
#[test]
fn a_dialog_gets_only_files_and_does_not_wait_for_programs() {
    let dir = TestDir::new("imp019-for-dialog", "search-window");
    let (_, store) = make_store(dir.path());
    let (lists, source) = slow_lists();
    let snapshot = snapshot_of(r"D:\Docs", &[file("calc.txt")], 1);
    let config = EngineConfig {
        system_source: Some(source),
        ..ready_config(snapshot)
    };
    let mut h = Harness::new(store, config);
    let mut answer = |wanted, text| {
        h.engine.opened_for(wanted, Instant::now()).unwrap();
        h.engine.search(text, Instant::now());
        h.run_until_idle();
        h.engine.take().unwrap()
    };
    assert!(!answer(Wanted::Everything, "calc").complete);
    let files = answer(Wanted::Files, "calc");
    assert_eq!(names(&files), ["calc.txt"]);
    assert!(files.complete);

    lists.programs.send(programs(&["Calculator"])).unwrap();
    lists.settings.send(vec![setting("Calculation")]).unwrap();
    assert_eq!(names(&answer(Wanted::Files, "calc")), ["calc.txt"]);
    assert!(answer(Wanted::Files, "g calc").rows.is_empty());
    assert_eq!(answer(Wanted::Everything, "g calc").rows.len(), 1);
}

#[test]
fn nothing_found_is_only_said_when_the_lists_have_arrived_or_take_too_long() {
    let dir = TestDir::new("imp019-lists-too-late", "search-window");
    let (_, store) = make_store(dir.path());
    let (lists, source) = slow_lists();
    let start = Instant::now();
    let passed_ms = Arc::new(AtomicUsize::new(0));
    let clock_ms = passed_ms.clone();
    let config = EngineConfig {
        system_source: Some(source),
        clock: Arc::new(move || {
            start + Duration::from_millis(clock_ms.load(Ordering::Acquire) as u64)
        }),
        ..without_index()
    };
    let mut h = Harness::new(store, config);
    h.engine.opened(start).unwrap();
    h.engine.search("calc", start);
    h.run_until_idle();
    assert!(h.engine.take().is_none());

    passed_ms.store(2999, Ordering::Release);
    h.step();
    assert!(h.engine.take().is_none());

    passed_ms.store(3000, Ordering::Release);
    h.step();
    let nothing = h.engine.take().unwrap();
    assert!(nothing.rows.is_empty() && nothing.complete);

    h.step_after(|| lists.programs.send(programs(&["Calculator"])).unwrap());
    assert_eq!(names(&h.engine.take().unwrap()), ["Calculator"]);
    lists.settings.send(Vec::new()).unwrap();
}

#[test]
fn recent_items_are_not_sent_again_when_the_lists_arrive() {
    let dir = TestDir::new("imp019-lists-recent", "search-window");
    let (_, store) = make_store(dir.path());
    store.note_recent_file(Path::new(r"D:\Docs\recent.pdf"));
    let (lists, source) = slow_lists();
    let config = EngineConfig {
        system_source: Some(source),
        ..without_index()
    };
    let mut h = Harness::new(store, config);
    h.engine.opened(Instant::now()).unwrap();
    h.run_until_idle();
    assert_eq!(names(&h.engine.take().unwrap()), ["recent.pdf"]);

    h.step_after(|| lists.programs.send(programs(&["Calculator"])).unwrap());
    assert!(h.engine.take().is_none());
    lists.settings.send(Vec::new()).unwrap();
}

#[test]
fn a_chosen_program_comes_first_the_next_time() {
    let dir = TestDir::new("imp019-program-pick", "search-window");
    let (_, store) = make_store(dir.path());
    let config = EngineConfig {
        system_source: Some(fast_lists(&["Paint", "Paintbrush"])),
        ..without_index()
    };
    let mut h = Harness::new(store, config);
    h.engine.opened(Instant::now()).unwrap();
    h.engine.search("pai", Instant::now());
    let results = h.wait_for_everything();
    assert_eq!(names(&results), ["Paint", "Paintbrush"]);

    h.engine.record_pick("pai", &results.rows[1].address());
    h.engine.closed();
    h.engine.opened(Instant::now()).unwrap();
    h.engine.search("pai", Instant::now());
    assert_eq!(names(&h.wait_for_everything()), ["Paintbrush", "Paint"]);
}

#[test]
fn the_lists_are_only_read_while_the_window_is_open() {
    let dir = TestDir::new("imp019-lists-when-open", "search-window");
    let (_, store) = make_store(dir.path());
    let reads = Arc::new(AtomicUsize::new(0));
    let (counter, hours) = (reads.clone(), Arc::new(AtomicUsize::new(0)));
    let (start, clock_hours) = (Instant::now(), hours.clone());
    let config = EngineConfig {
        system_source: Some(SystemSource {
            programs: Arc::new(move || {
                counter.fetch_add(1, Ordering::AcqRel);
                programs(&["Paint"])
            }),
            settings: Arc::new(Vec::new),
        }),
        clock: Arc::new(move || {
            start + Duration::from_secs(3600 * clock_hours.load(Ordering::Acquire) as u64)
        }),
        ..without_index()
    };
    let mut h = Harness::new(store, config);
    let open_and_search = |h: &mut Harness| {
        h.engine.opened(Instant::now()).unwrap();
        h.engine.search("paint", Instant::now());
        assert_eq!(names(&h.wait_for_everything()), ["Paint"]);
    };
    h.step();
    assert_eq!(reads.load(Ordering::Acquire), 0);
    open_and_search(&mut h);
    h.engine.closed();
    hours.store(1, Ordering::Release);
    h.step();
    assert_eq!(reads.load(Ordering::Acquire), 1);

    open_and_search(&mut h);
    let deadline = Instant::now() + TIMEOUT;
    while reads.load(Ordering::Acquire) < 2 {
        assert!(Instant::now() < deadline, "the old list was not renewed");
        std::thread::yield_now();
    }
}

// Websites

fn first_row(results: &Results) -> (&str, String) {
    let row = &results.rows[0];
    (&row.name, row.address().into_owned())
}

#[test]
fn a_search_on_the_web_is_there_at_once_and_stays_first() {
    let dir = TestDir::new("imp019-web", "search-window");
    let (_, store) = make_store(dir.path());
    let (lists, source) = slow_lists();
    let snapshot = snapshot_of(r"D:\Docs", &[file("g report.txt")], 1);
    let config = EngineConfig {
        system_source: Some(source),
        ..ready_config(snapshot)
    };
    let mut h = Harness::new(store, config);
    h.engine.opened(Instant::now()).unwrap();
    h.engine.search("g report", Instant::now());
    h.step();
    let expected = (
        "Search Google for “report”",
        "https://www.google.com/search?q=report".to_owned(),
    );
    let at_once = h.engine.take().unwrap();
    assert_eq!(first_row(&at_once), expected);
    assert!(at_once.first_is_settled && !at_once.complete);

    lists.programs.send(programs(&["G Report"])).unwrap();
    lists.settings.send(Vec::new()).unwrap();
    let everything = h.wait_for_everything();
    assert_eq!(first_row(&everything), expected);
    assert_eq!(names(&everything)[1..], ["G Report", "g report.txt"]);
}

#[test]
fn the_user_decides_about_searches_on_the_web() {
    let dir = TestDir::new("imp019-web-settings", "search-window");
    let (_, store) = make_store(dir.path());
    let own = r#"["d https://duckduckgo.com/?q={query}"]"#;
    store.set(KEY_SEARCH_WINDOW_WEB_JSON, own.into()).unwrap();
    let mut h = Harness::new(store.clone(), without_index());
    let mut rows_for = |text: &str| {
        h.engine.closed();
        h.engine.opened(Instant::now()).unwrap();
        h.engine.search(text, Instant::now());
        h.wait_for_everything().rows
    };
    assert_eq!(
        rows_for("d cats")[0].address(),
        "https://duckduckgo.com/?q=cats"
    );
    assert!(rows_for("g cats").is_empty());
    assert_eq!(rows_for("www.example.com").len(), 1);

    store
        .set(KEY_SEARCH_WINDOW_WEB_ENABLED, false.into())
        .unwrap();
    assert!(rows_for("d cats").is_empty());
    assert!(rows_for("www.example.com").is_empty());
}
