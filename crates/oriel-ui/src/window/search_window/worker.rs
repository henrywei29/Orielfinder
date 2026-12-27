//! Background worker loop for the global search window.

use super::{
    boosts::BoostTrie,
    catalog::{Catalog, CatalogKey, FoundFiles},
    commands::{Commands, ProgramFiles},
    engine::{
        EngineConfig, Inbox, LifecycleEvent, LoadedSnapshot, PickRecord, QueryRequest, Shared,
        Wanted, MAX_QUEUED_PICKS,
    },
    found::{merged, settle_first_row, Found},
    recent::{is_blank_query, local_recent_rows, rows_from_recent_items},
    rows::{FileTarget, IndexStatus, Results, Row},
    suggestions::Suggestions,
    system_items::{LoadList, SystemItems, SystemList},
    website::Websites,
    PUBLISH_INTERVAL,
};
use crate::strings::Strings;
use crate::window::{
    index::StatusLine,
    search::worker::{now as current_local_time, saved_filters},
    split::profile,
};
use oriel_core::{
    custom_action::CustomAction,
    settings::{decode_search_picks, RecentItem, SettingsStore, SEARCH_WINDOW_PICKS_JSON},
};
use oriel_fs::index::IndexSnapshot;
use oriel_search::{LocalDateTime, Picks, SavedFilters};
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
    wanted: Wanted,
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
    pinned_first: Option<Found>,
    system: SystemItems,
    websites: Option<Websites>,
    suggestions: Suggestions,
    commands: Commands,
    filters: SavedFilters,
    is_finding_programs: bool,
}

