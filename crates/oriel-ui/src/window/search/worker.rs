//! One lazy owner per window. UI -> latest request + bounded pick queue; walker
//! -> bounded FIFO; owner -> one replaceable snapshot. Never a worker/UI join.
use super::{
    computer::{ComputerRows, IndexNotice, Sources},
    directory_path::DirectoryPath,
    scope::{QueuedPick, SearchScope},
};
use crate::{pane::model::SearchRows, window::platform, workspace::PaneId};
use oriel_core::settings::SettingsStore;
use oriel_fs::{
    search::{Walk, WalkCompletion, WalkEntry, WalkEvent, CORPUS_CAP},
    CancellationToken, Entry, FolderListing,
};
use oriel_search::{
    AppendEntry, Corpus, EntryFlags, EntryId, LocalDateTime, Picks, SavedFilters, SearchHooks,
    Session,
};
use std::{
    collections::{HashMap, VecDeque},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HWND,
    System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        SystemInformation::GetSystemTimeAsFileTime,
        Threading::GetCurrentProcess,
    },
};
const STOP_EVENTS: usize = 32;

#[derive(Clone)]
pub(crate) struct Request {
    pub pane: PaneId,
    pub run: u64,
    pub generation: u64,
    pub scope: SearchScope,
    pub archive_from_root: bool,
    pub filters: Arc<SavedFilters>,
    pub text: String,
    pub hidden: bool,
    pub started: Instant,
    pub cancel: CancellationToken,
}
pub(crate) struct Snapshot {
    pub archive_root: Option<PathBuf>,
    pub archive_error: Option<oriel_fs::ErrorKind>,
    pub index_notice: Option<IndexNotice>,
    /// Windows Search has not given all files that contain the words.
    pub is_incomplete: bool,
    pub source: &'static str,
    pub pane: PaneId,
    pub generation: u64,
    pub text: String,
    pub rows: Arc<SearchRows>,
    pub order: Vec<u32>,
    pub total: usize,
    pub folders: usize,
    pub entries: usize,
    pub distinct: usize,
    pub done: bool,
    pub capped: bool,
    pub bytes: usize,
    pub heap_bytes: usize,
    pub started: Instant,
    pub walk_ms: f64,
    pub names: usize,
    pub refined: bool,
    pub update_ms: f64,
    pub snapshot_ms: f64,
    pub ready: Instant,
    pub error: Option<String>,
}
#[derive(Default)]
struct Inbox {
    latest: Option<Request>,
    picks: VecDeque<QueuedPick>,
    cancelled: Vec<Cancelled>,
}
struct Cancelled {
    pane: PaneId,
    run: u64,
    started: Instant,
}
pub(crate) struct Stopped {
    pub pane: PaneId,
    pub run: u64,
    pub ms: f64,
}
struct PendingStop {
    cancelled: Cancelled,
    completion: WalkCompletion,
}
#[derive(Default)]
struct Mailbox {
    snapshot: Option<Snapshot>,
    stopped: VecDeque<Stopped>,
    // At most the incoming and replaced row payload of one UI apply. take()
    // waits for owner reclamation before handing out another payload.
    retired: Vec<Arc<SearchRows>>,
}
#[derive(Default)]
pub(crate) struct Owner {
    // No mailbox or synchronization allocations on a window's first frame.
    inbox: std::cell::LazyCell<Arc<Mutex<Inbox>>>,
    mailbox: std::cell::LazyCell<Arc<Mutex<Mailbox>>>,
    posted: std::cell::LazyCell<Arc<AtomicBool>>,
    quit: std::cell::LazyCell<Arc<AtomicBool>>,
    wake: Option<mpsc::SyncSender<()>>,
    pub active: Option<(PaneId, u64, CancellationToken)>,
    serial: u64,
}
impl Owner {
    pub fn next_generation(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }
    pub fn submit(
        &mut self,
        request: Request,
        store: SettingsStore,
        window: Arc<AtomicIsize>,
    ) -> std::io::Result<()> {
        self.submit_with(request, Sources::live(store), window)
    }
    fn submit_with(
        &mut self,
        request: Request,
        sources: Sources,
        window: Arc<AtomicIsize>,
    ) -> std::io::Result<()> {
        if let Some((pane, run, _)) = self.active.as_ref() {
            if *pane != request.pane || *run != request.run {
                self.cancel(*pane);
            }
        }
        if self.wake.is_none() {
            let (tx, rx) = mpsc::sync_channel(1);
            let (inbox, mailbox, posted, quit) = (
                self.inbox.clone(),
                self.mailbox.clone(),
                self.posted.clone(),
                self.quit.clone(),
            );
            std::thread::Builder::new()
                .name("search-owner".into())
                .spawn({
                    let wake = tx.clone();
                    move || run((rx, wake), inbox, mailbox, posted, quit, sources, window)
                })?;
            self.wake = Some(tx);
        }
        self.active = Some((request.pane, request.run, request.cancel.clone()));
        self.inbox.lock().unwrap_or_else(|e| e.into_inner()).latest = Some(request);
        self.wake();
        Ok(())
    }
    fn wake(&self) {
        if let Some(tx) = &self.wake {
            let _ = tx.try_send(());
        }
    }
    pub fn cancel(&mut self, pane: PaneId) {
        if self.active.as_ref().is_some_and(|a| a.0 == pane) {
            if let Some((pane, run, token)) = self.active.take() {
                let started = Instant::now();
                let mut inbox = self.inbox.lock().unwrap_or_else(|e| e.into_inner());
                // Preserve the oldest (live walk's) cancellation if UI requests
                // outrun the owner; newer overwritten requests never start a pool.
                if inbox.cancelled.len() < STOP_EVENTS {
                    inbox.cancelled.push(Cancelled { pane, run, started });
                }
                // Publish the timestamp before the token. The owner's token
                // fast path can then consume it even mid-turn, exactly once.
                token.cancel();
            }
            self.wake();
        }
    }
    pub(crate) fn pick(&self, pick: QueuedPick) {
        let mut inbox = self.inbox.lock().unwrap_or_else(|e| e.into_inner());
        if inbox.picks.len() == 256 {
            inbox.picks.pop_front();
        }
        inbox.picks.push_back(pick);
        drop(inbox);
        self.wake();
    }
    pub fn take(&self) -> Option<Snapshot> {
        self.posted.store(false, Ordering::Release);
        let mut mailbox = self.mailbox.lock().unwrap_or_else(|e| e.into_inner());
        if !mailbox.retired.is_empty() {
            drop(mailbox);
            self.wake();
            return None;
        }
        mailbox.snapshot.take()
    }
    pub fn recycle(&self, rows: Arc<SearchRows>) {
        let mut mailbox = self.mailbox.lock().unwrap_or_else(|e| e.into_inner());
        debug_assert!(mailbox.retired.len() < 2);
        mailbox.retired.push(rows);
        drop(mailbox);
        self.wake();
    }
    pub fn shutdown(&mut self) {
        if let Some((_, _, token)) = self.active.take() {
            token.cancel();
        }
        if self.wake.is_some() {
            self.quit.store(true, Ordering::Release);
            self.wake();
        }
    }
    pub fn take_stopped(&self) -> Vec<Stopped> {
        self.mailbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stopped
            .drain(..)
            .collect()
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.shutdown();
    }
}
struct Search {
    initial_ws: usize,
    request: Request,
    input: Input,
    row_identity: u64,
    content: Option<String>,
    corpus: Corpus,
    session: Session,
    ids: Vec<Option<EntryId>>,
    facts: Vec<(u32, u64, f32)>,
    directories: HashMap<EntryId, Arc<DirectoryPath>>,
    root_path: Arc<DirectoryPath>,
    recent: Vec<(String, f32)>,
    root_boost: f32,
    done: bool,
    capped: bool,
    walk_start: Instant,
    walk_ms: f64,
    published: Instant,
    published_once: bool,
    dirty: bool,
    error: Option<String>,
    rows: Option<Arc<SearchRows>>,
}
enum Input {
    WaitingForIndex {
        next_check: Instant,
        notice: IndexNotice,
    },
    /// The whole computer cannot be searched without an index.
    NoIndex(IndexNotice),
    Index {
        snapshot: Arc<oriel_fs::index::IndexSnapshot>,
        cursor: oriel_fs::index::Subtree,
        count: usize,
        cap: usize,
    },
    Computer(ComputerRows),
    IndexDone,
    Walk(Walk),
    Ready {
        source: &'static str,
        is_incomplete: bool,
        events: VecDeque<WalkEvent>,
    },
}
impl Input {
    fn source(&self) -> &'static str {
        match self {
            Self::Walk(_) => "walk",
            Self::WaitingForIndex { .. }
            | Self::NoIndex(_)
            | Self::Index { .. }
            | Self::Computer(_)
            | Self::IndexDone => "index",
            Self::Ready { source, .. } => source,
        }
    }
    fn index_notice(&self) -> Option<IndexNotice> {
        match self {
            Self::WaitingForIndex { notice, .. } | Self::NoIndex(notice) => Some(*notice),
            _ => None,
        }
    }
    /// True for a folder that is not indexed itself. It only completes the paths of others.
    fn is_path_only(&self, row_id: usize) -> bool {
        match self {
            Self::Index { cursor, .. } => cursor.is_path_only(row_id),
            Self::Computer(rows) => rows.is_path_only(row_id),
            _ => false,
        }
    }
    fn next(&mut self) -> Result<WalkEvent, mpsc::TryRecvError> {
        match self {
            Self::Walk(w) => w.events.try_recv(),
            Self::Index {
                snapshot,
                cursor,
                count,
                cap,
            } => {
                if let Some(mut rows) = cursor.next_batch(snapshot) {
                    if *count + rows.len() > *cap {
                        rows.truncate(*cap - *count);
                        *count = *cap + 1;
                    } else {
                        *count += rows.len();
                    }
                    Ok(WalkEvent::Batch(rows))
                } else {
                    let done = WalkEvent::Done {
                        entries: (*count).min(*cap),
                        capped: *count > *cap,
                    };
                    *self = Self::IndexDone;
                    Ok(done)
                }
            }
            Self::Computer(rows) => {
                if let Some(batch) = rows.next_batch() {
                    return Ok(WalkEvent::Batch(batch));
                }
                // CORPUS_CAP keeps a walk from going on forever. The indexes have an end.
                let done = WalkEvent::Done {
                    entries: rows.rows_read(),
                    capped: false,
                };
                *self = Self::IndexDone;
                Ok(done)
            }
            Self::WaitingForIndex { .. } | Self::NoIndex(_) | Self::IndexDone => {
                Err(mpsc::TryRecvError::Empty)
            }
            Self::Ready { events, .. } => events.pop_front().ok_or(mpsc::TryRecvError::Empty),
        }
    }
    fn for_computer(r: &Request, term: Option<&str>, sources: &Sources) -> Self {
        let indexes = match sources.computer_indexes(&r.cancel) {
            Ok(indexes) => indexes,
            Err(notice) if notice.is_final() => return Self::NoIndex(notice),
            Err(notice) => {
                return Self::WaitingForIndex {
                    next_check: Instant::now() + sources.index_check_interval,
                    notice,
                }
            }
        };
        if let Some(term) = term {
            let found = sources.computer_content(&indexes, term, r.hidden, &r.cancel);
            let rows = content_rows(&r.scope, found.hits, &r.cancel);
            return Self::ready("wsearch", rows, found.is_incomplete);
        }
        Self::Computer(ComputerRows::new(indexes, r.hidden))
    }
    fn ready(source: &'static str, mut rows: Vec<WalkEntry>, is_incomplete: bool) -> Self {
        let capped = rows.len() > CORPUS_CAP;
        rows.truncate(CORPUS_CAP);
        let entries = rows.len();
        Self::Ready {
            source,
            is_incomplete,
            events: VecDeque::from([WalkEvent::Batch(rows), WalkEvent::Done { entries, capped }]),
        }
    }
    fn start(
        r: &mut Request,
        term: Option<&str>,
        wake: mpsc::SyncSender<()>,
        sources: &Sources,
    ) -> std::io::Result<Self> {
        let Some(folder) = r.scope.folder().map(Path::to_path_buf) else {
            return Ok(Self::for_computer(r, term, sources));
        };
        let (source, rows) = if let Some(l) = oriel_core::location::archive_location(&folder) {
            // Member contents are not materialized. A content query cannot match a cached name.
            let rows = if term.is_some() {
                Vec::new()
            } else {
                let (prefix, rows) = oriel_fs::archive::search_scope(
                    Path::new(l.uri_prefix()),
                    l.inner(),
                    r.archive_from_root,
                    r.hidden,
                    &r.cancel,
                )
                .map_err(std::io::Error::other)?;
                if r.archive_from_root {
                    let mut root = format!("archive://{}", l.uri_prefix());
                    if !prefix.is_empty() {
                        root.push('/');
                        root.push_str(prefix);
                    }
                    r.scope = SearchScope::Folder(root.into());
                }
                rows
            };
            ("archive", rows)
        } else if let Some(term) = term {
            let t = Instant::now();
            let token = r.cancel.clone();
            let result = oriel_shell::wsearch::search(
                &folder,
                term,
                r.hidden,
                CORPUS_CAP,
                Arc::new(move || token.is_cancelled()),
            );
            let source = match result.backend {
                oriel_shell::wsearch::ContentBackend::WindowsSearch => "wsearch",
                oriel_shell::wsearch::ContentBackend::ContentFallback => "content_fallback",
            };
            report_content_search(t, &result);
            (source, content_rows(&r.scope, result.hits, &r.cancel))
        } else if let Some(s) = crate::window::index::snapshot(&folder, &r.cancel) {
            let cursor = s.subtree(&folder, r.hidden, CORPUS_CAP + 1);
            return Ok(Self::Index {
                snapshot: s,
                cursor,
                count: 0,
                cap: CORPUS_CAP,
            });
        } else {
            // The walk's stop token belongs to this input. Replacing it with content
            // results inside the same run must leave the request token usable.
            return Walk::with_wake(
                folder,
                r.hidden,
                CORPUS_CAP,
                CancellationToken::default(),
                wake,
            )
            .map(Self::Walk);
        };
        Ok(Self::ready(source, rows, false))
    }
}
pub(super) fn report_content_search(
    started: Instant,
    result: &oriel_shell::wsearch::ContentSearchResult,
) {
    use oriel_shell::wsearch::ContentBackend;
    let reason = result.reason.map(|r| r.to_string()).unwrap_or_default();
    let backend = match result.backend {
        ContentBackend::WindowsSearch => "wsearch",
        ContentBackend::ContentFallback => "fallback",
    };
    crate::window::hub::hub_event(
        "content_search",
        &[
            ("ms", &started.elapsed().as_millis().to_string()),
            ("hits", &result.hits.len().to_string()),
            ("reason", &reason),
            ("backend", backend),
        ],
    );
}
pub(crate) fn saved_filters(settings: &oriel_core::settings::Settings) -> SavedFilters {
    let filters = settings.search_filters();
    SavedFilters::new(filters.iter().map(|filter| {
        let [name, condition] = filter.fields();
        (name, condition)
    }))
}

