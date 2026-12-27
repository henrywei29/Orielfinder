//! Background worker loop for the global search window.

use super::{
    boosts::BoostTrie,
    catalog::{Catalog, CatalogKey},
    engine::{
        EngineConfig, Inbox, LifecycleEvent, LoadedSnapshot, PickRecord, QueryRequest, Shared,
        MAX_QUEUED_PICKS,
    },
    recent::{is_blank_query, local_recent_rows, rows_from_recent_items},
    rows::{IndexStatus, Results, Row},
    PUBLISH_INTERVAL,
};
use crate::window::{index::StatusLine, search::worker::now as current_local_time};
use oriel_core::settings::{
    decode_search_picks, RecentItem, SettingsStore, SEARCH_WINDOW_PICKS_JSON,
};
use oriel_fs::index::IndexSnapshot;
use oriel_search::{Picks, SearchResult};
use oriel_shell::home::HomeService;
use std::{
    collections::VecDeque,
    sync::{atomic::Ordering, mpsc, Arc},
    time::{Duration, Instant},
};

const SHOW_HIDDEN_KEY: &str = "showHiddenFiles";

pub(super) struct Worker {
    shared: Arc<Shared>,
    store: SettingsStore,
    config: EngineConfig,
    wake_tx: mpsc::SyncSender<()>,
    home_service: Option<HomeService>,
    is_open: bool,
    closed_at: Option<Instant>,
    snapshot_loading: bool,
    snapshot_reload_queued: bool,
    picks: Picks,
    picks_loaded: bool,
    pending_pick_saves: VecDeque<PickRecord>,
    recent_rows: Vec<Row>,
    last_status: StatusLine,
    active_catalog: Option<Catalog>,
    replacement_catalog: Option<Catalog>,
    current_query: Option<QueryRequest>,
    query_dirty: bool,
    query_is_keystroke: bool,
    /// When the catalog being built last answered a query; `None` until it first does.
    published_at: Option<Instant>,
    pinned_query: String,
    pinned_first: Option<SearchResult>,
}

impl Worker {
    pub(super) fn new(
        shared: Arc<Shared>,
        store: SettingsStore,
        config: EngineConfig,
        wake_tx: mpsc::SyncSender<()>,
    ) -> Self {
        Self {
            shared,
            store,
            config,
            wake_tx,
            home_service: None,
            is_open: false,
            closed_at: None,
            snapshot_loading: false,
            snapshot_reload_queued: false,
            picks: Picks::default(),
            picks_loaded: false,
            pending_pick_saves: VecDeque::new(),
            recent_rows: Vec::new(),
            last_status: StatusLine {
                state: "idle",
                entries: 0,
            },
            active_catalog: None,
            replacement_catalog: None,
            current_query: None,
            query_dirty: false,
            query_is_keystroke: false,
            published_at: None,
            pinned_query: String::new(),
            pinned_first: None,
        }
    }

    pub(super) fn run(mut self, rx: mpsc::Receiver<()>) {
        while !self.should_quit() {
            self.process_inbox();
            self.advance_one_step();
            if !self.has_background_work() && !self.sleep_until_woken(&rx) {
                break;
            }
        }
        self.shutdown();
    }

    pub(super) fn process_inbox(&mut self) {
        self.release_large_catalog_if_due();
        let inbox = self.take_inbox();

        if !inbox.picks.is_empty() {
            self.apply_picks(inbox.picks);
            if !inbox.lifecycle.is_empty() {
                self.flush_pending_picks();
            }
        }

        for event in inbox.lifecycle {
            match event {
                LifecycleEvent::Opened => self.handle_opened(),
                LifecycleEvent::Closed(closed_at) => self.handle_closed(closed_at),
            }
        }

        if let Some(loaded) = inbox.loaded_snapshot {
            self.handle_loaded_snapshot(loaded);
        }

        if inbox.index_changed {
            self.handle_index_changed();
        }

        if let Some((generation, items)) = inbox.merged_recent {
            self.handle_merged_recent(generation, items);
        }

        if let Some(request) = inbox.query {
            self.accept_query(request);
        }
    }