impl Worker {
    pub(super) fn new(
        shared: Arc<Shared>,
        store: SettingsStore,
        config: EngineConfig,
        wake_tx: mpsc::SyncSender<()>,
    ) -> Self {
        Self {
            system: SystemItems::new(config.system_source.clone()),
            shared,
            store,
            config,
            wake_tx,
            home_service: None,
            is_open: false,
            wanted: Wanted::default(),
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
            websites: None,
            suggestions: Suggestions::default(),
            commands: Commands::default(),
            filters: SavedFilters::default(),
            is_finding_programs: false,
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
        self.give_up_late_system_lists();
        let inbox = self.take_inbox();

        if !inbox.picks.is_empty() {
            self.apply_picks(inbox.picks);
            if !inbox.lifecycle.is_empty() {
                self.flush_pending_picks();
            }
        }

        for event in inbox.lifecycle {
            match event {
                LifecycleEvent::Opened { strings, wanted } => self.handle_opened(strings, wanted),
                LifecycleEvent::Closed(closed_at) => self.handle_closed(closed_at),
            }
        }

        if let Some(loaded) = inbox.loaded_snapshot {
            self.handle_loaded_snapshot(loaded);
        }

        for list in inbox.system_lists {
            self.handle_system_list(list);
        }

        if let Some(files) = inbox.program_files {
            self.handle_program_files(files);
        }

        if inbox.index_changed {
            self.handle_index_changed();
        }

        if inbox.settings_changed && self.is_open {
            self.reload_settings();
        }

        if let Some((generation, items)) = inbox.merged_recent {
            self.handle_merged_recent(generation, items);
        }

        if let Some(request) = inbox.query {
            self.accept_query(request);
        }
        if let Some(reply) = inbox.suggestions {
            if self.suggestions.accept(reply, (self.config.clock)()) {
                self.reanswer_text_query();
            }
        }
        self.suggestions
            .advance(&self.config, &self.shared, &self.wake_tx);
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
        match self.next_deadline() {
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

    fn next_deadline(&self) -> Option<Instant> {
        let deadlines = [
            self.release_deadline(),
            self.system.waits_until(),
            self.suggestions.deadline(),
        ];
        deadlines.into_iter().flatten().min()
    }

    fn shutdown(&mut self) {
        self.suggestions.close();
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
            self.picks.record(&record.query, record.address.clone());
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
                .save_search_window_pick(&record.query, &record.address);
        }
    }

    fn handle_opened(&mut self, strings: &'static Strings, wanted: Wanted) {
        self.is_open = true;
        self.wanted = wanted;
        self.closed_at = None;
        self.forget_query();

        self.reload_picks_from_store();
        let boost_trie = BoostTrie::from_store(&self.store);
        self.recent_rows = local_recent_rows(&self.store);
        self.request_merged_recent();
        self.websites = None;
        self.commands.clear();
        let settings = self.store.snapshot();
        self.filters = saved_filters(&settings);
        if wanted == Wanted::Everything {
            self.load_system_lists();
            self.websites = Some(Websites::from_settings(&settings, strings));
            self.commands.reload(&settings);
        }
        self.find_programs(&settings.custom_actions());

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

    fn reload_settings(&mut self) {
        let settings = self.store.snapshot();
        if self
            .websites
            .as_mut()
            .is_some_and(|sites| sites.refresh(&settings))
        {
            self.suggestions.clear();
            self.reanswer_text_query();
        }
        let filters = saved_filters(&settings);
        if filters != self.filters {
            self.filters = filters;
            // The old first row may no longer match, even while the text stays the same.
            self.pinned_first = None;
            self.published_at = None;
            self.reanswer_text_query();
        }
    }

    fn handle_closed(&mut self, closed_at: Instant) {
        self.is_open = false;
        self.closed_at = Some(closed_at);
        self.snapshot_reload_queued = false;
        self.forget_query();
    }

    fn forget_query(&mut self) {
        self.suggestions.close();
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

    /// Has to happen before the first answer: until the lists are asked for, nobody knows
    /// that they are missing.
    fn load_system_lists(&mut self) {
        for load in self.system.lists_to_load((self.config.clock)()) {
            self.load_in_background(load);
        }
    }

    /// If no thread can be started, the results stop waiting for the list after a while.
    fn load_in_background(&self, load: LoadList) {
        let (shared, wake) = (self.shared.clone(), self.wake_tx.clone());
        let perf_sink = self.config.perf_sink.clone();
        let _ = std::thread::Builder::new()
            .name("oriel-search-system".into())
            .spawn(move || {
                let started = Instant::now();
                let list = load();
                let (kind, entries) = (list.kind(), list.entry_count().to_string());
                let ms = format!("{:.3}", started.elapsed().as_secs_f64() * 1000.0);
                let mut inbox = shared.inbox.lock().unwrap_or_else(|e| e.into_inner());
                inbox.system_lists.push(list);
                drop(inbox);
                let _ = wake.try_send(());
                perf_sink(
                    "search_window_list",
                    &[("list", kind), ("entries", &entries), ("ms", &ms)],
                );
            });
    }

    fn handle_system_list(&mut self, list: SystemList) {
        self.system.accept(list);
        self.reanswer_text_query();
    }

    fn give_up_late_system_lists(&mut self) {
        if self.system.give_up_late_lists((self.config.clock)()) {
            self.reanswer_text_query();
        }
    }

    /// Somebody can have installed a program since the last time. This takes long if one of
    /// them is on a server that is gone.
    fn find_programs(&mut self, actions: &[CustomAction]) {
        let mut programs = self.commands.programs();
        programs.extend(actions.iter().map(|action| action.line().program()));
        if self.is_finding_programs || programs.is_empty() {
            return;
        }
        let find = self.config.program_finder.clone();
        let (shared, wake) = (self.shared.clone(), self.wake_tx.clone());
        let thread = std::thread::Builder::new()
            .name("oriel-search-programs".into())
            .spawn(move || {
                let find_file = |program: String| {
                    let file = find(&program).map(|path| {
                        let is_dir = path.is_dir();
                        FileTarget::at(path, is_dir)
                    });
                    (program, file)
                };
                let files = programs.into_iter().map(find_file).collect();
                let mut inbox = shared.inbox.lock().unwrap_or_else(|e| e.into_inner());
                inbox.program_files = Some(files);
                drop(inbox);
                let _ = wake.try_send(());
            });
        self.is_finding_programs = thread.is_ok();
    }

    fn handle_program_files(&mut self, files: ProgramFiles) {
        self.is_finding_programs = false;
        let files = Arc::new(files);
        let known = self.shared.program_files.lock();
        *known.unwrap_or_else(|e| e.into_inner()) = files.clone();
        self.commands.accept(files);
        self.reanswer_text_query();
    }

    fn prepare_suggestions(&mut self, request: &mut QueryRequest) {
        self.suggestions.clear();
        let (Some(cancel), Some(sites)) = (request.suggestions.take(), &self.websites) else {
            return;
        };
        // Commands take precedence over a website with the same keyword. Their
        // arguments must stay local even if the command cannot be started.
        if !self.is_open || self.commands.matching(&request.text).is_some() {
            return;
        }
        if let Some(query) = sites.suggestions_for(&request.text) {
            self.suggestions
                .schedule(query, request.generation, cancel, request.started);
        }
    }

    fn accept_query(&mut self, mut request: QueryRequest) {
        self.prepare_suggestions(&mut request);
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
        if !self.active_catalog_is_building() {
            return true;
        }
        let now = (self.config.clock)();
        let interval_due = self
            .published_at
            .is_none_or(|last| now.saturating_duration_since(last) >= PUBLISH_INTERVAL);
        self.query_is_keystroke || interval_due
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
        } else {
            self.answer_with_matches(request);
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

    /// Leaves the query unanswered when newer input arrives while it is being evaluated.
    fn answer_with_matches(&mut self, request: QueryRequest) {
        let now = current_local_time();
        let Some(files) = self.find_files(&request.text, now) else {
            return;
        };
        let total_files = files.total_matches;
        let mut all = self.find_everything(&request.text, now, files);
        let complete = self.has_everything_arrived();
        let first = settle_first_row(&mut all, complete, self.pinned_first.take());
        let keyword_rows = self.rows_for_keywords(&request.text);

        self.mark_query_answered();
        self.pinned_first = first.kept;
        let entries = self.searched_entries();
        if keyword_rows.is_empty() && all.is_empty() && entries == 0 && !complete {
            // Saying that there is nothing would be wrong, so the old results stay.
            return;
        }
        self.published_at = Some((self.config.clock)());
        let results = Results {
            generation: request.generation,
            text: request.text,
            total_matches: total_files,
            first_is_settled: !keyword_rows.is_empty()
                || (first.is_settled && !self.is_waiting_for_programs()),
            rows: keyword_rows
                .into_iter()
                .chain(all.into_iter().map(|found| found.row))
                .collect(),
            status: self.current_status(),
            complete,
            elapsed_ms: self.elapsed_ms_since(request.started),
        };
        let source = match self.active_catalog {
            Some(_) => "index",
            None => "unavailable",
        };
        self.publish(results, entries, source);
    }

    /// Somebody who writes a keyword means exactly this, so these rows are the first.
    fn rows_for_keywords(&self, text: &str) -> Vec<Row> {
        let open_folder = || (self.config.open_folder)().or_else(profile);
        let command = self
            .commands
            .row_for(text, || open_folder().unwrap_or_default());
        let websites = self.websites.as_ref();
        let website = websites.and_then(|websites| websites.row_for(text));
        command
            .into_iter()
            .chain(website)
            .chain(self.suggestions.rows.iter().cloned())
            .collect()
    }

    fn find_files(&mut self, text: &str, now: LocalDateTime) -> Option<FoundFiles> {
        let Some(catalog) = self.active_catalog.as_mut() else {
            self.last_status = (self.config.status_source)();
            return Some(FoundFiles::default());
        };
        let has_newer_query = || inbox_has_newer_query(&self.shared);
        catalog.evaluate(text, now, &self.picks, &self.filters, has_newer_query)
    }

    /// Among equally good matches programs come first, then settings, then files.
    fn find_everything(
        &mut self,
        text: &str,
        now: LocalDateTime,
        mut found: FoundFiles,
    ) -> Vec<Found> {
        if self.wanted == Wanted::Files {
            return merged([found.files]);
        }
        let system = self.system.find(text, now, &self.picks, &self.filters);
        self.system
            .remove_repeats(&mut found.files, &system.programs);
        merged([system.programs, system.settings, found.files])
    }

    /// Nothing more will come for the current text.
    fn has_everything_arrived(&self) -> bool {
        let is_file_list_ready = match &self.active_catalog {
            Some(catalog) => catalog.is_complete(),
            None => !self.snapshot_loading,
        };
        let is_waiting = self.wanted == Wanted::Everything && self.system.is_waiting();
        is_file_list_ready && !is_waiting
    }

    fn is_waiting_for_programs(&self) -> bool {
        self.wanted == Wanted::Everything && self.system.is_waiting_for_programs()
    }

    fn searched_entries(&self) -> usize {
        self.active_catalog.as_ref().map_or(0, Catalog::entry_count)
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
        self.pinned_first = None;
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

    pub(super) fn is_finding_programs(&self) -> bool {
        self.is_finding_programs
    }
}