pub(crate) fn content_term(text: &str, filters: &SavedFilters) -> Option<String> {
    oriel_search::SearchQuery::parse_with_filters(text, now(), filters)
        .content_filter()
        .map(str::to_owned)
}
fn content_rows(
    scope: &SearchScope,
    hits: Vec<oriel_shell::wsearch::ContentHit>,
    cancel: &CancellationToken,
) -> Vec<WalkEntry> {
    let mut rows = Vec::new();
    let mut dirs = HashMap::new();
    for hit in hits {
        if cancel.is_cancelled() || rows.len() > CORPUS_CAP {
            break;
        }
        let Some(rel) = scope.path_within(&hit.path) else {
            continue;
        };
        let mut path = PathBuf::new();
        let mut parent = None;
        let mut parts = rel
            .components()
            .filter(|part| *part != Component::RootDir)
            .peekable();
        while let Some(part) = parts.next() {
            path.push(part.as_os_str());
            let folder = parts.peek().is_some();
            if folder {
                if let Some(&id) = dirs.get(&path) {
                    parent = Some(id);
                    continue;
                }
            }
            let id = rows.len();
            let ticks = if folder { 0 } else { hit.modified_ticks };
            rows.push(WalkEntry {
                id,
                parent,
                name: oriel_search::PreparedName::new(&part.as_os_str().to_string_lossy()),
                attributes: if folder { 16 } else { hit.attributes },
                size: if folder { 0 } else { hit.size },
                modified_ticks: ticks,
                modified: oriel_fs::search::local_time(windows::Win32::Foundation::FILETIME {
                    dwLowDateTime: ticks as u32,
                    dwHighDateTime: (ticks >> 32) as u32,
                }),
            });
            if folder {
                dirs.insert(path.clone(), id);
                parent = Some(id);
            }
        }
    }
    rows
}
impl Search {
    fn can_publish(&self) -> bool {
        !self.corpus.is_empty() || self.done || self.input.index_notice().is_some()
    }

