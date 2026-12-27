//! Speed of the search window's background search on 100k and 1M made-up entries.

use super::{
    boosts::BoostTrie,
    catalog::Catalog,
    engine::{Engine, EngineConfig, IndexSource},
    rows::Results,
    tests::clean_test_path,
};
use crate::window::index::{IndexId, StatusLine};
use oriel_core::{
    settings::{Settings, SettingsStore},
    test_root::TestDir,
};
use oriel_fs::index::{IndexConfig, IndexEvent, IndexService, IndexSnapshot, SyntheticRow};
use std::{
    fs,
    path::Path,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

fn generate_synthetic_rows(target: usize) -> Vec<SyntheticRow> {
    // Mirrors `oriel-search/examples/bench.rs`: nested folders + Chinese, English, numbers, dates,
    // and ~10% repeated common leaf names so interning and path-depth distributions stay realistic.
    let mut rows = Vec::with_capacity(target);
    let mut group = 0usize;
    let base_ticks: u64 = 133_500_000_000_000_000;
    while rows.len() < target {
        let depth = 2 + group % 7;
        let mut parent = None;
        for level in 0..depth {
            if rows.len() == target {
                break;
            }
            let folder_name = match level {
                0 => format!("project-{group:05}"),
                1 => "src".into(),
                2 => "ui".into(),
                3 => "资料".into(),
                _ => format!("module-{level}"),
            };
            let id = rows.len();
            rows.push(SyntheticRow {
                parent,
                name: folder_name,
                is_dir: true,
                hidden: false,
                size: 0,
                modified_ticks: base_ticks + (group as u64) * 10_000_000,
            });
            parent = Some(id);
        }
        let leaf_count = 120.min(target - rows.len());
        for j in 0..leaf_count {
            let i = group * 120 + j;
            let (name, is_dir) = if i.is_multiple_of(10) {
                match (i / 10) % 3 {
                    0 => ("index.js".to_owned(), false),
                    1 => ("README.md".to_owned(), false),
                    _ => ("新建文件夹".to_owned(), true),
                }
            } else {
                let year = 2020 + i % 10;
                let file_name = match i % 12 {
                    0 => format!("report-{year}-{i:07}.pdf"),
                    1 => format!("annual-report-{year}-{i:07}.docx"),
                    2 => format!("报告-{year}-{i:07}.docx"),
                    3 => format!("年度报告-{year}-{i:07}.pdf"),
                    4 => format!("Visual Studio Code-{i:07}.txt"),
                    5 => format!("main-{i:07}.rs"),
                    6 => format!("server-{i:07}.log"),
                    7 => format!("IMG-{year}-{i:07}.jpg"),
                    8 => format!("重庆-资料-{i:07}.txt"),
                    9 => format!("budget-{year}-{i:07}.xlsx"),
                    10 => format!("archive-{year}-{i:07}.zip"),
                    _ => format!("orielFolderDev-{i:07}.json"),
                };
                (file_name, false)
            };
            rows.push(SyntheticRow {
                parent,
                name,
                is_dir,
                hidden: false,
                size: if is_dir { 0 } else { 2_000_000 },
                modified_ticks: base_ticks + (i as u64) * 10_000_000,
            });
        }
        group += 1;
    }
    rows
}

fn median_and_max(mut samples: Vec<f64>) -> (f64, f64) {
    samples.sort_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    let max = *samples.last().unwrap_or(&0.0);
    (median, max)
}

const TIMEOUT: Duration = Duration::from_secs(180);
const SAMPLES_PER_QUERY: usize = 7;

/// Prints how long loading, building, reopening, and each kind of query take.
///
/// `cargo test --release -p oriel-ui --lib search_window::bench -- --ignored --nocapture`
#[test]
#[ignore = "speed measurement, run by hand"]
fn speed_with_100_thousand_entries() {
    measure(100_000);
}

#[test]
#[ignore = "speed measurement, takes minutes without --release"]
fn speed_with_1_million_entries() {
    measure(1_000_000);
}

/// The same number of files, once in a single index and once with some of them on another drive.
#[test]
#[ignore = "speed measurement, takes minutes without --release"]
fn speed_with_two_indexes() {
    const MAIN: usize = 1_000_000;
    const OTHER: usize = 100_000;
    for (what, sizes) in [("one index", &[MAIN + OTHER][..]), ("two", &[MAIN, OTHER])] {
        println!("\n== {what}: {sizes:?} entries");
        let dir = TestDir::new("imp019-bench-two", "search-window");
        let indexes = sizes.iter().zip([r"C:\", r"E:\"]).enumerate();
        let indexes = indexes.map(|(number, (&size, root))| {
            let rows = generate_synthetic_rows(size);
            let roots = [(Path::new(root), &rows[..])];
            Arc::new(IndexSnapshot::synthetic_for_test(&roots, number as u64 + 1))
        });
        let mut bench = EngineBench::start(dir.path(), indexes.collect());
        bench.measure_reopen_after_release();
        bench.measure_queries();
    }
}

fn measure(size: usize) {
    println!("\n== {size} entries");
    let dir = TestDir::new(&format!("imp019-bench-{size}"), "search-window");
    let base = clean_test_path(dir.path());
    let snapshot = measure_disk_reload(&base, size);
    measure_build(snapshot.clone());

    let mut bench = EngineBench::start(&base, vec![snapshot]);
    bench.measure_reopen_after_release();
    bench.measure_queries();
}

fn ms_since(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn megabytes(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// Saves a genuine index file and loads it the way an index that went idle is loaded.
fn measure_disk_reload(base: &Path, size: usize) -> Arc<IndexSnapshot> {
    let root = base.join("bench_root");
    fs::create_dir_all(&root).unwrap();
    let index_file = base.join("index.bin");
    let rows = generate_synthetic_rows(size);
    let file_bytes = IndexSnapshot::synthetic_for_test(&[(&root, &rows)], 1)
        .save_for_test(&index_file)
        .unwrap();
    drop(rows);

    let (state_tx, state_rx) = mpsc::channel();
    let service = IndexService::start(
        IndexConfig {
            roots: Some(vec![root]),
            excluded: Vec::new(),
            file: index_file,
            ..Default::default()
        },
        move |event| {
            if let IndexEvent::State(state) = event {
                let _ = state_tx.send(state);
            }
        },
    )
    .unwrap();
    while !state_rx.recv_timeout(TIMEOUT).unwrap().ready {}

    let started = Instant::now();
    let snapshot = service.snapshot().expect("the saved index must load");
    println!(
        "load index file ({:.1} MB): {:.1} ms",
        megabytes(file_bytes),
        ms_since(started)
    );
    service.release();
    snapshot
}

fn measure_build(snapshot: Arc<IndexSnapshot>) {
    let started = Instant::now();
    let mut catalog = Catalog::new(snapshot, false, BoostTrie::default(), started);
    catalog.ingest_slice(TIMEOUT, &Instant::now);
    assert!(catalog.is_complete());
    println!(
        "build catalog: {:.1} ms, {} entries, {:.1} MB",
        ms_since(started),
        catalog.entry_count(),
        megabytes(catalog.corpus_heap_bytes()),
    );
}

/// An engine that drops its catalog right after closing, so reopening starts from nothing.
struct EngineBench {
    engine: Engine,
    notified: mpsc::Receiver<()>,
    released: mpsc::Receiver<()>,
}

impl EngineBench {
    /// The first index is the main one.
    fn start(base: &Path, indexes: Vec<Arc<IndexSnapshot>>) -> Self {
        let store = SettingsStore::new(&Settings::default(), base.join("settings.json"));
        let (notify_tx, notified) = mpsc::channel();
        let (released_tx, released) = mpsc::channel();
        let ids: Vec<_> = (0..indexes.len()).map(IndexId).collect();
        let config = EngineConfig {
            indexes: IndexSource {
                ids: Arc::new(move || ids.clone()),
                snapshot: Arc::new(move |id| Some(indexes[id.0].clone())),
            },
            status_source: Arc::new(|| StatusLine {
                state: "ready",
                entries: 1,
            }),
            max_retained_bytes: 1,
            idle_release_after: Duration::from_millis(20),
            notify: Arc::new(move || notify_tx.send(()).is_ok()),
            perf_sink: Arc::new(move |name, fields| {
                if name == "search_window_catalog" && fields.contains(&("event", "released")) {
                    let _ = released_tx.send(());
                }
            }),
            ..EngineConfig::default()
        };
        Self {
            engine: Engine::with_config(store, config),
            notified,
            released,
        }
    }

    fn next_answer(&self, generation: u64) -> Results {
        loop {
            self.notified.recv_timeout(TIMEOUT).unwrap();
            if let Some(results) = self.engine.take() {
                if results.generation == generation {
                    return results;
                }
            }
        }
    }

    fn final_answer(&self, generation: u64) -> Results {
        loop {
            let results = self.next_answer(generation);
            if results.complete {
                return results;
            }
        }
    }

    fn measure_reopen_after_release(&mut self) {
        self.engine.opened(Instant::now()).unwrap();
        self.final_answer(self.engine.search("report", Instant::now()));
        self.engine.closed();
        self.released.recv_timeout(TIMEOUT).unwrap();

        let started = Instant::now();
        self.engine.opened(started).unwrap();
        let generation = self.engine.search("report", started);
        let first = self.next_answer(generation);
        let first_ms = ms_since(started);
        if !first.complete {
            self.final_answer(generation);
        }
        println!(
            "reopen after release: first results {first_ms:.1} ms (budget 200 ms), all results {:.1} ms",
            ms_since(started)
        );
    }

    fn measure_queries(&self) {
        println!(
            "{:<18} {:<14} {:>10} {:>10} {:>10}",
            "kind", "query", "median ms", "max ms", "matches"
        );
        for (kind, query) in [
            ("one letter", "r"),
            ("two letters", "re"),
            ("two hanzi", "报告"),
            ("pinyin initials", "ndbg"),
            ("acronym", "vsc"),
            ("common word", "report"),
            ("folder only", "folder:资料"),
            ("wildcard", "*.pdf"),
        ] {
            let mut samples = Vec::with_capacity(SAMPLES_PER_QUERY);
            let mut matches = 0;
            for _ in 0..SAMPLES_PER_QUERY {
                // A repeated query is answered from the previous one, so search something else first.
                self.final_answer(self.engine.search("__bench_reset__", Instant::now()));
                let started = Instant::now();
                matches = self
                    .final_answer(self.engine.search(query, started))
                    .total_matches;
                samples.push(ms_since(started));
            }
            let (median, max) = median_and_max(samples);
            println!("{kind:<18} {query:<14} {median:>10.1} {max:>10.1} {matches:>10}");
        }
    }
}
