//! UI-thread `Engine` handle, configuration, and shared inbox/outbox state.

use super::{
    commands::ProgramFiles,
    rows::Results,
    suggestions::{self, Reply, Source},
    system_items::{SystemList, SystemSource},
    worker::Worker,
    INGEST_SLICE, LARGE_CORPUS_IDLE_RELEASE, RETAINED_CORPUS_MAX_BYTES, WM_SEARCH_WINDOW_RESULTS,
};
use crate::strings::Strings;
use crate::window::{
    hub::{self, hub_event},
    index::{self, IndexId, StatusLine},
    platform,
};
use oriel_core::settings::{RecentItem, RecentItems, SettingsStore};
use oriel_fs::index::IndexSnapshot;
use oriel_shell::{find_program, suggestions::CancelToken};
use std::{
    cell::RefCell,
    collections::VecDeque,
    io,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use windows::Win32::Foundation::HWND;

pub(super) const MAX_QUEUED_PICKS: usize = 256;

/// The indexes to search. Tests put their own in place of those of this computer.
#[derive(Clone)]
pub(super) struct IndexSource {
    pub ids: Arc<dyn Fn() -> Vec<IndexId> + Send + Sync>,
    /// Can wait for the disk.
    pub snapshot: Arc<dyn Fn(IndexId) -> Option<Arc<IndexSnapshot>> + Send + Sync>,
}

pub(super) type StatusSource = Arc<dyn Fn() -> StatusLine + Send + Sync>;
pub(super) type ClockFn = Arc<dyn Fn() -> Instant + Send + Sync>;
pub(super) type RecentFetcher =
    Arc<dyn Fn(RecentItems, Box<dyn FnOnce(Vec<RecentItem>) + Send>) + Send + Sync>;
/// Finds what starts for the name of a program.
pub(super) type ProgramFinder = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;
pub(super) type FolderSource = Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>;
/// Returns `true` when the wake notification was delivered to its target.
pub(super) type NotifyFn = Arc<dyn Fn() -> bool + Send + Sync>;
pub(super) type PerfSink = Arc<dyn Fn(&str, &[(&str, &str)]) + Send + Sync>;

#[derive(Clone)]
pub(super) struct EngineConfig {
    pub indexes: IndexSource,
    pub status_source: StatusSource,
    pub clock: ClockFn,
    pub max_retained_bytes: usize,
    pub idle_release_after: Duration,
    pub batch_budget: Duration,
    pub recent_fetcher: Option<RecentFetcher>,
    /// Programs and settings. Without it the search finds only files.
    pub system_source: Option<SystemSource>,
    pub suggestion_source: Option<Source>,
    pub program_finder: ProgramFinder,
    /// The folder that is open in the main window. `None` if there is no such window, or
    /// if it shows something else.
    pub open_folder: FolderSource,
    pub notify: NotifyFn,
    pub perf_sink: PerfSink,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            indexes: IndexSource {
                ids: Arc::new(index::ids),
                snapshot: Arc::new(index::snapshot_of),
            },
            status_source: Arc::new(index::status_line),
            clock: Arc::new(Instant::now),
            max_retained_bytes: RETAINED_CORPUS_MAX_BYTES,
            idle_release_after: LARGE_CORPUS_IDLE_RELEASE,
            batch_budget: INGEST_SLICE,
            recent_fetcher: None,
            system_source: None,
            suggestion_source: None,
            program_finder: Arc::new(|_| None),
            open_folder: Arc::new(|| None),
            notify: Arc::new(|| false),
            perf_sink: Arc::new(hub_event),
        }
    }
}