    fn time_to_index_check(&self) -> Option<Duration> {
        match self.input {
            Input::WaitingForIndex { next_check, .. } => {
                Some(next_check.saturating_duration_since(Instant::now()))
            }
            _ => None,
        }
    }

    fn check_index_again(&mut self, sources: &Sources) {
        if self.time_to_index_check() != Some(Duration::ZERO) {
            return;
        }
        let shown = self.input.index_notice();
        self.walk_start = Instant::now();
        self.input = Input::for_computer(&self.request, self.content.as_deref(), sources);
        self.done = matches!(self.input, Input::NoIndex(_));
        self.dirty |= self.input.index_notice() != shown;
    }
}

pub(crate) fn boost_for(path: &Path, recent: &[(String, f32)]) -> f32 {
    let key = path
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_uppercase();
    recent
        .iter()
        .filter(|(p, _)| key == *p || key.strip_prefix(p).is_some_and(|s| s.starts_with('\\')))
        .map(|(_, boost)| *boost)
        .fold(0.0, f32::max)
}
pub(crate) fn entry_flags(attributes: u32) -> EntryFlags {
    EntryFlags(
        (if attributes & 0x10 != 0 { 1 } else { 0 }) | (if attributes & 0x2 != 0 { 2 } else { 0 }),
    )
}
pub(crate) fn now() -> LocalDateTime {
    // SAFETY: returns a value, no pointers retained.
    let time = unsafe { GetSystemTimeAsFileTime() };
    oriel_fs::search::local_time(time)
        .unwrap_or_else(|| LocalDateTime::midnight(2026, 1, 1).expect("valid date"))
}
pub(crate) fn working_set() -> usize {
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: current-process pseudo handle and correctly sized stack output.
    if unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut counters,
            std::mem::size_of_val(&counters) as u32,
        )
    }
    .as_bool()
    {
        counters.WorkingSetSize
    } else {
        0
    }
}
// One owner handles one active search. A queued request replaces the current
// query even when the old query is already being ranked or materialized.
fn superseded(inbox: &Mutex<Inbox>) -> bool {
    inbox
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .latest
        .is_some()
}