    pub(super) fn advance_one_step(&mut self) {
        if self.active_catalog_is_building() {
            if self.query_is_keystroke {
                self.answer_current_query();
            }
            self.ingest_active_slice();
            if !inbox_has_newer_query(&self.shared) {
                self.answer_current_query();
            }
        } else {
            self.answer_current_query();
            self.ingest_replacement_slice();
        }
        self.flush_pending_picks();
    }

    pub(super) fn has_background_work(&self) -> bool {
        self.should_answer_now()
            || self.active_catalog_is_building()
            || self.replacement_catalog.is_some()
    }

    fn sleep_until_woken(&self, rx: &mpsc::Receiver<()>) -> bool {
        match self.release_deadline() {
            Some(deadline) => {
                let wait = deadline.saturating_duration_since((self.config.clock)());
                !matches!(
                    rx.recv_timeout(wait),
                    Err(mpsc::RecvTimeoutError::Disconnected)
                )
            }
            None => rx.recv().is_ok(),
        }
    }

    fn shutdown(&mut self) {
        self.active_catalog = None;
        self.replacement_catalog = None;
        if let Some(home) = self.home_service.take() {
            home.shutdown(Duration::from_millis(50));
        }
    }

    fn should_quit(&self) -> bool {
        self.shared.quit.load(Ordering::Acquire)
    }