impl EngineConfig {
    fn for_window(window: Arc<AtomicIsize>) -> Self {
        Self {
            notify: Arc::new(move || {
                let raw = window.load(Ordering::Acquire);
                raw != 0 && platform::post(HWND(raw as *mut _), WM_SEARCH_WINDOW_RESULTS).is_ok()
            }),
            system_source: Some(SystemSource::of_this_computer()),
            suggestion_source: Some(Arc::new(suggestions::online)),
            program_finder: Arc::new(find_program),
            open_folder: Arc::new(hub::last_folder),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PickRecord {
    pub query: String,
    /// The address of the row that the user chose.
    pub address: String,
}

#[derive(Clone)]
pub(super) struct QueryRequest {
    pub suggestions: Option<CancelToken>,
    pub generation: u64,
    pub text: String,
    pub started: Instant,
}

/// What the user can do something with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Wanted {
    #[default]
    Everything,
    /// An open or save dialog has no use for programs, settings and websites.
    Files,
}

pub(super) enum LifecycleEvent {
    Opened {
        /// In the language of the window, which only its own thread knows.
        strings: &'static Strings,
        wanted: Wanted,
    },
    Closed(Instant),
}

pub(super) struct LoadedSnapshot {
    pub id: IndexId,
    pub lifetime: std::sync::Weak<()>,
    pub snapshot: Option<Arc<IndexSnapshot>>,
    pub status: StatusLine,
}

#[derive(Default)]
pub(super) struct Inbox {
    pub lifecycle: VecDeque<LifecycleEvent>,
    pub index_changed: bool,
    pub settings_changed: bool,
    pub query: Option<QueryRequest>,
    pub suggestions: Option<Reply>,
    pub picks: VecDeque<PickRecord>,
    pub merged_recent: Option<(u64, Vec<RecentItem>)>,
    pub loaded_snapshots: Vec<LoadedSnapshot>,
    pub system_lists: Vec<SystemList>,
    pub program_files: Option<ProgramFiles>,
}

#[derive(Default)]
pub(super) struct Shared {
    pub inbox: Mutex<Inbox>,
    pub outbox: Mutex<Option<Results>>,
    /// Of the user's commands and actions, from the last time somebody has looked.
    pub program_files: Mutex<Arc<ProgramFiles>>,
    pub posted: AtomicBool,
    pub quit: AtomicBool,
}

/// UI-thread handle to the global search window's background worker.
/// None of its methods wait on I/O, long locks, or `JoinHandle::join`.
pub(super) struct Engine {
    store: SettingsStore,
    config: EngineConfig,
    shared: Arc<Shared>,
    wake: Option<mpsc::SyncSender<()>>,
    next_generation: AtomicU64,
    // Invalidate a request at the edit, even while the worker is searching a large index.
    suggestions: RefCell<Option<CancelToken>>,
}

impl Engine {
    /// Nothing starts here; the thread is created by the first `opened`.
    pub fn new(store: SettingsStore, window: Arc<AtomicIsize>) -> Self {
        Self::with_config(store, EngineConfig::for_window(window))
    }

    pub(super) fn with_config(store: SettingsStore, config: EngineConfig) -> Self {
        Self {
            store,
            config,
            shared: Arc::default(),
            wake: None,
            next_generation: AtomicU64::new(0),
            suggestions: RefCell::default(),
        }
    }

    /// The window is shown: refreshes recent items/boosts and submits an empty-text search,
    /// returning the generation that the initial `Results` will carry.
    pub fn opened_for(&mut self, wanted: Wanted, started: Instant) -> io::Result<u64> {
        if self.wake.is_none() {
            let (tx, rx) = mpsc::sync_channel(1);
            let worker = Worker::new(
                self.shared.clone(),
                self.store.clone(),
                self.config.clone(),
                tx.clone(),
            );
            std::thread::Builder::new()
                .name("oriel-search-window".into())
                .spawn(move || worker.run(rx))?;
            self.wake = Some(tx);
        }
        let generation = self.allocate_generation();
        let mut inbox = self.shared.inbox.lock().unwrap_or_else(|e| e.into_inner());
        inbox.lifecycle.push_back(LifecycleEvent::Opened {
            strings: platform::strings(),
            wanted,
        });
        inbox.query = Some(QueryRequest {
            suggestions: None,
            generation,
            text: String::new(),
            started,
        });
        drop(inbox);
        self.wake();
        Ok(generation)
    }

    /// The window is hidden: a large catalog is released after `LARGE_CORPUS_IDLE_RELEASE`.
    pub fn closed(&self) {
        self.cancel_suggestions();
        if self.wake.is_none() {
            return;
        }
        let now = (self.config.clock)();
        let mut inbox = self.shared.inbox.lock().unwrap_or_else(|e| e.into_inner());
        inbox.lifecycle.push_back(LifecycleEvent::Closed(now));
        drop(inbox);
        self.wake();
    }

    pub fn edit(&self, text: &str, started: Instant, composing: bool) -> u64 {
        if composing {
            self.search_locally(text, started)
        } else {
            self.search(text, started)
        }
    }

    pub fn search(&self, text: &str, started: Instant) -> u64 {
        let eligible =
            self.config.suggestion_source.is_some() && text.contains(char::is_whitespace);
        self.submit(text, started, eligible.then(CancelToken::new))
    }

    /// Refreshing after an action must not submit the same words to the site again.
    pub fn search_locally(&self, text: &str, started: Instant) -> u64 {
        self.submit(text, started, None)
    }

    fn submit(&self, text: &str, started: Instant, suggestions: Option<CancelToken>) -> u64 {
        self.cancel_suggestions();
        self.suggestions.replace(suggestions.clone());
        let generation = self.allocate_generation();
        let mut inbox = self.shared.inbox.lock().unwrap_or_else(|e| e.into_inner());
        inbox.query = Some(QueryRequest {
            suggestions,
            generation,
            text: text.to_owned(),
            started,
        });
        drop(inbox);
        self.wake();
        generation
    }

    fn cancel_suggestions(&self) {
        if let Some(cancel) = self.suggestions.take() {
            cancel.cancel();
        }
    }

    /// `address` is the one of the row that the user chose.
    pub fn record_pick(&self, query: &str, address: &str) {
        let query = normalize_pick_query(query);
        let address = pick_key(address);
        if query.is_empty() || address.is_empty() {
            return;
        }
        let mut inbox = self.shared.inbox.lock().unwrap_or_else(|e| e.into_inner());
        if inbox.picks.len() == MAX_QUEUED_PICKS {
            inbox.picks.pop_front();
        }
        inbox.picks.push_back(PickRecord { query, address });
        drop(inbox);
        self.wake();
    }

    pub fn program_files(&self) -> Arc<ProgramFiles> {
        let files = self.shared.program_files.lock();
        files.unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn settings_changed(&self) {
        let settings = self.store.snapshot();
        if !settings.search_window_suggestions_enabled() || !settings.search_window_web_enabled() {
            self.cancel_suggestions();
        }
        let mut inbox = self.shared.inbox.lock().unwrap_or_else(|e| e.into_inner());
        inbox.settings_changed = true;
        drop(inbox);
        self.wake();
    }

    pub fn index_changed(&self) {
        if self.wake.is_none() {
            return;
        }
        let mut inbox = self.shared.inbox.lock().unwrap_or_else(|e| e.into_inner());
        inbox.index_changed = true;
        drop(inbox);
        self.wake();
    }

    /// Latest results, replacing any that were not taken.
    pub fn take(&self) -> Option<Results> {
        let mut outbox = self.shared.outbox.lock().unwrap_or_else(|e| e.into_inner());
        self.shared.posted.store(false, Ordering::Release);
        let mut results = outbox.take()?;
        drop(outbox);
        // A reply can already be published when an edit or a settings change
        // cancels it. It must not reappear while the next local search runs.
        if results.generation != self.next_generation.load(Ordering::Relaxed)
            || self.suggestions.borrow().is_none()
        {
            results.remove_suggestions();
        }
        Some(results)
    }

    fn allocate_generation(&self) -> u64 {
        self.next_generation.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn wake(&self) {
        if let Some(tx) = &self.wake {
            let _ = tx.try_send(());
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.cancel_suggestions();
        // `Worker` keeps its own sender for async callbacks, so set `quit` and wake it once.
        self.shared.quit.store(true, Ordering::Release);
        self.wake();
    }
}

pub(super) use crate::window::search::scope::{normalize_pick_query, pick_key};

#[cfg(test)]
impl IndexSource {
    pub(super) fn only_main(
        snapshot: impl Fn() -> Option<Arc<IndexSnapshot>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            ids: Arc::new(|| vec![IndexId::MAIN]),
            snapshot: Arc::new(move |_| snapshot()),
        }
    }
}

#[cfg(test)]
impl Engine {
    pub(super) fn opened(&mut self, started: Instant) -> io::Result<u64> {
        self.opened_for(Wanted::Everything, started)
    }

    /// Pair an `Engine` and `Worker` without spawning the worker thread so tests can advance
    /// one turn at a time on the test thread.
    pub(super) fn manual(
        store: SettingsStore,
        config: EngineConfig,
    ) -> (Self, Worker, mpsc::Receiver<()>) {
        let (tx, rx) = mpsc::sync_channel(1);
        let shared: Arc<Shared> = Arc::default();
        let worker = Worker::new(shared.clone(), store.clone(), config.clone(), tx.clone());
        let engine = Self {
            store,
            config,
            shared,
            wake: Some(tx),
            next_generation: AtomicU64::new(0),
            suggestions: RefCell::default(),
        };
        (engine, worker, rx)
    }
}