fn run(
    (rx, wake): (mpsc::Receiver<()>, mpsc::SyncSender<()>),
    inbox: Arc<Mutex<Inbox>>,
    mailbox: Arc<Mutex<Mailbox>>,
    posted: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
    sources: Sources,
    window: Arc<AtomicIsize>,
) {
    let mut current: Option<Search> = None;
    // The settings snapshot and recent folders are read here, never on startup/UI.
    let mut picks = Picks::default();
    let mut pending_stops = Vec::new();
    let mut idle_trim = None;
    loop {
        if quit.load(Ordering::Acquire) {
            return;
        }
        let retired = {
            let mut mailbox = mailbox.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut mailbox.retired)
        };
        if !retired.is_empty() {
            drop(retired); // 10000-row payload destructors run on the owner.
            if mailbox
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .snapshot
                .is_some()
            {
                wake_window(&posted, &window);
            }
        }
        let (request, picked, cancelled) = {
            let mut inbox = inbox.lock().unwrap_or_else(|e| e.into_inner());
            (
                inbox.latest.take(),
                std::mem::take(&mut inbox.picks),
                std::mem::take(&mut inbox.cancelled),
            )
        };
        for cancelled in cancelled {
            if current
                .as_ref()
                .is_some_and(|s| s.request.pane == cancelled.pane && s.request.run == cancelled.run)
            {
                if let Some(search) = current.take() {
                    idle_trim = retire(
                        search,
                        cancelled,
                        &mut pending_stops,
                        &mailbox,
                        &posted,
                        &window,
                    );
                }
            } else {
                publish_stopped(
                    &mailbox,
                    &posted,
                    &window,
                    Stopped {
                        pane: cancelled.pane,
                        run: cancelled.run,
                        ms: 0.0,
                    },
                );
            }
        }
        for pick in picked {
            if current
                .as_ref()
                .is_some_and(|s| s.request.scope.pick_domain() == pick.domain)
            {
                picks.record(&pick.query, pick.key.clone());
            }
            if let Err(error) = pick.save(&sources.store) {
                if let Some(search) = current.as_mut() {
                    search.error = Some(format!("search picks: {error}"));
                    search.dirty = true;
                }
            }
        }
        let keystroke = request.is_some();
        if let Some(mut request) = request {
            if request.cancel.is_cancelled() {
                if let Some(search) = current.take() {
                    let cancelled =
                        take_cancellation(&inbox, search.request.pane, search.request.run);
                    idle_trim = retire(
                        search,
                        cancelled,
                        &mut pending_stops,
                        &mailbox,
                        &posted,
                        &window,
                    );
                }
                continue;
            }
            let content = content_term(&request.text, &request.filters);
            if current.as_ref().is_none_or(|s| {
                s.request.run != request.run
                    || s.request.pane != request.pane
                    || s.content != content
                    // The user can have switched it on in the meantime.
                    || matches!(s.input, Input::NoIndex(_))
            }) {
                let row_identity = if current
                    .as_ref()
                    .is_some_and(|s| s.request.run == request.run && s.request.pane == request.pane)
                {
                    request.generation
                } else {
                    request.run
                };
                current = None;
                let settings = sources.store.snapshot();
                picks = request.scope.load_picks(&settings);
                let recent: Vec<_> = sources
                    .store
                    .recent_folders()
                    .into_iter()
                    .enumerate()
                    .map(|(i, p)| {
                        (
                            p.to_string_lossy().trim_end_matches('\\').to_uppercase(),
                            1.0 / (i + 1) as f32,
                        )
                    })
                    .collect();
                idle_trim = None;
                let initial_ws = working_set();
                match Input::start(&mut request, content.as_deref(), wake.clone(), &sources) {
                    Ok(input) => {
                        let root_boost = request
                            .scope
                            .folder()
                            .map_or(0.0, |root| boost_for(root, &recent));
                        // Input::start has resolved the actual root of nested archives.
                        let corpus = request.scope.empty_corpus();
                        current = Some(Search {
                            initial_ws,
                            root_path: Arc::new(DirectoryPath::top_of(&request.scope)),
                            request,
                            done: matches!(input, Input::NoIndex(_)),
                            input,
                            row_identity,
                            content,
                            corpus,
                            session: Session::default(),
                            ids: Vec::new(),
                            facts: Vec::new(),
                            directories: HashMap::new(),
                            recent,
                            root_boost,
                            capped: false,
                            walk_start: Instant::now(),
                            walk_ms: 0.0,
                            published: Instant::now(),
                            published_once: false,
                            dirty: true,
                            error: None,
                            rows: None,
                        })
                    }
                    Err(error) => {
                        publish(
                            &mailbox,
                            &posted,
                            &window,
                            Snapshot {
                                archive_root: None,
                                archive_error: error
                                    .get_ref()
                                    .and_then(|e| e.downcast_ref::<oriel_fs::FsError>())
                                    .map(|e| e.kind),
                                index_notice: None,
                                is_incomplete: false,
                                source: "walk",
                                pane: request.pane,
                                generation: request.generation,
                                text: request.text,
                                rows: SearchRows::new(
                                    request.run,
                                    Vec::new(),
                                    Arc::new(FolderListing {
                                        entries: Vec::new(),
                                        directory_mtime: 0,
                                        timings: Default::default(),
                                    }),
                                    Vec::new(),
                                    Vec::new(),
                                ),
                                order: Vec::new(),
                                total: 0,
                                folders: 0,
                                entries: 0,
                                distinct: 0,
                                done: true,
                                capped: false,
                                bytes: working_set(),
                                heap_bytes: 0,
                                started: request.started,
                                walk_ms: 0.0,
                                names: 0,
                                refined: false,
                                update_ms: 0.0,
                                snapshot_ms: 0.0,
                                ready: Instant::now(),
                                error: Some(error.to_string()),
                            },
                        );
                    }
                }
            } else if let Some(search) = current.as_mut() {
                search.request = request;
                search.dirty = true;
            }
        }
        if current
            .as_ref()
            .is_some_and(|s| s.request.cancel.is_cancelled())
        {
            if let Some(search) = current.take() {
                let cancelled = take_cancellation(&inbox, search.request.pane, search.request.run);
                idle_trim = retire(
                    search,
                    cancelled,
                    &mut pending_stops,
                    &mailbox,
                    &posted,
                    &window,
                );
            }
        }
        pending_stops.retain(|pending: &PendingStop| {
            if !pending.completion.is_finished() {
                return true;
            }
            publish_stopped(
                &mailbox,
                &posted,
                &window,
                Stopped {
                    pane: pending.cancelled.pane,
                    run: pending.cancelled.run,
                    ms: pending.cancelled.started.elapsed().as_secs_f64() * 1000.0,
                },
            );
            false
        });
        let mut backlog = false;
        if let Some(search) = current.as_mut() {
            let was_done = search.done;
            search.check_index_again(&sources);
            // Yield to requests after a few ms, but never sleep with queued data.
            let ingestion_started = Instant::now();
            loop {
                match search.input.next() {
                    Ok(WalkEvent::Batch(batch)) => {
                        let mut facts = Vec::with_capacity(batch.len());
                        let mut entries = Vec::with_capacity(batch.len());
                        for row in batch {
                            if search.ids.len() <= row.id {
                                search.ids.resize(row.id + 1, None);
                            }
                            search.ids[row.id] =
                                Some(EntryId((search.corpus.len() + entries.len()) as u32));
                            let parent = row
                                .parent
                                .and_then(|id| search.ids.get(id).copied().flatten());
                            facts.push((row.attributes, row.modified_ticks, search.root_boost));
                            let mut entry = AppendEntry::new(row.name, parent);
                            entry.flags = entry_flags(row.attributes);
                            if search.input.is_path_only(row.id) {
                                entry.flags.0 |= EntryFlags::PATH_ONLY.0;
                            }
                            entry.size = row.size;
                            entry.modified = row.modified;
                            entries.push(entry);
                        }
                        match search.corpus.append_batch(entries) {
                            Ok(ids) => {
                                for (id, mut fact) in ids.into_iter().zip(facts) {
                                    if let Some(parent) =
                                        search.corpus.entry(id).and_then(|r| r.parent)
                                    {
                                        fact.2 = search.facts[parent.0 as usize].2;
                                    }
                                    if fact.0 & 0x10 != 0 {
                                        if let Some(row) = search.corpus.entry(id) {
                                            let parent = row
                                                .parent
                                                .and_then(|p| search.directories.get(&p))
                                                .unwrap_or(&search.root_path);
                                            let path = parent.child(
                                                search
                                                    .corpus
                                                    .name_text(row.name)
                                                    .unwrap_or_default(),
                                            );
                                            if !search.recent.is_empty() {
                                                fact.2 = fact.2.max(boost_for(
                                                    path.absolute(),
                                                    &search.recent,
                                                ));
                                            }
                                            search.directories.insert(id, Arc::new(path));
                                        }
                                    }
                                    search.facts.push(fact);
                                }
                            }
                            Err(error) => {
                                search.error = Some(error.to_string());
                                search.done = true;
                                if let Input::Walk(w) = &search.input {
                                    w.cancel();
                                }
                            }
                        }
                        search.dirty = true;
                    }
                    Ok(WalkEvent::Done { capped, .. }) => {
                        search.done = true;
                        search.capped = capped;
                        search.walk_ms = search.walk_start.elapsed().as_secs_f64() * 1000.0;
                        search.dirty = true;
                    }
                    Err(mpsc::TryRecvError::Disconnected) if !search.done => {
                        search.done = true;
                        search.dirty = true;
                    }
                    Err(_) => break,
                }
                if !matches!(search.input, Input::Ready { .. })
                    && ingestion_started.elapsed() >= Duration::from_millis(2)
                {
                    backlog = true;
                    break;
                }
            }
            let first = !search.published_once && !search.corpus.is_empty();
            if search.dirty
                && search.can_publish()
                && (keystroke
                    || first
                    || (!was_done && search.done)
                    || search.published.elapsed() >= Duration::from_millis(100))
            {
                let hooks = SearchHooks {
                    filters: &search.request.filters,
                    boost: &|id| search.facts.get(id.0 as usize).map_or(0.0, |f| f.2),
                    picks: Some(&picks),
                    ..Default::default()
                };
                let update_started = Instant::now();
                search
                    .session
                    .update(&search.corpus, &search.request.text, now(), &hooks);
                let update_ms = update_started.elapsed().as_secs_f64() * 1000.0;
                if superseded(&inbox) {
                    continue;
                }
                if !search.request.cancel.is_cancelled() {
                    let snapshot_started = Instant::now();
                    let mut result = snapshot(search);
                    if superseded(&inbox) || search.request.cancel.is_cancelled() {
                        continue;
                    }
                    result.update_ms = update_ms;
                    result.snapshot_ms = snapshot_started.elapsed().as_secs_f64() * 1000.0;
                    result.ready = Instant::now();
                    if (keystroke || (!was_done && result.done)) && result.index_notice.is_none() {
                        crate::window::index::query(
                            search.request.started.elapsed().as_secs_f64() * 1000.0,
                            result.entries,
                            result.source,
                        );
                    }
                    publish(&mailbox, &posted, &window, result);
                }
                search.dirty = false;
                search.published = Instant::now();
                if !search.corpus.is_empty() || search.done {
                    search.published_once = true;
                }
            }
        }
        if backlog {
            continue;
        }
        let mut timeout = if !pending_stops.is_empty() {
            Duration::from_millis(1)
        } else if let Some(search) = current.as_ref().filter(|s| s.dirty && s.can_publish()) {
            Duration::from_millis(100).saturating_sub(search.published.elapsed())
        } else if idle_trim.is_some() {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(60)
        };
        if let Some(wait) = current.as_ref().and_then(Search::time_to_index_check) {
            timeout = timeout.min(wait);
        }
        match rx.recv_timeout(timeout) {
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout)
                if pending_stops.is_empty() && current.is_none() =>
            {
                if let Some(initial_ws) = idle_trim.take() {
                    trim_large_walk(initial_ws);
                }
            }
            _ => {}
        }
    }
}
fn take_cancellation(inbox: &Mutex<Inbox>, pane: PaneId, run: u64) -> Cancelled {
    let mut inbox = inbox.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = inbox
        .cancelled
        .iter()
        .position(|c| c.pane == pane && c.run == run)
    {
        inbox.cancelled.remove(i)
    } else {
        // Internal walker failure / direct token cancellation has no UI record.
        Cancelled {
            pane,
            run,
            started: Instant::now(),
        }
    }
}
fn retire(
    search: Search,
    cancelled: Cancelled,
    pending: &mut Vec<PendingStop>,
    mailbox: &Mutex<Mailbox>,
    posted: &AtomicBool,
    window: &AtomicIsize,
) -> Option<usize> {
    let Input::Walk(walk) = &search.input else {
        return None;
    };
    let trim = (search.corpus.len() >= 500_000).then_some(search.initial_ws);
    let completion = walk.completion();
    let already_stopped = completion.is_finished();
    let observed_ms = cancelled.started.elapsed().as_secs_f64() * 1000.0;
    drop(search); // Releases the corpus and cancels/detaches the pool; never joins.
    if already_stopped {
        publish_stopped(
            mailbox,
            posted,
            window,
            Stopped {
                pane: cancelled.pane,
                run: cancelled.run,
                ms: observed_ms,
            },
        );
    } else {
        pending.push(PendingStop {
            cancelled,
            completion,
        });
    }
    trim
}