    fn take_inbox(&self) -> Inbox {
        let mut inbox = self.shared.inbox.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *inbox)
    }

    fn active_catalog_is_building(&self) -> bool {
        self.active_catalog
            .as_ref()
            .is_some_and(|cat| !cat.is_complete())
    }

    fn apply_picks(&mut self, picks: VecDeque<PickRecord>) {
        if !self.picks_loaded {
            self.reload_picks_from_store();
        }
        for record in &picks {
            self.picks.record(&record.query, record.path.clone());
        }
        self.pending_pick_saves.extend(picks);
        self.reanswer_query();
    }

    fn reload_picks_from_store(&mut self) {
        let settings = self.store.snapshot();
        let entries = decode_search_picks(
            settings
                .string_value(SEARCH_WINDOW_PICKS_JSON)
                .unwrap_or("[]"),
        );
        self.picks = Picks::from_entries(MAX_QUEUED_PICKS, entries);
        self.picks_loaded = true;
    }

    fn flush_pending_picks(&mut self) {
        while let Some(record) = self.pending_pick_saves.pop_front() {
            let _ = self
                .store
                .save_search_window_pick(&record.query, &record.path);
        }
    }

    fn handle_opened(&mut self) {
        self.is_open = true;
        self.closed_at = None;
        self.forget_query();

        self.reload_picks_from_store();
        let boost_trie = BoostTrie::from_store(&self.store);
        self.recent_rows = local_recent_rows(&self.store);
        self.request_merged_recent();

        if let Some(active) = self.active_catalog.as_mut() {
            active.recompute_boosts(boost_trie);
        }

        self.last_status = (self.config.status_source)();
        if self.last_status.state == "disabled" {
            self.release_catalogs();
            self.snapshot_reload_queued = false;
        } else {
            self.request_snapshot();
        }
    }

    fn handle_closed(&mut self, closed_at: Instant) {
        self.is_open = false;
        self.closed_at = Some(closed_at);
        self.snapshot_reload_queued = false;
        self.forget_query();
    }

    fn forget_query(&mut self) {
        self.current_query = None;
        self.pinned_query.clear();
        self.pinned_first = None;
        self.mark_query_answered();
    }

    fn mark_query_answered(&mut self) {
        self.query_dirty = false;
        self.query_is_keystroke = false;
    }

    /// Answer the current query again because something it depends on has changed.
    fn reanswer_query(&mut self) {
        self.query_dirty = self.current_query.is_some();
    }

    /// The catalog has changed. Recent items do not come from it, so they stay as they are.
    fn reanswer_text_query(&mut self) {
        if !self.shows_recent_items() {
            self.reanswer_query();
        }
    }

    fn shows_recent_items(&self) -> bool {
        self.current_query
            .as_ref()
            .is_some_and(|query| is_blank_query(&query.text))
    }

    fn handle_index_changed(&mut self) {
        // Never rebuild a usable catalog while open; only retry when none is available yet.
        if !self.is_open || self.active_catalog.is_some() {
            return;
        }
        self.last_status = (self.config.status_source)();
        if self.last_status.state == "disabled" {
            self.reanswer_query();
        } else {
            self.request_snapshot();
        }
    }

    /// Fetch the index snapshot on a short-lived helper thread so an evicted disk reload
    /// (seconds on a million-entry index) never stalls queries against an existing catalog.
    fn request_snapshot(&mut self) {
        if self.snapshot_loading {
            self.snapshot_reload_queued = true;
            return;
        }
        self.snapshot_loading = true;
        self.snapshot_reload_queued = false;

        let snapshot_source = self.config.snapshot_source.clone();
        let status_source = self.config.status_source.clone();
        let shared = self.shared.clone();
        let wake = self.wake_tx.clone();
        if std::thread::Builder::new()
            .name("oriel-search-snapshot".into())
            .spawn(move || {
                let snapshot = snapshot_source();
                let status = status_source();
                let mut inbox = shared.inbox.lock().unwrap_or_else(|e| e.into_inner());
                inbox.loaded_snapshot = Some(LoadedSnapshot { snapshot, status });
                drop(inbox);
                let _ = wake.try_send(());
            })
            .is_err()
        {
            self.snapshot_loading = false;
            self.last_status = (self.config.status_source)();
            self.reanswer_query();
        }
    }

    fn handle_loaded_snapshot(&mut self, loaded: LoadedSnapshot) {
        let status_before = self.current_status();
        self.snapshot_loading = false;
        self.last_status = loaded.status;

        if !self.is_open {
            self.snapshot_reload_queued = false;
            return;
        }

        if loaded.status.state == "disabled" {
            self.release_catalogs();
            self.snapshot_reload_queued = false;
        } else if let Some(snapshot) = loaded.snapshot {
            self.apply_loaded_snapshot(snapshot);
        }

        if std::mem::take(&mut self.snapshot_reload_queued) && self.last_status.state != "disabled"
        {
            self.request_snapshot();
        }

        if self.current_status() != status_before {
            self.reanswer_query();
        } else {
            self.reanswer_text_query();
        }
    }

    fn apply_loaded_snapshot(&mut self, snapshot: Arc<IndexSnapshot>) {
        let show_hidden = self
            .store
            .snapshot()
            .bool_value(SHOW_HIDDEN_KEY)
            .unwrap_or(false);
        let want_key = CatalogKey {
            content_version: snapshot.content_version(),
            show_hidden,
        };
        let boost_trie = BoostTrie::from_store(&self.store);

        match &self.active_catalog {
            None => self.begin_active_catalog(snapshot, show_hidden, boost_trie),
            Some(active) if active.key() == want_key => {
                self.replacement_catalog = None;
            }
            Some(_) => {
                let already_building_same = self
                    .replacement_catalog
                    .as_ref()
                    .is_some_and(|rep| rep.key() == want_key);
                if !already_building_same {
                    let started_at = (self.config.clock)();
                    self.replacement_catalog =
                        Some(Catalog::new(snapshot, show_hidden, boost_trie, started_at));
                }
            }
        }
    }

    fn begin_active_catalog(
        &mut self,
        snapshot: Arc<IndexSnapshot>,
        show_hidden: bool,
        boost_trie: BoostTrie,
    ) {
        let started_at = (self.config.clock)();
        self.active_catalog = Some(Catalog::new(snapshot, show_hidden, boost_trie, started_at));
        self.replacement_catalog = None;
        self.published_at = None;
        self.pinned_first = None;
    }

    fn request_merged_recent(&mut self) {
        let generation = self.store.recent_items_generation();
        let history = self.store.recent_items();
        let shared = self.shared.clone();
        let wake = self.wake_tx.clone();
        let callback = Box::new(move |items: Vec<RecentItem>| {
            let mut inbox = shared.inbox.lock().unwrap_or_else(|e| e.into_inner());
            inbox.merged_recent = Some((generation, items));
            drop(inbox);
            let _ = wake.try_send(());
        });

        if let Some(fetcher) = &self.config.recent_fetcher {
            fetcher(history, callback);
        } else {
            let service = self
                .home_service
                .get_or_insert_with(|| HomeService::drives_only(|| {}));
            service.request_recent(history, callback);
        }
    }

    fn handle_merged_recent(&mut self, generation: u64, items: Vec<RecentItem>) {
        if self.store.recent_items_generation() != generation {
            return;
        }
        let merged_rows = rows_from_recent_items(items);
        if merged_rows == self.recent_rows {
            return;
        }
        self.recent_rows = merged_rows;
        if self.shows_recent_items() {
            self.reanswer_query();
        }
    }

    fn accept_query(&mut self, request: QueryRequest) {
        if !self.picks_loaded {
            self.reload_picks_from_store();
        }
        if request.text != self.pinned_query {
            self.pinned_query.clone_from(&request.text);
            self.pinned_first = None;
        }
        if is_blank_query(&request.text) && self.recent_rows.is_empty() {
            self.recent_rows = local_recent_rows(&self.store);
        }
        self.current_query = Some(request);
        self.query_dirty = true;
        self.query_is_keystroke = true;
    }

    fn ingest_active_slice(&mut self) {
        let clock = self.config.clock.clone();
        let budget = self.config.batch_budget;
        let Some(catalog) = self.active_catalog.as_mut() else {
            return;
        };
        catalog.ingest_slice(budget, &*clock);
        if catalog.is_complete() {
            let entries = catalog.entry_count();
            let ms = catalog.build_elapsed_ms(clock());
            let bytes = catalog.corpus_heap_bytes();
            self.record_catalog_event("built", entries, ms, bytes);
        }
        self.reanswer_text_query();
    }

    fn ingest_replacement_slice(&mut self) {
        let Some(mut replacement) = self.replacement_catalog.take() else {
            return;
        };
        replacement.ingest_slice(self.config.batch_budget, &*self.config.clock);
        if !replacement.is_complete() {
            self.replacement_catalog = Some(replacement);
            return;
        }
        let now = (self.config.clock)();
        self.record_catalog_event(
            "built",
            replacement.entry_count(),
            replacement.build_elapsed_ms(now),
            replacement.corpus_heap_bytes(),
        );
        self.active_catalog = Some(replacement);
        self.pinned_first = None;
        self.reanswer_text_query();
        self.answer_current_query();
    }

    fn should_answer_now(&self) -> bool {
        if !self.query_dirty {
            return false;
        }
        let Some(request) = &self.current_query else {
            return false;
        };
        if is_blank_query(&request.text) {
            return true;
        }
        match &self.active_catalog {
            // The snapshot on its way may bring one: wait instead of flashing "unavailable".
            None => !self.snapshot_loading,
            Some(catalog) if catalog.is_complete() => true,
            Some(catalog) => {
                if catalog.entry_count() == 0 {
                    return false;
                }
                let now = (self.config.clock)();
                let interval_due = self
                    .published_at
                    .is_none_or(|last| now.saturating_duration_since(last) >= PUBLISH_INTERVAL);
                self.query_is_keystroke || interval_due
            }
        }
    }

    fn answer_current_query(&mut self) {
        if !self.should_answer_now() {
            return;
        }
        let Some(request) = self.current_query.clone() else {
            return;
        };
        if is_blank_query(&request.text) {
            self.answer_with_recent_items(request);
        } else if self.active_catalog.is_some() {
            self.answer_from_catalog(request);
        } else {
            self.answer_unavailable(request);
        }
    }

    fn answer_with_recent_items(&mut self, request: QueryRequest) {
        self.mark_query_answered();
        let results = Results::recent(
            request.generation,
            request.text,
            self.recent_rows.clone(),
            self.current_status(),
            self.elapsed_ms_since(request.started),
        );
        self.publish(results, 0, "recent");
    }

    fn answer_unavailable(&mut self, request: QueryRequest) {
        self.mark_query_answered();
        self.last_status = (self.config.status_source)();
        let results = Results::unavailable(
            request.generation,
            request.text,
            self.current_status(),
            self.elapsed_ms_since(request.started),
        );
        self.publish(results, 0, "unavailable");
    }

    /// Leaves the query unanswered when newer input arrives while it is being evaluated.
    fn answer_from_catalog(&mut self, request: QueryRequest) {
        let Some(catalog) = self.active_catalog.as_mut() else {
            return;
        };
        let Some(evaluation) = catalog.evaluate(
            &request.text,
            current_local_time(),
            &self.picks,
            self.pinned_first,
            || inbox_has_newer_query(&self.shared),
        ) else {
            return;
        };
        let entries = catalog.entry_count();
        let complete = catalog.is_complete();

        self.mark_query_answered();
        self.pinned_first = evaluation.pinned;
        self.published_at = Some((self.config.clock)());
        let elapsed_ms = self.elapsed_ms_since(request.started);
        let results = Results::indexed(
            request.generation,
            request.text,
            evaluation,
            complete,
            elapsed_ms,
        );
        self.publish(results, entries, "index");
    }

    fn current_status(&self) -> IndexStatus {
        IndexStatus::from_status_line(self.last_status, self.active_catalog.is_some())
    }

    fn elapsed_ms_since(&self, started: Instant) -> f64 {
        (self.config.clock)()
            .saturating_duration_since(started)
            .as_secs_f64()
            * 1000.0
    }

    fn release_deadline(&self) -> Option<Instant> {
        if self.is_open {
            return None;
        }
        let closed_at = self.closed_at?;
        let exceeds_cap = self
            .active_catalog
            .as_ref()
            .is_some_and(|cat| cat.corpus_heap_bytes() > self.config.max_retained_bytes);
        exceeds_cap.then(|| closed_at + self.config.idle_release_after)
    }

    fn release_large_catalog_if_due(&mut self) {
        if let Some(deadline) = self.release_deadline() {
            if (self.config.clock)() >= deadline {
                self.closed_at = None;
                self.release_catalogs();
            }
        }
    }

    fn release_catalogs(&mut self) {
        self.replacement_catalog = None;
        if let Some(catalog) = self.active_catalog.take() {
            let entries = catalog.entry_count();
            let bytes = catalog.corpus_heap_bytes();
            let started = (self.config.clock)();
            drop(catalog);
            let ms = self.elapsed_ms_since(started);
            self.record_catalog_event("released", entries, ms, bytes);
        }
    }

    fn record_catalog_event(&self, kind: &'static str, entries: usize, ms: f64, bytes: usize) {
        let entries_text = entries.to_string();
        let ms_text = format!("{ms:.3}");
        let bytes_text = bytes.to_string();
        (self.config.perf_sink)(
            "search_window_catalog",
            &[
                ("event", kind),
                ("entries", &entries_text),
                ("ms", &ms_text),
                ("bytes", &bytes_text),
            ],
        );
    }

    fn publish(&self, results: Results, corpus_entries: usize, source: &'static str) {
        let ms_text = format!("{:.3}", results.elapsed_ms);
        let entries_text = corpus_entries.to_string();
        let matches_text = results.total_matches.to_string();
        (self.config.perf_sink)(
            "search_window_query",
            &[
                ("ms", &ms_text),
                ("entries", &entries_text),
                ("matches", &matches_text),
                ("source", source),
            ],
        );

        *self.shared.outbox.lock().unwrap_or_else(|e| e.into_inner()) = Some(results);
        if !self.shared.posted.swap(true, Ordering::AcqRel) && !(self.config.notify)() {
            self.shared.posted.store(false, Ordering::Release);
        }
    }
}

fn inbox_has_newer_query(shared: &Shared) -> bool {
    shared.quit.load(Ordering::Acquire)
        || shared
            .inbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .query
            .is_some()
}

#[cfg(test)]
impl Worker {
    pub(super) fn is_loading_snapshot(&self) -> bool {
        self.snapshot_loading
    }
}