fn trim_large_walk(initial_ws: usize) {
    use windows::Win32::System::Memory::{
        GetProcessHeap, HeapCompact, HeapOptimizeResources, HeapSetInformation, HEAP_FLAGS,
    };
    // SAFETY: after dropping the corpus on its worker, ask the process
    // heap to return free pages before considering a working-set trim.
    unsafe {
        if let Ok(heap) = GetProcessHeap() {
            HeapCompact(heap, HEAP_FLAGS(0));
            let optimize = [1_u32, 0]; // HEAP_OPTIMIZE_RESOURCES_INFORMATION
            let _ = HeapSetInformation(
                heap,
                HeapOptimizeResources,
                Some(optimize.as_ptr().cast()),
                std::mem::size_of_val(&optimize),
            );
        }
    }
    // A process-wide trim also evicts hot pages. Only use the fallback
    // after the owner is idle and the freed walk still exceeds its budget.
    if initial_ws != 0 && working_set().saturating_sub(initial_ws) > 10 * 1024 * 1024 {
        // SAFETY: the current process pseudo-handle needs no CloseHandle.
        // SIZE_T(-1) for both limits requests a one-time trim.
        unsafe {
            let _ = windows::Win32::System::Threading::SetProcessWorkingSetSize(
                GetCurrentProcess(),
                usize::MAX,
                usize::MAX,
            );
        }
    }
}
fn publish_stopped(
    mailbox: &Mutex<Mailbox>,
    posted: &AtomicBool,
    window: &AtomicIsize,
    stopped: Stopped,
) {
    let mut mailbox = mailbox.lock().unwrap_or_else(|e| e.into_inner());
    if mailbox.stopped.len() == STOP_EVENTS {
        mailbox.stopped.pop_front();
    }
    mailbox.stopped.push_back(stopped);
    drop(mailbox);
    wake_window(posted, window);
}
fn publish(
    mailbox: &Mutex<Mailbox>,
    posted: &AtomicBool,
    window: &AtomicIsize,
    snapshot: Snapshot,
) {
    mailbox.lock().unwrap_or_else(|e| e.into_inner()).snapshot = Some(snapshot);
    wake_window(posted, window);
}
fn wake_window(posted: &AtomicBool, window: &AtomicIsize) {
    if !posted.swap(true, Ordering::AcqRel) {
        let raw = window.load(Ordering::Acquire);
        if raw != 0 {
            let _ = platform::post(HWND(raw as *mut _), super::WM_SEARCH);
        }
    }
}
fn snapshot(search: &mut Search) -> Snapshot {
    let (total, folders) = search.session.match_counts();
    let results = search.session.results();
    let unchanged = search.rows.as_ref().is_some_and(|rows| {
        rows.ids.len() == results.len()
            && rows
                .ids
                .iter()
                .zip(results)
                .all(|(&id, result)| id == result.entry.0)
    });
    if !unchanged {
        // Copy only compact inputs for the capped hits. A snapshot must neither
        // borrow the growing walk nor keep a million-entry corpus alive on Esc.
        let mut names = String::new();
        let mut hits = Vec::with_capacity(results.len());
        let mut ids = Vec::with_capacity(results.len());
        let mut hidden = false;
        for result in results {
            let Some(row) = search.corpus.entry(result.entry) else {
                continue;
            };
            let Some(name) = search.corpus.name_text(row.name) else {
                continue;
            };
            let Some(&(attributes, ticks, _)) = search.facts.get(result.entry.0 as usize) else {
                continue;
            };
            let parent = row
                .parent
                .and_then(|id| search.directories.get(&id))
                .unwrap_or(&search.root_path);
            let start = names.len();
            names.push_str(name);
            hidden |= oriel_fs::should_hide(attributes, false);
            ids.push(result.entry.0);
            hits.push((
                start..names.len(),
                attributes,
                row.size,
                ticks,
                parent.clone(),
            ));
        }
        search.rows = Some(SearchRows::paged(
            search.row_identity,
            ids,
            hidden,
            move |i| {
                let (range, attributes, size, ticks, parent) = &hits[i];
                let name = &names[range.clone()];
                let entry = Entry::new(name.encode_utf16().collect(), *attributes, *size, *ticks)
                    .unwrap_or_else(|_| {
                        Entry::unkeyed(
                            &name.encode_utf16().collect::<Vec<_>>(),
                            *attributes,
                            *size,
                            *ticks,
                        )
                    });
                (entry, parent.absolute_child(name), parent.location())
            },
        ));
    }
    let rows = search.rows.as_ref().expect("prepared search rows").clone();
    let stats = search.session.stats();
    Snapshot {
        archive_error: None,
        archive_root: search
            .request
            .archive_from_root
            .then(|| search.root_path.absolute().clone()),
        index_notice: search.input.index_notice(),
        is_incomplete: matches!(
            search.input,
            Input::Ready {
                is_incomplete: true,
                ..
            }
        ),
        source: search.input.source(),
        pane: search.request.pane,
        generation: search.request.generation,
        text: search.request.text.clone(),
        order: rows.order.clone(),
        rows,
        total,
        folders,
        entries: search.corpus.len(),
        distinct: search.corpus.name_count(),
        done: search.done,
        capped: search.capped,
        bytes: working_set(),
        heap_bytes: search.corpus.heap_bytes()
            + search.ids.capacity() * std::mem::size_of::<Option<EntryId>>()
            + search.facts.capacity() * std::mem::size_of::<(u32, u64, f32)>()
            + search
                .directories
                .values()
                .map(|d| d.heap_bytes())
                .sum::<usize>(),
        started: search.request.started,
        walk_ms: search.walk_ms,
        names: stats.evaluated_names,
        refined: stats.refined,
        update_ms: 0.0,
        snapshot_ms: 0.0,
        ready: Instant::now(),
        error: search.error.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::scope::corpus_for_root;
    use super::*;
    use oriel_core::settings::{decode_search_picks, SEARCH_PICKS_JSON};
    #[test]
    fn completed_indexed_search_releases_snapshot() {
        use oriel_fs::index::{IndexConfig, IndexService};
        let path_guard = oriel_core::test_root::TestDir::new("bug048-search", "search");
        let path = path_guard.path();
        std::fs::create_dir_all(path.join("root")).unwrap();
        let root = std::fs::canonicalize(path.join("root")).unwrap();
        let root = PathBuf::from(root.to_string_lossy().trim_start_matches(r"\\?\"));
        for name in ["report.txt", "readme.txt"] {
            std::fs::write(root.join(name), b"x").unwrap();
        }
        let service = IndexService::start(
            IndexConfig {
                roots: Some(vec![root.clone()]),
                excluded: vec![],
                file: path.join("index.bin"),
                ..Default::default()
            },
            |_| {},
        )
        .unwrap();
        let start = Instant::now();
        while !service.state().ready {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        let snapshot = service.snapshot().unwrap();
        let owners = Arc::strong_count(&snapshot);
        let mut input = Input::Index {
            cursor: snapshot.subtree(&root, true, CORPUS_CAP + 1),
            snapshot: snapshot.clone(),
            count: 0,
            cap: CORPUS_CAP,
        };
        let mut corpus = Corpus::default();
        while let WalkEvent::Batch(batch) = input.next().unwrap() {
            corpus
                .append_batch(batch.into_iter().map(|r| AppendEntry::new(r.name, None)))
                .unwrap();
        }
        assert_eq!(Arc::strong_count(&snapshot), owners);
        assert_eq!(input.source(), "index");
        assert!(matches!(input.next(), Err(mpsc::TryRecvError::Empty)));
        let mut session = Session::default();
        for (query, expected) in [("re", 2), ("repo", 1)] {
            session.update(&corpus, query, now(), &SearchHooks::default());
            assert_eq!(session.results().len(), expected);
        }
    }
    fn fixture() -> (oriel_core::test_root::TestDir, PathBuf, SettingsStore) {
        let guard = oriel_core::test_root::TestDir::new("tmp", "m74-owner-tests");
        let path = guard.path();
        std::fs::create_dir_all(path.join("src/ui")).unwrap();
        let path = path.canonicalize().unwrap();
        let store = SettingsStore::new(
            &oriel_core::settings::Settings::default(),
            path.join("settings.json"),
        );
        (guard, path, store)
    }
    fn wait(owner: &Owner, generation: u64) -> Snapshot {
        let start = Instant::now();
        loop {
            if let Some(snapshot) = owner.take() {
                if snapshot.generation == generation && snapshot.done {
                    return snapshot;
                }
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "owner did not finish"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    fn saved_filters_supply_the_content_term() {
        let filters = SavedFilters::new([("body", r#"content:"two words""#)]);
        assert_eq!(
            content_term("body:report", &filters).as_deref(),
            Some("two words")
        );
        assert_eq!(content_term("body:report", &SavedFilters::default()), None);
    }

    #[test]
    fn saved_filters_use_ancestors_only_for_local_drives() {
        for (root, expected) in [
            (r"D:\工程\2026", 1),
            (r"\\?\D:\工程\2026", 1),
            (r"\\server\D:\工程", 0),
            (r"\\?\UNC\server\D:\工程", 0),
            (r"archive://D:\工程\outer.zip/inner", 0),
            (r"archive://D:\工程\outer.zip", 0),
        ] {
            let mut corpus = corpus_for_root(Path::new(root));
            corpus
                .append_batch([AppendEntry::new("main.dwg", None)])
                .unwrap();
            let mut session = Session::default();
            let hooks = SearchHooks {
                filters: &SavedFilters::new([("tz", r"D:\工程\ ext:dwg")]),
                ..Default::default()
            };
            assert_eq!(
                session.update(&corpus, "tz:", now(), &hooks).len(),
                expected
            );
        }
    }

    #[test]
    fn saved_filters_change_worker_results_for_the_same_text() {
        let (_guard, root, store) = fixture();
        std::fs::write(root.join("alpha.txt"), "fresh apple").unwrap();
        std::fs::write(root.join("beta.txt"), "ripe plum").unwrap();
        let mut owner = Owner::default();
        let mut request = Request {
            pane: PaneId(1),
            run: 1,
            generation: 0,
            scope: SearchScope::Folder(root.clone()),
            archive_from_root: false,
            filters: Arc::default(),
            text: "fruit:".into(),
            hidden: false,
            started: Instant::now(),
            cancel: Default::default(),
        };
        for (condition, name) in [
            ("alpha", "alpha.txt"),
            ("beta", "beta.txt"),
            ("content:apple", "alpha.txt"),
            ("content:plum", "beta.txt"),
        ] {
            request.generation += 1;
            request.filters = Arc::new(SavedFilters::new([("fruit", condition)]));
            owner
                .submit(request.clone(), store.clone(), Arc::default())
                .unwrap();
            let snapshot = wait(&owner, request.generation);
            assert_eq!(snapshot.rows.paths.as_slice(), [root.join(name)]);
            if condition.starts_with("content:") {
                assert!(matches!(snapshot.source, "wsearch" | "content_fallback"));
            }
        }
        owner.shutdown();
    }

    #[test]
    fn queued_typing_supersedes_an_in_flight_result() {
        let inbox = Mutex::new(Inbox::default());
        assert!(!superseded(&inbox));
        inbox.lock().unwrap().latest = Some(Request {
            pane: PaneId(1),
            run: 1,
            generation: 2,
            scope: SearchScope::Computer,
            archive_from_root: false,
            filters: Arc::default(),
            text: "report".into(),
            hidden: false,
            started: Instant::now(),
            cancel: CancellationToken::default(),
        });
        assert!(superseded(&inbox));
        assert_eq!(inbox.lock().unwrap().latest.take().unwrap().generation, 2);
        assert!(!superseded(&inbox));
    }
    #[test]
    fn cancellation_after_request_drain_keeps_ui_timestamp_and_has_no_duplicate() {
        let mut owner = Owner::default();
        let token = CancellationToken::default();
        owner.active = Some((PaneId(4), 7, token.clone()));
        // The owner has already drained this turn's inbox. UI cancels while it
        // handles the request, so the token fast path must consume that record.
        assert!(owner.inbox.lock().unwrap().cancelled.is_empty());
        owner.cancel(PaneId(4));
        assert!(token.is_cancelled());
        let expected = owner.inbox.lock().unwrap().cancelled[0].started;
        let cancelled = take_cancellation(&owner.inbox, PaneId(4), 7);
        assert_eq!(cancelled.started, expected, "must use the UI cancel time");
        assert!(owner.inbox.lock().unwrap().cancelled.is_empty());
    }
    #[test]
    fn owner_switches_sources_and_replaces_content_in_one_run() {
        let (_guard, root, store) = fixture();
        std::fs::write(root.join("src/ui/alpha.txt"), "fresh apple").unwrap();
        std::fs::write(root.join("src/ui/beta.txt"), "ripe plum").unwrap();
        std::fs::write(root.join("other.txt"), "fresh apple").unwrap();
        let mut owner = Owner::default();
        let mut r = Request {
            pane: PaneId(1),
            run: 1,
            generation: 1,
            scope: SearchScope::Folder(root.clone()),
            archive_from_root: false,
            filters: Arc::default(),
            text: "txt".into(),
            hidden: false,
            started: Instant::now(),
            cancel: Default::default(),
        };
        for (i, (text, expected)) in [
            ("txt", None),
            ("src/ui/ content:apple ext:txt", Some("alpha.txt")),
            ("content:plum size:>1b", Some("beta.txt")),
            ("content:plum nonexistent", Some("")),
            ("alpha", None),
            ("src/ui/ content：apple ext:txt", Some("alpha.txt")),
        ]
        .into_iter()
        .enumerate()
        {
            r.generation = i as u64 + 1;
            r.text = text.into();
            r.started = Instant::now();
            owner
                .submit(r.clone(), store.clone(), Arc::default())
                .unwrap();
            let s = wait(&owner, r.generation);
            if let Some(name) = expected {
                assert!(matches!(s.source, "wsearch" | "content_fallback"));
                if name.is_empty() {
                    assert_eq!(s.total, 0)
                } else {
                    assert_eq!(s.total, 1);
                    assert_eq!(s.rows.paths[0], root.join("src/ui").join(name));
                }
            } else {
                assert_eq!(s.source, "walk");
            }
        }
        owner.shutdown();
    }
    #[test]
    fn owner_streams_prepared_names_reuses_walk_for_typing_and_persists_pick() {
        let (_guard, root, store) = fixture();
        std::fs::write(root.join("报告.pdf"), b"x").unwrap();
        std::fs::write(root.join("Visual Studio Code.txt"), b"x").unwrap();
        std::fs::write(root.join("src/ui/main.rs"), b"x").unwrap();
        for i in 0..2500 {
            std::fs::write(root.join(format!("report_{i:04}.log")), b"x").unwrap();
        }
        let mut owner = Owner::default();
        assert!(owner.wake.is_none(), "lazy before first search");
        let request = Request {
            pane: PaneId(4),
            run: 1,
            generation: 1,
            scope: SearchScope::Folder(root.clone()),
            archive_from_root: false,
            filters: Arc::default(),
            text: "baogao".into(),
            hidden: false,
            started: Instant::now(),
            cancel: CancellationToken::default(),
        };
        owner
            .submit(request.clone(), store.clone(), Arc::default())
            .unwrap();
        let snapshot = wait(&owner, 1);
        assert_eq!(snapshot.rows.paths.as_slice(), [root.join("报告.pdf")]);
        assert_eq!(snapshot.rows.locations.as_slice(), [""]);
        assert!(snapshot.error.is_none());
        let entries = snapshot.entries;
        let mut updated = request.clone();
        updated.generation = 2;
        updated.text = "src\\ui\\ main".into();
        updated.started = Instant::now();
        owner
            .submit(updated, store.clone(), Arc::default())
            .unwrap();
        let snapshot = wait(&owner, 2);
        assert_eq!(snapshot.entries, entries);
        assert_eq!(
            snapshot.rows.paths.as_slice(),
            [root.join("src/ui/main.rs")]
        );
        assert_eq!(snapshot.rows.locations.as_slice(), ["src\\ui"]);
        let mut reports = request.clone();
        reports.generation = 3;
        reports.text = "report".into();
        owner
            .submit(reports, store.clone(), Arc::default())
            .unwrap();
        let reports = wait(&owner, 3);
        assert_eq!(reports.rows.ids.len(), 2500);
        assert_eq!(reports.rows.listing.entries.len(), 64);
        let mut model = crate::pane::model::FolderModel::new(&crate::strings::EN);
        model.set_search_rows(reports.rows.clone(), reports.order.clone(), true);
        assert_eq!(model.indices.len(), 2500);
        for id in [0, 63, 64, 2499, 1750, 125, 64] {
            let path = model.path_of(id).unwrap();
            assert_eq!(
                path.file_name().unwrap().to_string_lossy(),
                model.entry(id).unwrap().name_string()
            );
            assert_eq!(
                model.search_position(model.search_key(id).unwrap()),
                Some(id as usize)
            );
        }
        assert!(model.entry(2500).is_none());
        model.resort();
        assert_eq!(model.indices.len(), 2500);
        for id in 0..2500 {
            let path = model.path_of(id).unwrap();
            assert_eq!(
                path.file_name().unwrap().to_string_lossy(),
                model.entry(id).unwrap().name_string()
            );
        }
        let mut unchanged = request.clone();
        unchanged.generation = 4;
        unchanged.text = "report ".into();
        owner
            .submit(unchanged, store.clone(), Arc::default())
            .unwrap();
        let again = wait(&owner, 4);
        assert!(
            Arc::ptr_eq(&reports.rows, &again.rows),
            "identical ordered results must reuse the payload"
        );
        let discarded = SearchRows::new(
            99,
            Vec::new(),
            Arc::new(FolderListing {
                entries: Vec::new(),
                directory_mtime: 0,
                timings: Default::default(),
            }),
            Vec::new(),
            Vec::new(),
        );
        owner.recycle(discarded.clone());
        owner.recycle(discarded.clone());
        let gc_started = Instant::now();
        while Arc::strong_count(&discarded) != 1 {
            assert!(
                gc_started.elapsed() < Duration::from_secs(2),
                "owner did not reclaim UI payloads"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        owner.pick(
            request
                .scope
                .pick_for("  B a  ", &root.join("src\\ui\\main.rs"))
                .unwrap(),
        );
        let start = Instant::now();
        loop {
            let entries = decode_search_picks(
                store
                    .snapshot()
                    .string_value(SEARCH_PICKS_JSON)
                    .unwrap_or("[]"),
            );
            if entries
                .iter()
                .any(|(q, p)| q == "B A" && p == "src\\ui\\main.rs")
            {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(2));
        }
        let (_replacement_guard, replacement, _) = fixture();
        let mut next = request;
        next.run = 2;
        next.generation = 5;
        next.scope = SearchScope::Folder(replacement);
        next.cancel = CancellationToken::default();
        owner.submit(next, store.clone(), Arc::default()).unwrap();
        let _ = wait(&owner, 5);
        let started = Instant::now();
        owner.cancel(PaneId(4));
        let deadline = Instant::now();
        loop {
            let _ = owner.take();
            if let Some(stopped) = owner.take_stopped().into_iter().find(|s| s.run == 1) {
                assert!(stopped.ms < 100.0);
                break;
            }
            assert!(deadline.elapsed() < Duration::from_secs(2));
            std::thread::sleep(Duration::from_millis(1));
        }
        owner.shutdown();
        assert!(started.elapsed() < Duration::from_millis(100));
    }
    #[test]
    fn boosts_use_recency_and_folder_boundary() {
        let recent = vec![("D:\\WORK".into(), 1.0), ("D:\\OTHER".into(), 0.5)];
        assert_eq!(boost_for(Path::new("d:\\Work\\src\\main.rs"), &recent), 1.0);
        assert_eq!(boost_for(Path::new("D:\\other"), &recent), 0.5);
        assert_eq!(boost_for(Path::new("D:\\worker\\a"), &recent), 0.0);
    }
    /// Run with: cargo test --release -p oriel-ui --lib owner_bench --offline -- --ignored --nocapture
    #[test]
    #[ignore = "owner performance measurement on build/m74/bench-100k"]
    fn owner_bench() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../build/m74/bench-100k")
            .canonicalize()
            .expect("generate bench-100k with gen_search_tree first");
        for run in 1..=3 {
            let (_guard, _, store) = fixture();
            let mut owner = Owner::default();
            let mut request = Request {
                pane: PaneId(1),
                run: 1,
                generation: 1,
                scope: SearchScope::Folder(root.clone()),
                archive_from_root: false,
                filters: Arc::default(),
                text: "report".into(),
                hidden: false,
                started: Instant::now(),
                cancel: CancellationToken::default(),
            };
            owner
                .submit(request.clone(), store.clone(), Arc::default())
                .unwrap();
            let receive = |owner: &Owner, generation| {
                let deadline = Instant::now();
                loop {
                    if let Some(s) = owner.take() {
                        if s.generation == generation && s.done {
                            return s;
                        }
                    }
                    assert!(deadline.elapsed() < Duration::from_secs(60));
                    std::thread::sleep(Duration::from_millis(1));
                }
            };
            let mut streaming_model = crate::pane::model::FolderModel::new(&crate::strings::EN);
            let mut received = 0;
            let mut applied = 0;
            let stream_started = Instant::now();
            let first = loop {
                if let Some(s) = owner.take() {
                    received += 1;
                    let incoming = s.rows.clone();
                    if let Some(remap) = streaming_model.set_search_rows(
                        s.rows.clone(),
                        s.order.clone(),
                        received == 1,
                    ) {
                        applied += 1;
                        if let Some(old) = remap.old {
                            owner.recycle(old);
                        }
                    }
                    owner.recycle(incoming);
                    if s.done {
                        break s;
                    }
                }
                assert!(stream_started.elapsed() < Duration::from_secs(60));
                std::thread::sleep(Duration::from_millis(1));
            };
            let seconds = stream_started.elapsed().as_secs_f64();
            println!("STREAM run={run} seconds={seconds:.3} snapshots={received} row_applies={applied} snapshots_per_sec={:.2} row_applies_per_sec={:.2}", received as f64 / seconds, applied as f64 / seconds);
            assert_eq!(first.entries, 100_000);
            println!(
                "BENCH run={run} walk_ms={:.3} entries={} distinct={}",
                first.walk_ms, first.entries, first.distinct
            );
            let mut model = crate::pane::model::FolderModel::new(&crate::strings::EN);
            model.set_search_rows(first.rows, first.order, true);
            for text in ["baogao", "vsc", "kind:doc 2024", "report"] {
                request.generation += 1;
                request.text = text.into();
                request.started = Instant::now();
                owner
                    .submit(request.clone(), store.clone(), Arc::default())
                    .unwrap();
                let result = receive(&owner, request.generation);
                let started = Instant::now();
                let remap = model.set_search_rows(result.rows, result.order, true);
                println!("BENCH run={run} query={text:?} update_ms={:.3} snapshot_ms={:.3} owner_ms={:.3} ui_model_ms={:.3} rows={} names={}",result.update_ms,result.snapshot_ms,result.update_ms+result.snapshot_ms,started.elapsed().as_secs_f64()*1000.0,model.indices.len(),result.names);
                if let Some(old) = remap.and_then(|r| r.old) {
                    owner.recycle(old);
                }
            }
            owner.cancel(PaneId(1));
            request.run = 2;
            request.generation += 1;
            request.cancel = CancellationToken::default();
            request.started = Instant::now();
            owner.submit(request, store, Arc::default()).unwrap();
            let deadline = Instant::now();
            loop {
                if let Some(s) = owner.take() {
                    if s.rows.run == 2 {
                        assert!(!s.done);
                        break;
                    }
                }
                assert!(deadline.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(1));
            }
            owner.cancel(PaneId(1));
            loop {
                let _ = owner.take();
                if let Some(stopped) = owner.take_stopped().into_iter().find(|s| s.run == 2) {
                    println!("BENCH run={run} walk_stopped_ms={:.3}", stopped.ms);
                    assert!(stopped.ms < 100.0);
                    break;
                }
                assert!(deadline.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(1));
            }
            owner.shutdown();
        }
    }
}

#[cfg(test)]
#[path = "computer_tests.rs"]
mod computer_tests;
