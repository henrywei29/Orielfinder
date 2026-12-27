use super::*;
use crate::{
    cloud::is_link_to_folder, enumerate::scan, path::wide_path, CancellationToken, WatchEvent,
    Watcher,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Condvar, Mutex, RwLock,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Storage::FileSystem::{
            FindClose, FindFirstFileW, GetDriveTypeW, GetLogicalDrives, FILE_ATTRIBUTE_DIRECTORY,
            FILE_ATTRIBUTE_REPARSE_POINT, WIN32_FIND_DATAW,
        },
        System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL},
    },
};

pub type IdleCheck = Arc<dyn Fn() -> bool + Send + Sync>;

pub struct IndexConfig {
    pub roots: Option<Vec<PathBuf>>,
    pub excluded: Vec<PathBuf>,
    pub file: PathBuf,
    pub diagnostics: Option<PathBuf>,
    pub idle_check: IdleCheck,
}

#[derive(Clone, Debug, Default)]
pub struct IndexState {
    pub ready: bool,
    pub scanning: bool,
    pub entries: usize,
    pub dirs: usize,
    pub distinct: usize,
    pub roots: usize,
    pub loads: usize,
    pub usn_runs: usize,
    pub usn_fallback: bool,
    pub saves: usize,
}

#[derive(Debug)]
pub enum IndexEvent {
    /// State transitions wake consumers; an idle service needs no UI polling timer.
    State(IndexState),
    Error,
    Load {
        ms: f64,
        status: LoadStatus,
        entries: usize,
        dirs: usize,
        distinct: usize,
        bytes: usize,
    },
    Usn {
        ms: f64,
        volume: PathBuf,
        records: usize,
        dirty_dirs: usize,
        fallback: bool,
    },
    Scan {
        ms: f64,
        entries: usize,
        dirs: usize,
        threads: usize,
        hdd_gated: bool,
    },
    Save {
        ms: f64,
        entries: usize,
        bytes: usize,
    },
}

const DEFAULT_SAVE_COOLDOWN: Duration = Duration::from_secs(60);
const DEFAULT_EVICT_IDLE: Duration = Duration::from_secs(120);
const SAVE_RETRY: Duration = Duration::from_secs(5);
const MAX_PENDING_DIRTY: usize = 16_384;
/// Searches take the index as it is this long after a change, because some folders answer slowly.
const OWN_CHANGES_LIMIT: Duration = Duration::from_secs(2);
const RESCAN_QUIET: Duration = Duration::from_secs(10);
const RESCAN_COOLDOWN: Duration = Duration::from_secs(5 * 60);
/// Large volumes wait longer, so repeated overflow plus searching spends at most ~1/11 of the time scanning.
const RESCAN_COST_FACTOR: u32 = 10;
/// HDD scans pause while the user is active; that waiting must not postpone recovery for hours.
const RESCAN_COOLDOWN_MAX: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Copy)]
struct RescanTiming {
    quiet: Duration,
    cooldown: Duration,
}

impl RescanTiming {
    fn cooldown_after(self, took: Duration) -> Duration {
        took.saturating_mul(RESCAN_COST_FACTOR)
            .min(RESCAN_COOLDOWN_MAX)
            .max(self.cooldown)
    }
}

/// When the last full scan ended and how long it took.
type LastScan = Option<(Instant, Duration)>;

const DEFAULT_RESCAN: RescanTiming = RescanTiming {
    quiet: RESCAN_QUIET,
    cooldown: RESCAN_COOLDOWN,
};

#[derive(Default)]
struct PendingState {
    stop: bool,
    dormant: bool,
    rebuild: bool,
    load_requested: bool,
    overflow: Option<Instant>,
    // One worker wake to persist the marker, even if more signals arrive.
    mark_overflow: bool,
    save_now: bool,
    dirty: HashSet<PathBuf>,
    dirty_since: Option<Instant>,
    own_changes: OwnChanges,
}

/// How far the changes that this program has made itself have come.
#[derive(Default)]
struct OwnChanges {
    reported: u64,
    last_reported: Option<Instant>,
    taken: u64,
    indexed: u64,
}

#[derive(Default)]
struct Work {
    stop: bool,
    rebuild: bool,
    load_requested: bool,
    save_now: bool,
    dirty: HashSet<PathBuf>,
}

#[derive(Default)]
struct Pending {
    state: Mutex<PendingState>,
    wake: Condvar,
    own_changes_indexed: Condvar,
}

impl Pending {
    fn set_dormant(&self, dormant: bool) {
        let mut state = self.state.lock().unwrap();
        state.dormant = dormant;
        if !dormant && !state.dirty.is_empty() && state.dirty_since.is_none() {
            state.dirty_since = Some(Instant::now());
        }
    }

    fn rebuild(&self) {
        let mut state = self.state.lock().unwrap();
        state.rebuild = true;
        state.dirty.clear();
        state.dirty_since = None;
        self.wake.notify_one();
    }

    fn overflow(&self) {
        self.overflow_locked(&mut self.state.lock().unwrap());
    }

    fn overflow_locked(&self, state: &mut PendingState) {
        if state.stop || state.rebuild {
            return;
        }
        if state.overflow.replace(Instant::now()).is_none() {
            state.dirty.clear();
            state.dirty_since = None;
            state.mark_overflow = true;
            self.wake.notify_one();
        }
    }

    fn dirty(&self, paths: impl IntoIterator<Item = PathBuf>) {
        self.dirty_locked(&mut self.state.lock().unwrap(), paths);
    }

    fn dirty_locked(&self, state: &mut PendingState, paths: impl IntoIterator<Item = PathBuf>) {
        if state.stop || state.rebuild || state.overflow.is_some() {
            return;
        }
        let was_empty = state.dirty.is_empty();
        for path in paths {
            if state.dirty.len() == MAX_PENDING_DIRTY && !state.dirty.contains(&path) {
                self.overflow_locked(state);
                return;
            }
            state.dirty.insert(path);
        }
        if !state.dormant && was_empty && !state.dirty.is_empty() {
            state.dirty_since = Some(Instant::now());
            self.wake.notify_one();
        }
    }

    /// Like [`Self::dirty`], but the folders are read at once and the next search waits for it.
    fn own_change(&self, folders: Vec<PathBuf>) {
        let mut state = self.state.lock().unwrap();
        self.dirty_locked(&mut state, folders);
        // Without a folder in the queue a full scan is due, which reads everything.
        if !state.dirty.is_empty() {
            state.own_changes.reported += 1;
            state.own_changes.last_reported = Some(Instant::now());
            self.wake.notify_one();
        }
    }

    /// The published index has all that the worker has taken.
    fn finish_own_changes(&self) {
        let own = &mut self.state.lock().unwrap().own_changes;
        own.indexed = own.taken;
        self.own_changes_indexed.notify_all();
    }

    fn wait_for_own_changes(&self, cancel: &CancellationToken) {
        let mut state = self.state.lock().unwrap();
        let wanted = state.own_changes.reported;
        let Some(changed) = state.own_changes.last_reported else {
            return;
        };
        // An index that is not in memory reads them while it loads.
        while state.own_changes.indexed < wanted
            && !state.dormant
            && !state.stop
            && !cancel.is_cancelled()
            && changed.elapsed() < OWN_CHANGES_LIMIT
        {
            state = self
                .own_changes_indexed
                .wait_timeout(state, Duration::from_millis(25))
                .unwrap()
                .0;
        }
    }

    fn take_work(state: &mut PendingState) -> Work {
        let work = Work {
            stop: state.stop,
            rebuild: std::mem::take(&mut state.rebuild),
            load_requested: std::mem::take(&mut state.load_requested),
            save_now: std::mem::take(&mut state.save_now),
            dirty: std::mem::take(&mut state.dirty),
        };
        state.dirty_since = None;
        state.own_changes.taken = state.own_changes.reported;
        work
    }

    fn wait(&self, batch: Duration, checkpoint: Option<Instant>, evict: Option<Instant>) -> Work {
        let mut state = self.state.lock().unwrap();
        loop {
            if state.stop || state.mark_overflow || (!state.dormant && state.overflow.is_some()) {
                return Self::take_work(&mut state);
            }
            if state.dormant {
                if state.rebuild || state.load_requested || state.save_now {
                    return Self::take_work(&mut state);
                }
                state = self.wake.wait(state).unwrap();
                continue;
            }
            let due = state.dirty_since.map(|t| t + batch);
            let now = Instant::now();
            if state.own_changes.taken < state.own_changes.reported
                || state.rebuild
                || state.save_now
                || state.load_requested
                || due.is_some_and(|t| t <= now)
            {
                return Self::take_work(&mut state);
            }
            // A checkpoint or eviction wake must not restart (or shorten) the live batch.
            state = match due.into_iter().chain(checkpoint).chain(evict).min() {
                Some(t) if t <= now => return Work::default(),
                Some(t) => self.wake.wait_timeout(state, t - now).unwrap().0,
                None => self.wake.wait(state).unwrap(),
            };
        }
    }
}

#[derive(Default)]
struct ScopeMeta {
    initialized: bool,
    roots: Vec<PathBuf>,
    excluded: Vec<PathBuf>,
}

impl ScopeMeta {
    fn may_cover(&self, path: &Path) -> bool {
        if !self.initialized {
            return true;
        }
        if skipped(path, &self.excluded) {
            return false;
        }
        let target = key(path);
        self.roots.iter().any(|root| target.starts_with(root))
    }
}

#[derive(Default)]
struct LoadGateState {
    generation: u64,
    loading: bool,
    closed: bool,
}

#[derive(Default)]
struct LoadGate {
    state: Mutex<LoadGateState>,
    cv: Condvar,
}

impl LoadGate {
    fn finish(&self, close: bool) {
        let mut gate = self.state.lock().unwrap();
        gate.generation = gate.generation.wrapping_add(1);
        gate.loading = false;
        if close {
            gate.closed = true;
        }
        self.cv.notify_all();
    }
}

struct Shared {
    file: PathBuf,
    snapshot: RwLock<Option<Arc<IndexSnapshot>>>,
    meta: RwLock<ScopeMeta>,
    state: Mutex<IndexState>,
    stop: CancellationToken,
    disk_io: Mutex<()>,
    pending: Arc<Pending>,
    load_gate: LoadGate,
    origin: Instant,
    last_access_ms: AtomicU64,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            file: PathBuf::new(),
            snapshot: RwLock::default(),
            meta: RwLock::default(),
            state: Mutex::default(),
            stop: CancellationToken::default(),
            disk_io: Mutex::default(),
            pending: Arc::default(),
            load_gate: LoadGate::default(),
            origin: Instant::now(),
            last_access_ms: AtomicU64::new(0),
        }
    }
}

impl Shared {
    fn persist_overflow(&self) -> io::Result<()> {
        // Also serves as the disk I/O barrier before a replacement service starts.
        let _io = self.disk_io.lock().unwrap_or_else(|e| e.into_inner());
        let mut pending = self.pending.state.lock().unwrap();
        if std::mem::take(&mut pending.mark_overflow) {
            drop(pending);
            disk::save_overflow(&self.file)?;
        }
        Ok(())
    }

    fn begin_scan(&self, forced: bool, last_scan: LastScan, timing: RescanTiming) -> bool {
        let mut pending = self.pending.state.lock().unwrap();
        if !forced
            && (!pending
                .overflow
                .is_some_and(|t| t.elapsed() >= timing.quiet)
                || last_scan.is_some_and(|(end, took)| end.elapsed() < timing.cooldown_after(took)))
        {
            return false;
        }
        // Invalidate before consuming the debt. Searches see either overflow or scanning.
        if pending.overflow.take().is_some() {
            self.snapshot.write().unwrap().take();
        }
        self.state.lock().unwrap().scanning = true;
        pending.dirty.clear();
        pending.dirty_since = None;
        pending.rebuild = false;
        drop(pending);
        self.load_gate.finish(false);
        true
    }

    fn touch_access(&self) {
        let ms = self.origin.elapsed().as_millis().min(u64::MAX as u128) as u64;
        self.last_access_ms.store(ms, Ordering::Release);
    }

    fn last_access(&self) -> Instant {
        self.origin + Duration::from_millis(self.last_access_ms.load(Ordering::Acquire))
    }
}

pub struct IndexService {
    shared: Arc<Shared>,
}

impl IndexService {
    pub fn start(
        config: IndexConfig,
        report: impl Fn(IndexEvent) + Send + 'static,
    ) -> io::Result<Self> {
        Self::start_with_timing(
            config,
            report,
            Duration::from_secs(1),
            DEFAULT_SAVE_COOLDOWN,
            DEFAULT_EVICT_IDLE,
            DEFAULT_RESCAN,
        )
    }

    fn start_with_timing(
        config: IndexConfig,
        report: impl Fn(IndexEvent) + Send + 'static,
        batch: Duration,
        save_cooldown: Duration,
        evict_idle: Duration,
        rescan: RescanTiming,
    ) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            file: config.file.clone(),
            ..Default::default()
        });
        let owner = shared.clone();
        thread::Builder::new()
            .name("name-index".into())
            .spawn(move || {
                run(
                    config,
                    &owner,
                    batch,
                    save_cooldown,
                    evict_idle,
                    rescan,
                    report,
                )
            })?;
        Ok(Self { shared })
    }

    /// Returns a snapshot covering `root`, lazily loading the saved index from disk if dormant.
    /// Never wakes or loads the index if `root` is outside configured roots or excluded.
    pub fn snapshot_for(
        &self,
        root: &Path,
        cancel: &CancellationToken,
    ) -> Option<Arc<IndexSnapshot>> {
        self.load_or_get(Some(root), cancel)
    }

    /// Returns the active snapshot, lazily loading the saved index from disk if dormant.
    pub fn snapshot(&self) -> Option<Arc<IndexSnapshot>> {
        self.snapshot_until(&CancellationToken::default())
    }

    /// Like [`Self::snapshot`], but stops waiting for the disk once `cancel` is set.
    pub fn snapshot_until(&self, cancel: &CancellationToken) -> Option<Arc<IndexSnapshot>> {
        self.load_or_get(None, cancel)
    }

    fn load_or_get(
        &self,
        root: Option<&Path>,
        cancel: &CancellationToken,
    ) -> Option<Arc<IndexSnapshot>> {
        if self.shared.stop.is_cancelled() || cancel.is_cancelled() {
            return None;
        }
        if root.is_some_and(|r| !self.shared.meta.read().unwrap().may_cover(r)) {
            return None;
        }
        self.shared.pending.wait_for_own_changes(cancel);
        let mut gate = self.shared.load_gate.state.lock().unwrap();
        if gate.closed || self.shared.stop.is_cancelled() || cancel.is_cancelled() {
            return None;
        }
        let start_gen = gate.generation;
        {
            let mut pending = self.shared.pending.state.lock().unwrap();
            if pending.overflow.is_none() {
                if let Some(snap) = self.shared.snapshot.read().unwrap().clone() {
                    self.shared.touch_access();
                    drop(pending);
                    drop(gate);
                    return root.is_none_or(|r| snap.is_root_covered(r)).then_some(snap);
                }
            }
            let state = self.shared.state.lock().unwrap();
            if !state.ready || state.scanning {
                return None;
            }
            if !gate.loading {
                gate.loading = true;
                pending.load_requested = true;
                self.shared.pending.wake.notify_one();
            }
            if pending.overflow.is_some() {
                return None;
            }
        }

        while gate.generation == start_gen
            && !gate.closed
            && !self.shared.stop.is_cancelled()
            && !cancel.is_cancelled()
        {
            gate = self
                .shared
                .load_gate
                .cv
                .wait_timeout(gate, Duration::from_millis(25))
                .unwrap()
                .0;
        }
        drop(gate);
        if self.shared.stop.is_cancelled() || cancel.is_cancelled() {
            return None;
        }
        let pending = self.shared.pending.state.lock().unwrap();
        if pending.overflow.is_some() {
            return None;
        }
        let snap = self.shared.snapshot.read().unwrap().clone()?;
        drop(pending);
        self.shared.touch_access();
        root.is_none_or(|r| snap.is_root_covered(r)).then_some(snap)
    }

    pub fn is_root_covered(&self, p: &Path) -> bool {
        self.snapshot_for(p, &CancellationToken::default())
            .is_some()
    }

    pub fn state(&self) -> IndexState {
        self.shared.state.lock().unwrap().clone()
    }

    pub fn rebuild(&self) {
        self.shared.pending.rebuild();
    }

    /// This program has just changed something in `folders`. Windows reports that too, but only
    /// after the next search, which would then show what was there before.
    pub fn folders_changed(&self, folders: &[PathBuf]) {
        let covered: Vec<_> = {
            let meta = self.shared.meta.read().unwrap();
            let covered = folders.iter().filter(|folder| meta.may_cover(folder));
            covered.map(|folder| key(folder)).collect()
        };
        if !covered.is_empty() {
            self.shared.pending.own_change(covered);
        }
    }

    pub fn save(&self) {
        self.shared.pending.state.lock().unwrap().save_now = true;
        self.shared.pending.wake.notify_one();
    }

    pub fn shutdown(&self) {
        self.shared.stop.cancel();
        self.shared.pending.state.lock().unwrap().stop = true;
        self.shared.pending.wake.notify_one();
        self.shared.load_gate.finish(true);
    }

    /// Cancel scans, then finish any current local file operation. No scanner is joined.
    pub fn release(&self) {
        self.shutdown();
        let _ = self.shared.persist_overflow();
    }
}

impl Drop for IndexService {
    fn drop(&mut self) {
        self.shutdown()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::tests::fixture;
    use std::fs;

    mod cloud;

    /// Hang guard only: every wait below ends on its real condition. The index threads run
    /// below normal priority, so a busy machine can hold them back for seconds.
    const HANG: Duration = Duration::from_secs(120);

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < HANG, "{what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_for(events: &mpsc::Receiver<IndexEvent>, done: impl Fn(&IndexState) -> bool) {
        let until = Instant::now() + HANG;
        loop {
            if let IndexEvent::State(state) = events
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .unwrap()
            {
                if done(&state) {
                    return;
                }
            }
        }
    }

    fn live(
        cooldown: Duration,
    ) -> (
        oriel_core::test_root::TestDir,
        IndexService,
        mpsc::Receiver<IndexEvent>,
        PathBuf,
        PathBuf,
    ) {
        live_with_evict(cooldown, Duration::from_secs(3600), |_, _| {})
    }

    /// `after_first_save` runs on the index thread, before it considers eviction.
    fn live_with_evict(
        cooldown: Duration,
        evict_idle: Duration,
        after_first_save: impl Fn(&Shared, &Path) + Send + 'static,
    ) -> (
        oriel_core::test_root::TestDir,
        IndexService,
        mpsc::Receiver<IndexEvent>,
        PathBuf,
        PathBuf,
    ) {
        let guard = fixture();
        let p = guard.path();
        let root = p.join("tree");
        let file = p.join("index.bin");
        fs::create_dir(&root).unwrap();
        for i in 0..64 {
            fs::write(root.join(format!("{i}.txt")), b"x").unwrap();
        }
        let (tx, events) = mpsc::channel();
        let (send_shared, shared) = mpsc::channel::<Arc<Shared>>();
        let tree = root.clone();
        let service = IndexService::start_with_timing(
            IndexConfig {
                roots: Some(vec![root.clone()]),
                excluded: vec![],
                file: file.clone(),
                diagnostics: None,
                idle_check: Arc::new(|| true),
            },
            move |e| {
                if matches!(e, IndexEvent::Save { .. }) {
                    // Sent once; later saves find the channel closed.
                    if let Ok(shared) = shared.recv() {
                        after_first_save(&shared, &tree);
                    }
                }
                let _ = tx.send(e);
            },
            Duration::from_millis(10),
            cooldown,
            evict_idle,
            DEFAULT_RESCAN,
        )
        .unwrap();
        send_shared.send(service.shared.clone()).unwrap();
        drop(send_shared);
        wait_for(&events, |s| s.saves == 1);
        (guard, service, events, root, file)
    }

    fn refresh(service: &IndexService, events: &mpsc::Receiver<IndexEvent>, path: &Path) {
        service.shared.pending.dirty([path.to_owned()]);
        wait_for(events, |s| s.scanning);
        wait_for(events, |s| !s.scanning);
    }

    #[test]
    fn unchanged_directory_refresh_reuses_rows_and_skips_save() {
        let (_guard, service, events, root, file) = live(Duration::ZERO);
        let before = service.snapshot().unwrap();
        let mtime = fs::metadata(&file).unwrap().modified().unwrap();
        refresh(&service, &events, &root);
        let after = service.snapshot().unwrap();
        assert!(Arc::ptr_eq(&before, &after));
        assert_eq!(after.flags.len(), 65);
        assert!(after.flags.iter().all(|f| f & DEAD == 0));
        assert_eq!(service.state().saves, 1);
        assert_eq!(fs::metadata(file).unwrap().modified().unwrap(), mtime);
    }

    /// An index that reads a reported change only after an hour, so that nothing but
    /// `folders_changed` can bring it into a search of the test in time.
    fn slow_to_follow(root: &Path, file: &Path) -> IndexService {
        IndexService::start_with_timing(
            IndexConfig {
                roots: Some(vec![root.to_owned()]),
                excluded: vec![],
                file: file.to_owned(),
                diagnostics: None,
                idle_check: Arc::new(|| true),
            },
            |_| {},
            Duration::from_secs(3600),
            Duration::ZERO,
            Duration::from_secs(3600),
            DEFAULT_RESCAN,
        )
        .unwrap()
    }

    #[test]
    fn a_search_right_after_a_change_by_this_program_shows_it() {
        let (_guard, first, _events, root, file) = live(Duration::ZERO);
        first.release();
        let service = slow_to_follow(&root, &file);
        snapshot_when(&service, "the index was not loaded", |_| true);

        fs::write(root.join("made.txt"), b"x").unwrap();
        fs::remove_file(root.join("3.txt")).unwrap();
        service.folders_changed(std::slice::from_ref(&root));
        let after = snapshot_when(&service, "no index", |_| true);
        assert!(finds(&after, &root, "made.txt"));
        assert!(!finds(&after, &root, "3.txt"));
    }

    #[test]
    fn an_index_that_is_not_in_memory_loads_with_the_changes_of_this_program() {
        let (_guard, first, _events, root, file) = live(Duration::ZERO);
        first.release();
        let service = slow_to_follow(&root, &file);
        wait_until("the index did not start", || service.state().ready);

        fs::write(root.join("made.txt"), b"x").unwrap();
        let changed = Instant::now();
        service.folders_changed(std::slice::from_ref(&root));
        let loaded = snapshot_when(&service, "no index", |_| true);
        assert!(finds(&loaded, &root, "made.txt"));
        assert!(changed.elapsed() < OWN_CHANGES_LIMIT, "it only loads");
    }

    #[test]
    fn a_search_does_not_wait_forever_for_a_change_of_this_program() {
        // Nothing reads the folders here, like a drive that does not answer.
        let service = IndexService {
            shared: Arc::default(),
        };
        *service.shared.snapshot.write().unwrap() = Some(Arc::default());
        let start = Instant::now();
        assert!(service.snapshot().is_some());
        assert!(start.elapsed() < OWN_CHANGES_LIMIT, "nothing was reported");

        let changed = Instant::now();
        service.folders_changed(&[PathBuf::from(r"D:\work")]);
        let cancelled = CancellationToken::default();
        let cancel_soon = cancelled.clone();
        let canceller = thread::spawn(move || cancel_soon.cancel());
        assert!(service.snapshot_until(&cancelled).is_none());
        assert!(changed.elapsed() < OWN_CHANGES_LIMIT, "a cancelled search");
        canceller.join().unwrap();

        assert!(service.snapshot().is_some());
        assert!(changed.elapsed() >= OWN_CHANGES_LIMIT);
        let start = Instant::now();
        assert!(service.snapshot().is_some());
        assert!(
            start.elapsed() < OWN_CHANGES_LIMIT,
            "only once for a change"
        );
    }

    #[test]
    fn a_change_outside_of_the_index_keeps_no_search_waiting() {
        let service = IndexService {
            shared: Arc::default(),
        };
        {
            let mut meta = service.shared.meta.write().unwrap();
            meta.initialized = true;
            meta.roots = vec![key(Path::new(r"D:\work"))];
        }
        service.folders_changed(&[PathBuf::from(r"E:\work"), PathBuf::from("archive://a.zip")]);
        let pending = service.shared.pending.state.lock().unwrap();
        assert_eq!(pending.own_changes.reported, 0);
        assert!(pending.dirty.is_empty());
    }

    #[test]
    fn missing_dirty_parent_does_not_save() {
        let (_guard, service, events, root, _) = live(Duration::ZERO);
        let before = service.snapshot().unwrap();
        refresh(&service, &events, &root.join("unknown"));
        assert!(Arc::ptr_eq(&before, &service.snapshot().unwrap()));
        assert_eq!(service.state().saves, 1);
    }

    #[test]
    fn single_file_change_preserves_siblings() {
        let (_guard, service, events, root, _) = live(Duration::ZERO);
        let before = service.snapshot().unwrap();
        fs::write(root.join("3.txt"), b"larger").unwrap();
        wait_for(&events, |s| s.saves == 2);
        let after = service.snapshot().unwrap();
        assert_eq!(before.flags, after.flags);
        assert_eq!(before.name, after.name);
        assert_eq!(before.parent, after.parent);
        for i in 0..after.size.len() {
            if before.text(i) == "3.txt" {
                assert_eq!(after.size[i], 6);
            } else {
                assert_eq!(before.size[i], after.size[i]);
                assert_eq!(before.modified_ticks[i], after.modified_ticks[i]);
            }
        }
    }

    #[test]
    fn continuous_changes_coalesce_checkpoints() {
        const COOLDOWN: Duration = Duration::from_millis(500);
        let start = Instant::now();
        let (_guard, service, events, root, file) = live(COOLDOWN);
        // One save per cooldown at most, however slow the machine is.
        let bounded = || {
            let saves = service.state().saves as u128;
            let elapsed = start.elapsed();
            assert!(
                saves <= 1 + elapsed.as_millis() / COOLDOWN.as_millis(),
                "{saves} saves in {elapsed:?}"
            );
        };
        for size in 2..=5 {
            fs::write(root.join("3.txt"), vec![0; size]).unwrap();
            // Drive the service directly. The OS watcher has its own 300 ms debounce.
            service.shared.pending.dirty([key(&root)]);
            wait_until("change not published", || {
                service.snapshot().is_some_and(|s| {
                    s.query_subtree(&root, true, 100)
                        .iter()
                        .any(|r| r.name.as_str() == "3.txt" && r.size == size as u64)
                })
            });
            bounded();
        }
        // The last change reaches the disk without another event.
        wait_for(&events, |s| {
            s.saves >= 2
                && disk::load(&file, &CancellationToken::default())
                    .1
                    .is_some_and(|saved| saved.size.contains(&5))
        });
        bounded();
    }

    #[test]
    fn renamed_directory_and_dirty_descendants_keep_their_rows() {
        let (_guard, service, _events, root, _) = live(Duration::ZERO);
        let old = root.join("old");
        let new = root.join("new");
        fs::create_dir_all(old.join("child")).unwrap();
        fs::write(old.join("child/Test.txt"), b"x").unwrap();
        // The OS watcher reports the same changes in its own batches, so the number of saves
        // says nothing about which change is in: wait for the row itself.
        let indexed = |name: &str, size: u64| {
            let snap = service.snapshot()?;
            let row = (0..snap.flags.len()).find(|&i| {
                snap.flags[i] & DEAD == 0 && snap.text(i) == name && snap.size[i] == size
            })?;
            Some((snap, row))
        };
        service.shared.pending.dirty([key(&root)]);
        wait_until("new file not indexed", || indexed("Test.txt", 1).is_some());
        let (before, row) = indexed("Test.txt", 1).unwrap();
        let child = before.lookup_dir(&old.join("child")).unwrap();
        // As a USN catch-up would deliver it.
        let paths = [root.clone(), old.clone(), old.join("child")];
        in_one_batch(&service, &paths, || {
            fs::rename(&old, &new).unwrap();
            fs::rename(new.join("child/Test.txt"), new.join("child/TEST.txt")).unwrap();
            fs::write(new.join("child/TEST.txt"), b"updated").unwrap();
        });
        wait_until("rename not indexed", || indexed("TEST.txt", 7).is_some());
        let (after, renamed) = indexed("TEST.txt", 7).unwrap();
        assert_eq!(renamed, row);
        assert_eq!(after.lookup_dir(&new.join("child")), Some(child));
        assert!(!after.is_root_covered(&old));
        assert_eq!(after.flags.len(), before.flags.len());
    }

    /// Makes the change and reports `paths` as one batch: the lock keeps the watcher and the index
    /// thread from seeing the changes one by one.
    fn in_one_batch(service: &IndexService, paths: &[PathBuf], change: impl FnOnce()) {
        let mut pending = service.shared.pending.state.lock().unwrap();
        change();
        pending.dirty.extend(paths.iter().map(|p| key(p)));
        pending.dirty_since.get_or_insert_with(Instant::now);
        drop(pending);
        service.shared.pending.wake.notify_one();
    }

    fn finds(s: &IndexSnapshot, root: &Path, name: &str) -> bool {
        s.query_subtree(root, true, 1000)
            .iter()
            .any(|r| r.name.as_str() == name)
    }

    fn snapshot_when(
        service: &IndexService,
        what: &str,
        done: impl Fn(&IndexSnapshot) -> bool,
    ) -> Arc<IndexSnapshot> {
        let found = std::cell::RefCell::new(None);
        wait_until(what, || {
            *found.borrow_mut() = service.snapshot().filter(|s| done(s));
            found.borrow().is_some()
        });
        found.into_inner().unwrap()
    }

    /// `live` plus an indexed `old/child/a.txt`.
    fn live_with_child() -> (
        oriel_core::test_root::TestDir,
        IndexService,
        mpsc::Receiver<IndexEvent>,
        PathBuf,
        PathBuf,
    ) {
        let (guard, service, events, root, file) = live(Duration::ZERO);
        in_one_batch(&service, std::slice::from_ref(&root), || {
            fs::create_dir_all(root.join("old/child")).unwrap();
            fs::write(root.join("old/child/a.txt"), b"x").unwrap();
        });
        snapshot_when(&service, "setup not indexed", |s| finds(s, &root, "a.txt"));
        (guard, service, events, root, file)
    }

    // The OS watcher reports the same change again and would hide a loss here: the first snapshot
    // that knows the new name must already have the new file.
    #[test]
    fn change_inside_a_just_renamed_directory_is_indexed() {
        let (_guard, service, _events, root, _) = live_with_child();
        let before = service.snapshot().unwrap();
        let child = before.lookup_dir(&root.join("old/child")).unwrap();
        let new = root.join("new");
        let paths = [root.clone(), new.clone(), new.join("child")];
        in_one_batch(&service, &paths, || {
            fs::rename(root.join("old"), &new).unwrap();
            fs::write(new.join("child/b.txt"), b"y").unwrap();
        });
        let after = snapshot_when(&service, "rename not indexed", |s| {
            s.lookup_dir(&new).is_some()
        });
        assert!(finds(&after, &root, "b.txt"));
        assert!(finds(&after, &root, "a.txt"));
        assert_eq!(after.lookup_dir(&new.join("child")), Some(child));
        assert_eq!(after.flags.len(), before.flags.len() + 1);
    }

    #[test]
    fn change_below_two_just_renamed_directories_is_indexed() {
        let (_guard, service, _events, root, _) = live_with_child();
        let new = root.join("new");
        let paths = [root.clone(), new.clone(), new.join("kid")];
        in_one_batch(&service, &paths, || {
            fs::rename(root.join("old"), &new).unwrap();
            fs::rename(new.join("child"), new.join("kid")).unwrap();
            fs::write(new.join("kid/b.txt"), b"y").unwrap();
        });
        let after = snapshot_when(&service, "b.txt lost", |s| finds(s, &root, "b.txt"));
        assert!(finds(&after, &new.join("kid"), "a.txt"));
    }

    // Evicted, not restarted: the first load after a start also reads the USN journal, later
    // loads have only the reported paths.
    #[test]
    fn change_inside_a_directory_renamed_while_dormant_is_indexed_on_load() {
        let (_guard, service, _events, root, _) = live_with_evict(
            Duration::ZERO,
            Duration::from_millis(150),
            |shared, root| {
                fs::create_dir_all(root.join("old/child")).unwrap();
                fs::write(root.join("old/child/a.txt"), b"x").unwrap();
                shared.pending.dirty([key(root)]);
            },
        );
        wait_until("snapshot did not evict", || {
            service.shared.snapshot.read().unwrap().is_none()
        });
        let new = root.join("new");
        let paths = [root.clone(), new.clone(), new.join("child")];
        in_one_batch(&service, &paths, || {
            fs::rename(root.join("old"), &new).unwrap();
            fs::write(new.join("child/b.txt"), b"y").unwrap();
        });
        let loaded = snapshot_when(&service, "index not loaded", |_| true);
        assert!(finds(&loaded, &root, "b.txt"));
        assert!(finds(&loaded, &new.join("child"), "a.txt"));
    }

    // The index gets to the changed directory only after its parent was renamed, and the rename
    // itself is reported in a later batch.
    #[test]
    fn directory_renamed_before_its_change_was_read_stays_searchable() {
        let (_guard, service, _events, root, _) = live_with_child();
        let new = root.join("new");
        in_one_batch(&service, &[root.join("old/child")], || {
            fs::write(root.join("old/child/b.txt"), b"y").unwrap();
            fs::rename(root.join("old"), &new).unwrap();
        });
        let after = snapshot_when(&service, "b.txt lost", |s| finds(s, &root, "b.txt"));
        assert!(finds(&after, &new.join("child"), "a.txt"));
    }

    #[test]
    fn deleted_directory_leaves_the_index_without_its_parent_being_reported() {
        let (_guard, service, _events, root, _) = live_with_child();
        in_one_batch(&service, &[root.join("old/child")], || {
            fs::remove_dir_all(root.join("old")).unwrap();
        });
        let after = snapshot_when(&service, "deleted file still indexed", |s| {
            !finds(s, &root, "a.txt")
        });
        assert!(!finds(&after, &root, "old"));
        assert!(finds(&after, &root, "3.txt"));
    }

    type Listing = Option<Vec<Item>>;

    /// A pool whose reads go through `read`, so a test can change the tree at an exact point.
    fn scripted_pool(
        mut read: impl FnMut(&Path, &dyn Fn() -> Listing) -> Listing + Send + 'static,
    ) -> Pool {
        let (tx, jobs) = mpsc::channel::<Job>();
        let (results, rx) = mpsc::channel();
        thread::spawn(move || {
            let config = IndexConfig {
                roots: None,
                excluded: vec![],
                file: PathBuf::new(),
                diagnostics: None,
                idle_check: Arc::new(|| true),
            };
            for job in jobs {
                let rows = read(&job.path, &|| {
                    listing(&job, &config, &CancellationToken::default())
                });
                if results.send((job, rows)).is_err() {
                    break;
                }
            }
        });
        Pool { tx, rx }
    }

    /// A full scan of `root`, as `run` does it.
    fn scan_all(pool: &Pool, root: &Path) -> Arc<IndexSnapshot> {
        let mut s = IndexSnapshot::default();
        let mut intern = StringInterner::with_capacity(16);
        let entry = s.push_with(&mut intern, ROOT, "", DIR, 0, 0);
        s.roots.push(Root {
            path: key(root),
            entry,
            volume: PathBuf::new(),
            serial: 0,
            journal: 0,
            next: 0,
        });
        let jobs = VecDeque::from([Job {
            entry,
            path: key(root),
            gated: false,
        }]);
        pool.populate(&mut s, &mut intern, jobs, &CancellationToken::default())
            .unwrap();
        s.finalize_ids();
        s.reindex();
        Arc::new(s)
    }

    /// Refreshes `paths` as if the watcher had reported them; true if the index changed.
    fn apply_report(pool: &Pool, s: &mut Arc<IndexSnapshot>, paths: &[PathBuf]) -> bool {
        let paths = paths.iter().map(|p| key(p)).collect();
        pool.refresh_reported_paths(s, paths, |_| false, &CancellationToken::default())
            .unwrap()
    }

    // An unpacker writes to a temporary name and renames it while the index reads it.
    #[test]
    fn directory_renamed_during_its_first_read_is_read_under_the_new_name() {
        let mut lost = Vec::new();
        for (full_scan, renamed_before) in [
            (false, "tmp"),
            (false, "tmp/sub"),
            (true, "tmp"),
            (true, "tmp/sub"),
        ] {
            let guard = fixture();
            let root = guard.path().to_owned();
            let (temporary, finished) = (root.join("tmp"), root.join("final"));
            let unpack = || {
                fs::create_dir_all(temporary.join("sub/deep")).unwrap();
                fs::write(temporary.join("sub/deep/a.txt"), b"x").unwrap();
            };
            if full_scan {
                unpack();
            }
            let trigger = key(&root.join(renamed_before));
            let (from, to) = (temporary.clone(), finished.clone());
            let pool = scripted_pool(move |path, read_directory| {
                if key(path) == trigger && from.exists() {
                    fs::rename(&from, &to).unwrap();
                }
                read_directory()
            });
            let mut s = scan_all(&pool, &root);
            if !full_scan {
                unpack();
                apply_report(&pool, &mut s, std::slice::from_ref(&root));
            }
            assert!(finished.exists() && !finds(&s, &root, "a.txt"));
            // The watcher's report of the rename.
            apply_report(&pool, &mut s, std::slice::from_ref(&root));
            let found = finds(&s, &finished.join("sub"), "a.txt")
                && s.lookup_dir(&finished.join("sub/deep")).is_some();
            if !found {
                lost.push((full_scan, renamed_before));
            }
        }
        assert_eq!(lost, []);
    }

    #[test]
    fn unreadable_directory_is_read_again_only_after_a_rename() {
        let guard = fixture();
        let root = guard.path().to_owned();
        fs::create_dir_all(root.join("old/denied")).unwrap();
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let read_count = reads.clone();
        let pool = scripted_pool(move |path, read_directory| {
            if path.ends_with("denied") {
                read_count.fetch_add(1, Ordering::Relaxed);
                return None;
            }
            read_directory()
        });
        let mut s = scan_all(&pool, &root);
        let reads_by_first_scan = reads.load(Ordering::Relaxed);
        for i in 0..3 {
            fs::write(root.join(format!("old/{i}.txt")), b"x").unwrap();
            let paths = [root.clone(), root.join("old"), root.join("old/denied")];
            assert!(apply_report(&pool, &mut s, &paths));
        }
        assert_eq!(reads.load(Ordering::Relaxed), reads_by_first_scan);
        fs::rename(root.join("old"), root.join("new")).unwrap();
        assert!(apply_report(&pool, &mut s, std::slice::from_ref(&root)));
        assert_eq!(reads.load(Ordering::Relaxed), reads_by_first_scan + 1);
        assert!(s.lookup_dir(&root.join("new/denied")).is_none());
        assert!(finds(&s, &root.join("new"), "2.txt"));
    }

    #[test]
    fn directory_renamed_away_and_back_during_a_read_stays_searchable() {
        // It is back either before the failed read is looked into, or only when its parent is read.
        for back_at_once in [true, false] {
            let guard = fixture();
            let root = guard.path().to_owned();
            let (home, away) = (root.join("old"), root.join("away"));
            fs::create_dir_all(home.join("child")).unwrap();
            fs::write(home.join("child/a.txt"), b"x").unwrap();
            let leave_on_next_read = Arc::new(std::sync::atomic::AtomicBool::new(false));

            let leave = leave_on_next_read.clone();
            let (child_key, root_key) = (key(&home.join("child")), key(&root));
            let (from, to) = (home.clone(), away.clone());
            let pool = scripted_pool(move |path, read_directory| {
                if key(path) == child_key && leave.swap(false, Ordering::Relaxed) {
                    fs::rename(&from, &to).unwrap();
                    let rows = read_directory();
                    if back_at_once {
                        fs::rename(&to, &from).unwrap();
                    }
                    return rows;
                }
                if key(path) == root_key && to.exists() {
                    fs::rename(&to, &from).unwrap();
                }
                read_directory()
            });

            let mut s = scan_all(&pool, &root);
            assert!(finds(&s, &root, "a.txt"));
            fs::write(home.join("child/b.txt"), b"y").unwrap();
            leave_on_next_read.store(true, Ordering::Relaxed);
            apply_report(&pool, &mut s, &[home.join("child")]);
            assert!(home.exists() && !leave_on_next_read.load(Ordering::Relaxed));
            assert!(finds(&s, &root, "a.txt"), "back at once: {back_at_once}");
            assert!(finds(&s, &root, "b.txt"), "back at once: {back_at_once}");
        }
    }

    #[test]
    fn directory_missing_at_both_reads_keeps_its_known_contents() {
        let guard = fixture();
        let root = guard.path().to_owned();
        let (home, away) = (root.join("old"), root.join("away"));
        fs::create_dir_all(home.join("child")).unwrap();
        fs::write(home.join("child/a.txt"), b"x").unwrap();
        let keep_moving = Arc::new(std::sync::atomic::AtomicBool::new(false));

        // Every read of the child finds it gone, every read of the root finds it back.
        let moving = keep_moving.clone();
        let (child_key, root_key) = (key(&home.join("child")), key(&root));
        let (from, to) = (home.clone(), away.clone());
        let pool = scripted_pool(move |path, read_directory| {
            if moving.load(Ordering::Relaxed) {
                if key(path) == child_key && from.exists() {
                    fs::rename(&from, &to).unwrap();
                }
                if key(path) == root_key && to.exists() {
                    fs::rename(&to, &from).unwrap();
                }
            }
            read_directory()
        });

        let mut s = scan_all(&pool, &root);
        keep_moving.store(true, Ordering::Relaxed);
        apply_report(&pool, &mut s, &[home.join("child")]);
        assert!(away.exists(), "the second read must also find it gone");
        assert!(finds(&s, &root, "a.txt"));

        keep_moving.store(false, Ordering::Relaxed);
        assert!(apply_report(&pool, &mut s, std::slice::from_ref(&root)));
        assert!(finds(&s, &away.join("child"), "a.txt"));
    }

    #[test]
    fn new_directory_renamed_away_and_back_during_its_first_read_is_read() {
        let guard = fixture();
        let root = guard.path().to_owned();
        let (tmp, away) = (root.join("tmp"), root.join("away"));
        fs::create_dir_all(tmp.join("sub")).unwrap();
        fs::write(tmp.join("sub/a.txt"), b"x").unwrap();
        let sub_key = key(&tmp.join("sub"));
        let mut first_read = true;
        let pool = scripted_pool(move |path, read_directory| {
            if key(path) != sub_key || !first_read {
                return read_directory();
            }
            first_read = false;
            fs::rename(&tmp, &away).unwrap();
            let rows = read_directory();
            fs::rename(&away, &tmp).unwrap();
            rows
        });
        let s = scan_all(&pool, &root);
        assert!(finds(&s, &root, "a.txt"));
    }

    #[test]
    fn directories_added_by_the_batch_are_not_read_again() {
        let (_guard, service, _events, root, _) = live_with_child();
        let snap = service.snapshot().unwrap();
        let old = snap.lookup_dir(&root.join("old")).unwrap() as usize;
        let paths = [
            root.clone(),
            root.join("old"),
            root.join("OLD"),
            root.join("later"),
        ];
        let directories_to_read = |rows_before_batch| {
            let mut left = paths.to_vec();
            let jobs = take_known_paths(&snap, &mut left, rows_before_batch, &|_| false);
            assert_eq!(left, [root.join("later")]);
            jobs.iter().map(|j| j.entry as usize).collect::<Vec<_>>()
        };
        assert_eq!(directories_to_read(snap.flags.len()), [0, old]);
        // As if this batch had added `old`.
        assert_eq!(directories_to_read(old), [0]);
    }

    // Only the OS watcher reports here, as in the app.
    #[test]
    fn watcher_reported_change_inside_a_just_renamed_directory_is_indexed() {
        let (_guard, service, _events, root, _) = live_with_child();
        thread::sleep(Duration::from_millis(500)); // Let the 300 ms watch batch of the setup pass.
        fs::rename(root.join("old"), root.join("new")).unwrap();
        fs::write(root.join("new/child/b.txt"), b"y").unwrap();
        snapshot_when(&service, "b.txt lost", |s| finds(s, &root, "b.txt"));
    }

    #[test]
    fn dirty_backlog_and_overflow_are_bounded_and_coalesced() {
        let pending = Pending::default();
        pending.dirty([PathBuf::from("same"), PathBuf::from("same")]);
        assert_eq!(pending.state.lock().unwrap().dirty.len(), 1);
        pending.dirty((0..MAX_PENDING_DIRTY).map(|i| PathBuf::from(i.to_string())));
        pending.dirty([PathBuf::from("ignored")]);
        let work = pending.wait(Duration::ZERO, None, None);
        assert!(!work.rebuild && work.dirty.is_empty());
        for _ in 0..100 {
            pending.rebuild();
        }
        let work = pending.wait(Duration::ZERO, None, None);
        assert!(work.rebuild && work.dirty.is_empty());
        assert!(!pending.state.lock().unwrap().rebuild);
        pending.rebuild();
        pending.rebuild();
        assert!(pending.wait(Duration::ZERO, None, None).rebuild);
        assert!(!pending.state.lock().unwrap().rebuild);
    }

    #[test]
    fn dormant_overflow_does_not_trigger_background_rebuild_until_requested() {
        let pending = Pending::default();
        pending.set_dormant(true);
        pending.dirty((0..=MAX_PENDING_DIRTY).map(|i| PathBuf::from(i.to_string())));
        pending.overflow();
        let st = pending.state.lock().unwrap();
        assert!(!st.rebuild);
        assert!(st.overflow.is_some() && st.mark_overflow);
        assert!(st.dirty.is_empty());
    }

    #[test]
    fn rescan_requires_quiet_and_cooldown_and_releases_loading_searches() {
        let service = IndexService {
            shared: Arc::default(),
        };
        let shared = &service.shared;
        shared.state.lock().unwrap().ready = true;
        shared.pending.overflow();
        let past = Instant::now() - RESCAN_COOLDOWN;
        assert!(!shared.begin_scan(false, Some((past, Duration::ZERO)), DEFAULT_RESCAN));
        {
            let mut state = shared.pending.state.lock().unwrap();
            state.mark_overflow = false;
            state.overflow = Some(past);
        }
        shared.pending.overflow();
        assert!(!shared.pending.state.lock().unwrap().mark_overflow);
        assert!(!shared.begin_scan(false, Some((past, Duration::ZERO)), DEFAULT_RESCAN));
        shared.pending.state.lock().unwrap().overflow = Some(past);
        assert!(!shared.begin_scan(
            false,
            Some((Instant::now(), Duration::ZERO)),
            DEFAULT_RESCAN
        ));
        shared.load_gate.state.lock().unwrap().loading = true;
        assert!(shared.begin_scan(false, Some((past, Duration::ZERO)), DEFAULT_RESCAN));
        assert!(!shared.load_gate.state.lock().unwrap().loading);
        assert!(service.snapshot().is_none());
        assert!(!shared.pending.state.lock().unwrap().load_requested);
        shared.pending.dirty([PathBuf::from("during-scan")]);
        assert_eq!(shared.pending.state.lock().unwrap().dirty.len(), 1);
        shared.pending.overflow();
        assert!(shared.pending.state.lock().unwrap().overflow.is_some());
        // The scan may have flushed the marker before publishing its result.
        shared.pending.state.lock().unwrap().mark_overflow = false;
        let deadline = Instant::now() + HANG;
        let work = shared.pending.wait(Duration::ZERO, None, Some(deadline));
        assert!(Instant::now() < deadline);
        assert!(!work.rebuild && work.dirty.is_empty());
        assert!(shared.begin_scan(true, Some((Instant::now(), Duration::ZERO)), DEFAULT_RESCAN));
    }

    #[test]
    fn rescan_cooldown_grows_with_the_last_scan_and_is_capped() {
        let secs = Duration::from_secs;
        for (took, cooldown) in [
            (0, 300),
            (30, 300),
            (31, 310),
            (75, 750),
            (180, 1800),
            (7200, 1800),
        ] {
            assert_eq!(DEFAULT_RESCAN.cooldown_after(secs(took)), secs(cooldown));
        }

        // Injected times: the scan took 10 s, so the next one waits 100 s, not the 100 ms base.
        let timing = RescanTiming {
            quiet: Duration::ZERO,
            cooldown: Duration::from_millis(100),
        };
        let took = secs(10);
        let shared = Shared::default();
        shared.pending.overflow();
        let ended = |ago| Some((Instant::now() - secs(ago), took));
        assert!(!shared.begin_scan(false, ended(50), timing));
        assert!(shared.pending.state.lock().unwrap().overflow.is_some());
        assert!(shared.begin_scan(false, ended(100), timing));
        shared.pending.overflow();
        assert!(shared.begin_scan(true, ended(0), timing));
    }

    #[test]
    fn pending_overflow_immediately_hides_a_still_resident_snapshot() {
        let service = IndexService {
            shared: Arc::default(),
        };
        service.shared.state.lock().unwrap().ready = true;
        *service.shared.snapshot.write().unwrap() = Some(Arc::default());
        assert!(service.snapshot().is_some());
        service.shared.pending.overflow();
        assert!(service.snapshot().is_none());
        assert!(service.shared.pending.state.lock().unwrap().load_requested);
    }

    #[test]
    fn rebuild_bypasses_cooldown_and_retries_a_failed_save() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_guard, service, events, _, file) = live(DEFAULT_SAVE_COOLDOWN);
        let locked = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(file.with_extension("tmp"))
            .unwrap();
        service.rebuild();
        while !matches!(events.recv_timeout(HANG).unwrap(), IndexEvent::Error) {}
        assert_eq!(service.state().saves, 1);
        assert_eq!(
            disk::load(&file, &CancellationToken::default()).0,
            LoadStatus::Ok
        );
        assert!(events.recv_timeout(Duration::from_millis(100)).is_err());
        drop(locked);
        wait_for(&events, |s| s.saves == 2);
        assert_eq!(
            disk::load(&file, &CancellationToken::default()).0,
            LoadStatus::Ok
        );
    }

    #[test]
    fn startup_trusts_existing_index_without_full_scan_or_ram_load_until_search() {
        let (_guard, first, _, root, file) = live(Duration::ZERO);
        let initial_entries = first.state().entries;
        first.release();
        let before_mtime = fs::metadata(&file).unwrap().modified().unwrap();

        let (tx, events) = mpsc::channel();
        let second = IndexService::start_with_timing(
            IndexConfig {
                roots: Some(vec![root.clone()]),
                excluded: vec![],
                file: file.clone(),
                diagnostics: None,
                idle_check: Arc::new(|| true),
            },
            move |e| {
                let _ = tx.send(e);
            },
            Duration::from_millis(10),
            DEFAULT_SAVE_COOLDOWN,
            Duration::from_secs(3600),
            DEFAULT_RESCAN,
        )
        .unwrap();
        wait_for(&events, |s| s.ready);
        // Dormant on startup: no in-memory snapshot, no full-drive scan, no rewrite!
        assert!(second.shared.snapshot.read().unwrap().is_none());
        assert_eq!(second.state().entries, initial_entries);
        assert_eq!(second.state().saves, 0);
        assert_eq!(
            fs::metadata(&file).unwrap().modified().unwrap(),
            before_mtime
        );
        let startup_events: Vec<_> = events.try_iter().collect();
        assert!(
            !startup_events
                .iter()
                .any(|e| matches!(e, IndexEvent::Scan { .. })),
            "startup scanned disk despite valid saved index: {startup_events:?}"
        );

        // Searching an excluded or uncovered root does not load the snapshot into RAM.
        assert!(second
            .snapshot_for(&root.join("node_modules"), &CancellationToken::default())
            .is_none());
        assert!(second.shared.snapshot.read().unwrap().is_none());

        // Creating a file while dormant updates only that directory when search loads the index.
        fs::write(root.join("dormant-new.txt"), b"hello").unwrap();
        second.shared.pending.dirty([key(&root)]);
        let snap = second
            .snapshot_for(&root, &CancellationToken::default())
            .unwrap();
        let rows = snap.query_subtree(&root, true, 200);
        assert!(rows.iter().any(|r| r.name.as_str() == "dormant-new.txt"));
        let post_events: Vec<_> = events.try_iter().collect();
        assert!(
            !post_events
                .iter()
                .any(|e| matches!(e, IndexEvent::Scan { .. })),
            "on-demand load triggered full scan instead of incremental refresh: {post_events:?}"
        );
        second.release();
    }

    #[test]
    fn idle_eviction_flushes_and_releases_snapshot_from_memory() {
        // Modify a file while resident; idle eviction must flush it before dropping RAM.
        let (send_resident, resident) = mpsc::channel();
        let (_guard, service, _, root, file) = live_with_evict(
            Duration::from_secs(3600), // Only the eviction itself may save.
            Duration::from_millis(150),
            move |shared, root| {
                let _ = send_resident.send(shared.snapshot.read().unwrap().is_some());
                fs::write(root.join("evict-flush.txt"), b"flush").unwrap();
                shared.pending.dirty([key(root)]);
            },
        );
        assert!(resident.recv().unwrap());
        wait_until("snapshot did not evict", || {
            service.shared.snapshot.read().unwrap().is_none()
        });
        assert!(service.state().ready);
        assert_eq!(service.state().saves, 2);
        let on_disk = disk::load(&file, &CancellationToken::default()).1.unwrap();
        assert!(on_disk
            .query_subtree(&root, true, 200)
            .iter()
            .any(|r| r.name.as_str() == "evict-flush.txt"));
        // Subsequent search reloads cleanly on demand. With this short idle limit a busy machine
        // may evict again before the search thread wakes; that search walks live, the next reloads.
        let reloaded = std::cell::RefCell::new(None);
        wait_until("search did not reload the index", || {
            *reloaded.borrow_mut() = service.snapshot_for(&root, &CancellationToken::default());
            reloaded.borrow().is_some()
        });
        let reloaded = reloaded.into_inner().unwrap();
        assert!(reloaded
            .query_subtree(&root, true, 200)
            .iter()
            .any(|r| r.name.as_str() == "evict-flush.txt"));
        service.release();
    }

    #[test]
    fn content_version_stays_stable_across_eviction_and_increments_on_file_changes() {
        let (_guard, service, events, root, _) =
            live_with_evict(Duration::ZERO, Duration::from_millis(200), |_, _| {});
        let first = service.snapshot().unwrap();
        let v1 = first.content_version();
        assert!(v1 > 0);
        let weak = Arc::downgrade(&first);
        drop(first);

        // Wait until idle eviction drops the in-memory snapshot.
        wait_until("snapshot did not evict", || {
            weak.upgrade().is_none() && service.shared.snapshot.read().unwrap().is_none()
        });

        // Reloading from disk with no file changes returns a new Arc with the same version.
        let reloaded = std::cell::RefCell::new(None);
        wait_until("index did not reload from disk", || {
            *reloaded.borrow_mut() = service.snapshot();
            reloaded.borrow().is_some()
        });
        let reloaded = reloaded.into_inner().unwrap();
        assert!(weak.upgrade().is_none(), "must be a freshly loaded Arc");
        assert_eq!(reloaded.content_version(), v1);

        // An unchanged directory refresh must not advance the content version.
        refresh(&service, &events, &root);
        assert_eq!(service.snapshot().unwrap().content_version(), v1);

        // Adding a file advances the content version.
        fs::write(root.join("version-added.txt"), b"hello").unwrap();
        service.shared.pending.dirty([key(&root)]);
        let after_add = snapshot_when(&service, "added file not indexed", |s| {
            finds(s, &root, "version-added.txt")
        });
        let v2 = after_add.content_version();
        assert!(v2 > v1, "expected version > {v1}, got {v2}");

        // Removing a file advances the content version again.
        fs::remove_file(root.join("version-added.txt")).unwrap();
        service.shared.pending.dirty([key(&root)]);
        let after_remove = snapshot_when(&service, "removed file still indexed", |s| {
            !finds(s, &root, "version-added.txt")
        });
        let v3 = after_remove.content_version();
        assert!(v3 > v2, "expected version > {v2}, got {v3}");
        service.release();
    }

    fn restart(
        root: &Path,
        file: &Path,
        timing: RescanTiming,
        on_state: impl Fn(&IndexState) + Send + 'static,
    ) -> (IndexService, mpsc::Receiver<IndexEvent>) {
        let (tx, events) = mpsc::channel();
        let service = IndexService::start_with_timing(
            IndexConfig {
                roots: Some(vec![root.to_owned()]),
                excluded: vec![],
                file: file.to_owned(),
                diagnostics: None,
                idle_check: Arc::new(|| true),
            },
            move |event| {
                if let IndexEvent::State(state) = &event {
                    on_state(state);
                }
                let _ = tx.send(event);
            },
            Duration::from_millis(10),
            DEFAULT_SAVE_COOLDOWN,
            DEFAULT_EVICT_IDLE,
            timing,
        )
        .unwrap();
        wait_for(&events, |s| s.ready);
        assert!(service.shared.snapshot.read().unwrap().is_none());
        assert_eq!(service.state().saves, 0);
        (service, events)
    }

    fn count_scans_and_saves(
        events: &mpsc::Receiver<IndexEvent>,
        mut churn: impl FnMut(),
    ) -> (usize, usize) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(1) {
            churn();
            thread::sleep(Duration::from_millis(25));
        }
        let (mut scans, mut saves) = (0, 0);
        for event in events.try_iter() {
            match event {
                IndexEvent::Scan { .. } => scans += 1,
                IndexEvent::Save { .. } => saves += 1,
                _ => {}
            }
        }
        (scans, saves)
    }

    fn await_marker(file: &Path) {
        wait_until("no overflow marker", || {
            disk::load_dirty(file, MAX_PENDING_DIRTY).1
        });
    }

    #[test]
    fn resident_dirty_overflow_releases_snapshot_without_scanning() {
        let (_guard, service, events, root, file) = live(DEFAULT_SAVE_COOLDOWN);
        let weak = Arc::downgrade(&service.snapshot().unwrap());
        let burst = || {
            service
                .shared
                .pending
                .dirty((0..=MAX_PENDING_DIRTY).map(|i| PathBuf::from(i.to_string())));
        };
        burst();
        wait_until("snapshot still resident", || weak.upgrade().is_none());
        assert_eq!(count_scans_and_saves(&events, burst), (0, 0));
        assert!(service
            .snapshot_for(&root, &CancellationToken::default())
            .is_none());
        await_marker(&file);
    }

    #[test]
    fn dormant_watcher_reloads_do_not_scan_or_save() {
        let (_guard, first, _, root, file) = live(Duration::ZERO);
        first.release();
        let (service, events) = restart(&root, &file, DEFAULT_RESCAN, |_| {});
        service.shared.pending.overflow();
        await_marker(&file); // The index thread has handled the first signal.
        assert_eq!(
            count_scans_and_saves(&events, || service.shared.pending.overflow()),
            (0, 0)
        );
    }

    const TEST_RESCAN: RescanTiming = RescanTiming {
        quiet: Duration::ZERO,
        cooldown: Duration::from_millis(250),
    };

    #[test]
    fn searches_during_repeated_overflow_respect_scan_cooldown() {
        let (_guard, first, _, root, file) = live(Duration::ZERO);
        first.release();
        let (service, events) = restart(&root, &file, TEST_RESCAN, |_| {});
        let start = Instant::now();
        let mut scans = 0;
        while scans < 3 {
            assert!(start.elapsed() < HANG, "only {scans} scans");
            service.shared.pending.overflow();
            let _ = service.snapshot();
            thread::sleep(Duration::from_millis(5));
            scans += events
                .try_iter()
                .filter(|e| matches!(e, IndexEvent::Scan { .. }))
                .count() as u32;
        }
        // Every scan after the first waited for a full cooldown, however slow the machine is.
        let elapsed = start.elapsed();
        assert!(
            elapsed >= TEST_RESCAN.cooldown * (scans - 1),
            "{scans} scans in {elapsed:?}"
        );
    }

    // Hold only this watcher's callback while its 64 KiB kernel buffer fills.
    #[test]
    fn real_watcher_overflow_waits_for_search_and_recovers_new_files() {
        let (_guard, first, _, root, file) = live(Duration::ZERO);
        first.release();
        let (service, events) = restart(&root, &file, TEST_RESCAN, |_| {});
        let long = "x".repeat(150);
        let overflowed = || {
            let state = service.shared.pending.state.lock().unwrap();
            state.overflow.is_some()
        };
        let mut round = 0;
        while !overflowed() {
            // A busy machine may not have parked the callback yet: no overflow, so go again.
            round += 1;
            assert!(round <= 5, "the watcher never overflowed");
            let lock = service.shared.pending.state.lock().unwrap();
            fs::write(root.join(format!("wake-{round}.txt")), b"x").unwrap();
            thread::sleep(Duration::from_millis(500)); // Let the 300 ms watch batch reach the lock.
            for i in 0..700 {
                fs::write(root.join(format!("{round}-{i}-{long}.txt")), b"x").unwrap();
            }
            drop(lock);
            let start = Instant::now();
            while !overflowed() && start.elapsed() < Duration::from_secs(4) {
                thread::sleep(Duration::from_millis(10));
            }
        }
        await_marker(&file);
        assert!(!events
            .try_iter()
            .any(|e| matches!(e, IndexEvent::Scan { .. } | IndexEvent::Save { .. })));
        assert!(service
            .snapshot_for(&root, &CancellationToken::default())
            .is_none());
        wait_for_one_rescan(&events);
        let snap = service.snapshot().unwrap();
        let last = format!("{round}-699-{long}.txt");
        assert!(snap
            .query_subtree(&root, true, 10_000)
            .iter()
            .any(|r| r.name.as_str() == last));
        assert!(!disk::dirty_path(&file).exists());
    }

    fn wait_for_one_rescan(events: &mpsc::Receiver<IndexEvent>) {
        let until = Instant::now() + HANG;
        let mut scans = 0;
        let mut seen = Vec::new();
        loop {
            let event = events
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|_| panic!("no saved rescan; events: {seen:?}"));
            match &event {
                IndexEvent::Scan { .. } => scans += 1,
                IndexEvent::State(s) if s.saves == 1 => break,
                _ => {}
            }
            seen.push(event);
        }
        assert_eq!(scans, 1);
    }

    #[test]
    fn overflow_survives_restart_until_the_first_search() {
        let (_guard, first, _, root, file) = live(DEFAULT_SAVE_COOLDOWN);
        first.shared.pending.overflow();
        first.shared.pending.dirty([root.clone()]);
        first.release();
        assert!(disk::load_dirty(&file, MAX_PENDING_DIRTY).1);
        let (service, events) = restart(&root, &file, DEFAULT_RESCAN, |_| {});
        assert!(service.snapshot().is_none());
        wait_for_one_rescan(&events);
        assert!(service.snapshot().is_some());
        assert!(!disk::dirty_path(&file).exists());
    }

    #[test]
    fn initial_scan_overflow_saves_header_and_defers_rescan_across_restart() {
        let guard = fixture();
        let root = guard.path().join("tree");
        let file = guard.path().join("index.bin");
        fs::create_dir(&root).unwrap();
        let config = || IndexConfig {
            roots: Some(vec![root.clone()]),
            excluded: vec![],
            file: file.clone(),
            diagnostics: None,
            idle_check: Arc::new(|| true),
        };
        let (send_pending, pending) = mpsc::channel::<Arc<Pending>>();
        let (tx, events) = mpsc::channel();
        let first = IndexService::start(config(), move |event| {
            // The initial scanning state precedes begin_scan. Inject after it, before saving.
            if matches!(event, IndexEvent::Scan { .. }) {
                pending.recv_timeout(HANG).unwrap().overflow();
            }
            let _ = tx.send(event);
        })
        .unwrap();
        send_pending.send(first.shared.pending.clone()).unwrap();
        wait_for(&events, |s| s.ready);
        assert_eq!(first.state().saves, 1);
        assert_eq!(disk::peek_header(&file).0, LoadStatus::Ok);
        await_marker(&file);
        assert!(first.snapshot().is_none());
        first.release();

        let (tx, events) = mpsc::channel();
        let second = IndexService::start(config(), move |event| {
            let _ = tx.send(event);
        })
        .unwrap();
        loop {
            match events.recv_timeout(HANG).unwrap() {
                IndexEvent::Scan { .. } | IndexEvent::Save { .. } => {
                    panic!("unexpected startup work")
                }
                IndexEvent::State(s) if s.ready => break,
                _ => {}
            }
        }
        assert_eq!(second.state().saves, 0);
        assert!(second.snapshot().is_none());
        wait_for_one_rescan(&events);
        assert!(second.snapshot().is_some());
        assert!(!disk::dirty_path(&file).exists());
        second.release();
    }

    #[test]
    fn overflow_during_rescan_keeps_marker_and_hides_snapshot() {
        let (_guard, first, _, root, file) = live(Duration::ZERO);
        first.release();
        let (started, scanning) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let (service, events) = restart(&root, &file, TEST_RESCAN, move |s| {
            if s.scanning {
                started.send(()).unwrap();
                let _ = paused.recv_timeout(HANG);
            }
        });
        service.shared.pending.overflow();
        assert!(service.snapshot().is_none());
        scanning.recv_timeout(HANG).unwrap();
        service.shared.pending.overflow();
        resume.send(()).unwrap();
        wait_for(&events, |s| !s.scanning);
        await_marker(&file);
        assert!(service.snapshot().is_none());
    }

    #[test]
    fn search_does_not_wait_for_a_full_scan_without_snapshot() {
        let (_guard, first, _, root, file) = live(Duration::ZERO);
        first.release();
        let (started, scanning) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let (service, events) = restart(&root, &file, DEFAULT_RESCAN, move |s| {
            if s.scanning {
                started.send(()).unwrap();
                let _ = paused.recv_timeout(HANG);
            }
        });
        service.rebuild();
        scanning.recv_timeout(HANG).unwrap();
        let start = Instant::now();
        assert!(service.snapshot().is_none());
        // The scan is still held open, so a search waiting for it would sit out the whole guard.
        assert!(start.elapsed() < HANG / 2);
        resume.send(()).unwrap();
        wait_for_one_rescan(&events);
    }

    #[test]
    fn release_abandons_a_delayed_scan_without_a_late_save() {
        let guard = oriel_core::test_root::TestDir::new("m87-tmp", "index");
        let file = guard.path().join("release.bin");
        let shared = Arc::new(Shared::default());
        let service = IndexService {
            shared: shared.clone(),
        };
        let (loaded, observed) = mpsc::channel();
        let (resume, delayed) = mpsc::channel();
        let path = file.clone();
        let worker = thread::spawn(move || {
            run(
                IndexConfig {
                    roots: Some(vec![]),
                    excluded: vec![],
                    file: path,
                    diagnostics: None,
                    idle_check: Arc::new(|| false),
                },
                &shared,
                Duration::from_secs(1),
                DEFAULT_SAVE_COOLDOWN,
                DEFAULT_EVICT_IDLE,
                DEFAULT_RESCAN,
                move |event| {
                    if matches!(event, IndexEvent::Load { .. }) {
                        loaded.send(()).unwrap();
                        delayed.recv_timeout(HANG).unwrap();
                    }
                },
            )
        });
        observed.recv_timeout(HANG).unwrap();
        let before = Instant::now();
        service.release();
        let elapsed = before.elapsed();
        resume.send(()).unwrap();
        worker.join().unwrap(); // Test-owned scan has now been explicitly unblocked.
        assert!(elapsed < Duration::from_millis(100));
        assert!(
            !file.exists(),
            "a stopped scan wrote the next instance's index"
        );
    }
}

fn below_normal() {
    // SAFETY: current thread pseudo-handle is valid for the synchronous priority change.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

fn drive_type(root: &Path) -> u32 {
    let wide: Vec<_> = root.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: a live NUL-terminated drive root is passed to the synchronous query.
    unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) }
}

fn roots(config: &IndexConfig) -> Vec<PathBuf> {
    let mut roots = config.roots.clone().unwrap_or_else(|| {
        // SAFETY: no pointers or caller-owned handles.
        let mask = unsafe { GetLogicalDrives() };
        let mut paths = Vec::new();
        for i in 0..26 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let p = PathBuf::from(format!("{}:\\", (b'A' + i) as char));
            if drive_type(&p) == 3 {
                paths.push(p);
            }
        }
        paths.extend(std::env::var_os("USERPROFILE").map(PathBuf::from));
        paths
    });
    roots.sort_by_key(|p| p.components().count());
    let mut chosen: Vec<PathBuf> = Vec::new();
    for p in roots {
        if crate::is_local_drive_path(&p)
            && p.ancestors()
                .last()
                .is_some_and(|root| matches!(drive_type(root), 2 | 3 | 5 | 6))
            && p.ancestors().all(can_enter)
            && p.is_absolute()
            && !skipped(&p, &config.excluded)
            && !chosen.iter().any(|c| key(&p).starts_with(key(c)))
        {
            chosen.push(p);
        }
    }
    chosen
}

/// Whether the index looks into a folder. It does not if the cloud drive would have to fetch the
/// list of files first: nobody has asked for that.
fn is_entered(attributes: u32, tag: u32) -> bool {
    !is_link_to_folder(attributes, tag) && !oriel_preview::cloud_only(attributes)
}

/// The same for a folder of which only the path is known. It may have changed meanwhile.
fn can_enter(folder: &Path) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(folder) else {
        return false;
    };
    let attributes = metadata.file_attributes();
    // This runs for every folder, and hardly any of them makes the second question necessary.
    let tag = if attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        reparse_tag(folder)
    } else {
        Some(0)
    };
    // `is_dir` would leave links out as well. Which links lead away is decided in one place only.
    let is_folder = attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    is_folder && tag.is_some_and(|tag| is_entered(attributes, tag))
}

fn reparse_tag(path: &Path) -> Option<u32> {
    let path = wide_path(path).ok()?;
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: a path that ends with 0 and lives long enough, and the handle is closed at once.
    unsafe {
        let found = FindFirstFileW(PCWSTR(path.as_ptr()), &mut data).ok()?;
        let _ = FindClose(found);
    }
    Some(data.dwReserved0)
}

pub(super) fn wait_idle(gated: bool, idle: &IdleCheck, token: &CancellationToken) -> bool {
    while gated && !token.is_cancelled() && !idle() {
        thread::sleep(Duration::from_millis(40));
    }
    !token.is_cancelled()
}

struct Item {
    name: String,
    flags: u8,
    extra: u32,
    size: u64,
    ticks: u64,
    id: Option<FileId>,
}

#[derive(Clone)]
struct Job {
    entry: u32,
    path: PathBuf,
    gated: bool,
}

impl Item {
    fn same_kind(&self, flags: u8) -> bool {
        (self.flags ^ flags) & DIR == 0
            && (self.flags & DIR == 0 || (self.flags ^ flags) & NOT_ENTERED == 0)
    }

    fn unchanged(&self, s: &IndexSnapshot, row: u32) -> bool {
        let i = row as usize;
        self.name == s.text(i)
            && self.flags == s.flags[i] & !UNREADABLE
            && self.size == s.size[i]
            && self.ticks == s.modified_ticks[i]
            && self.extra == s.extra_attrs.get(&row).copied().unwrap_or(0)
            && self.id.is_none_or(|id| s.get_id(&id) == Some(row))
    }

    fn append_with_intern(
        self,
        s: &mut IndexSnapshot,
        intern: &mut StringInterner,
        job: &Job,
        queue: &mut VecDeque<Job>,
    ) {
        let entry = s.push_with(
            intern, job.entry, &self.name, self.flags, self.size, self.ticks,
        );
        if self.extra != 0 {
            s.extra_attrs.insert(entry, self.extra);
        }
        if let Some(id) = self.id {
            s.push_id_unsorted(id, entry);
        }
        if self.flags & (DIR | NOT_ENTERED) == DIR {
            queue.push_back(Job {
                entry,
                path: job.path.join(self.name),
                gated: job.gated,
            });
        }
    }

    fn append_with_name_id(self, s: &mut IndexSnapshot, name_id: u32, job: &Job) {
        let entry = s.push_name_id(job.entry, name_id, self.flags, self.size, self.ticks);
        if self.extra != 0 {
            s.extra_attrs.insert(entry, self.extra);
        }
        if let Some(id) = self.id {
            s.push_id_unsorted(id, entry);
        }
    }

    fn update_with_name_id(self, s: &mut IndexSnapshot, row: u32, name_id: u32) {
        let i = row as usize;
        s.name[i] = name_id;
        s.flags[i] = self.flags | (s.flags[i] & UNREADABLE);
        s.size[i] = self.size;
        s.modified_ticks[i] = self.ticks;
        if self.extra == 0 {
            s.extra_attrs.remove(&row);
        } else {
            s.extra_attrs.insert(row, self.extra);
        }
        if let Some(id) = self.id {
            s.push_id_unsorted(id, row);
        }
    }
}

#[derive(Default)]
struct Changes {
    updates: Vec<(u32, Item)>,
    additions: Vec<(Job, Item)>,
    removed: Vec<u32>,
    readability: Vec<u32>,
    structural: bool,
}

impl Changes {
    fn compare(
        &mut self,
        s: &IndexSnapshot,
        job: Job,
        rows: Option<Vec<Item>>,
        prior: Vec<u32>,
        identified: &std::cell::OnceCell<HashSet<u32>>,
    ) {
        if rows.is_none() != (s.flags[job.entry as usize] & UNREADABLE != 0) {
            self.readability.push(job.entry);
            self.structural = true;
        }
        let Some(rows) = rows else { return };
        // Prefer identity for directories. Match ordinary files directly against
        // this directory's prior children, then fold only unmatched names (e.g. case changes).
        let mut names: HashMap<&str, u32> = prior
            .into_iter()
            .map(|row| (s.text(row as usize), row))
            .collect();
        let mut unmatched = Vec::new();
        for item in rows {
            let existing = match item.id {
                Some(id) => s.get_id(&id).filter(|&row| {
                    let i = row as usize;
                    s.parent[i] == job.entry && s.flags[i] & DEAD == 0
                }),
                None => names.get(item.name.as_str()).copied(),
            };
            if let Some(row) = existing {
                let i = row as usize;
                if item.same_kind(s.flags[i]) && names.remove(s.text(i)) == Some(row) {
                    if !item.unchanged(s, row) {
                        self.structural |= item.flags & DIR != 0 && item.name != s.text(i);
                        self.updates.push((row, item));
                    }
                    continue;
                }
            }
            unmatched.push(item);
        }
        let fold = |name: &str| crate::fold_name(&name.encode_utf16().collect::<Vec<_>>());
        let mut folded: HashMap<_, _> = if unmatched.is_empty() {
            HashMap::new()
        } else {
            names
                .values()
                .map(|&row| (fold(s.text(row as usize)), row))
                .collect()
        };
        for item in unmatched {
            if let Some(row) = folded.remove(&fold(&item.name)) {
                let i = row as usize;
                // A replacement directory with another ID must not inherit children.
                if item.same_kind(s.flags[i])
                    && (item.id.is_none()
                        || !identified
                            .get_or_init(|| s.ids.iter().map(|&(_, r)| r).collect())
                            .contains(&row))
                {
                    names.remove(s.text(i));
                    self.structural |= item.flags & DIR != 0 && item.name != s.text(i);
                    self.updates.push((row, item));
                    continue;
                }
            }
            self.structural |= item.flags & DIR != 0;
            self.additions.push((job.clone(), item));
        }
        for row in names.into_values() {
            self.structural |= s.flags[row as usize] & DIR != 0;
            self.removed.push(row);
        }
    }
}

fn listing(job: &Job, config: &IndexConfig, token: &CancellationToken) -> Option<Vec<Item>> {
    if !wait_idle(job.gated, &config.idle_check, token) || !can_enter(&job.path) {
        return None;
    }
    let mut rows = Vec::new();
    let mut seen = 0usize;
    let ok = scan(&job.path, true, token, |name, data| {
        seen += 1;
        if seen.is_multiple_of(256) && !wait_idle(job.gated, &config.idle_check, token) {
            return;
        }
        let Ok(name) = String::from_utf16(name) else {
            return;
        };
        let p = job.path.join(&name);
        let dir = data.dwFileAttributes & 16 != 0;
        let entered = dir && is_entered(data.dwFileAttributes, data.dwReserved0);
        let excluded = if dir {
            skipped(&p, &config.excluded)
        } else {
            let path = key(&p);
            config.excluded.iter().any(|e| path.starts_with(e))
        };
        if excluded {
            return;
        }
        let id = entered.then(|| journal::file_id(&p)).flatten();
        let flags = (u8::from(dir) * DIR)
            | (u8::from(dir && !entered) * NOT_ENTERED)
            | (u8::from(data.dwFileAttributes & 2 != 0) * HIDDEN)
            | (u8::from(data.dwFileAttributes & 32 != 0) * ARCHIVE);
        rows.push(Item {
            name,
            extra: data.dwFileAttributes & !(16 | 2 | 32),
            flags,
            size: (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow),
            ticks: (u64::from(data.ftLastWriteTime.dwHighDateTime) << 32)
                | u64::from(data.ftLastWriteTime.dwLowDateTime),
            id,
        });
    })
    .ok()?;
    ok.then_some(rows)
}

fn threads() -> usize {
    thread::available_parallelism().map_or(4, |n| n.get().clamp(4, 8))
}

struct Pool {
    tx: mpsc::Sender<Job>,
    rx: mpsc::Receiver<(Job, Option<Vec<Item>>)>,
}

impl Pool {
    fn new(config: Arc<IndexConfig>, token: CancellationToken) -> io::Result<Self> {
        let (tx, input) = mpsc::channel::<Job>();
        let input = Arc::new(Mutex::new(input));
        let (output, rx) = mpsc::channel();
        for i in 0..threads() {
            let (jobs, results, c, t) =
                (input.clone(), output.clone(), config.clone(), token.clone());
            thread::Builder::new()
                .name(format!("index-scan-{i}"))
                .spawn(move || {
                    below_normal();
                    while !t.is_cancelled() {
                        let job = jobs.lock().unwrap().recv();
                        let Ok(job) = job else { break };
                        let rows = listing(&job, &c, &t);
                        if results.send((job, rows)).is_err() {
                            break;
                        }
                    }
                })?;
        }
        Ok(Self { tx, rx })
    }

    fn scan(
        &self,
        mut queue: VecDeque<Job>,
        token: &CancellationToken,
        mut visit: impl FnMut(Job, Option<Vec<Item>>, &mut VecDeque<Job>),
    ) -> Option<()> {
        let mut pending = 0;
        let limit = threads() * 2;
        while !queue.is_empty() || pending > 0 {
            if token.is_cancelled() {
                return None;
            }
            while pending < limit {
                let Some(job) = queue.pop_front() else { break };
                self.tx.send(job).ok()?;
                pending += 1;
            }
            let (job, rows) = self.rx.recv().ok()?;
            pending -= 1;
            visit(job, rows, &mut queue);
        }
        Some(())
    }

    // Stream new trees directly into their unpublished snapshot using a temporary interner.
    fn populate(
        &self,
        s: &mut IndexSnapshot,
        intern: &mut StringInterner,
        queue: VecDeque<Job>,
        token: &CancellationToken,
    ) -> Option<()> {
        let mut failed_once = HashSet::new();
        self.scan(queue, token, |job, rows, queue| {
            if let Some(rows) = rows {
                for item in rows {
                    item.append_with_intern(s, intern, &job, queue);
                }
            } else if failed_once.insert(job.entry) {
                // It may have been renamed away and back just during this read.
                queue.push_back(job);
            } else {
                // Also for a directory renamed meanwhile: once the new name is reported,
                // `compare_unreadable_after_rename` finds it by this mark.
                s.flags[job.entry as usize] |= UNREADABLE;
            }
        })
    }

    /// Applies one batch of reported directories. A batch can name a directory by a new name that
    /// the index only learns from the same batch, so the paths it does not know yet are looked up
    /// again after every refresh that changed something.
    fn refresh_reported_paths(
        &self,
        snap: &mut Arc<IndexSnapshot>,
        mut paths: Vec<PathBuf>,
        gated: impl Fn(&Path) -> bool,
        token: &CancellationToken,
    ) -> Option<bool> {
        let rows_before_batch = snap.flags.len();
        let mut changed = false;
        loop {
            let jobs = take_known_paths(snap, &mut paths, rows_before_batch, &gated);
            let changed_this_round = self.refresh(snap, jobs, token)?;
            if !changed_this_round {
                return Some(changed);
            }
            changed = true;
        }
    }

    /// Reads the reported directories. For one that is no longer at its path, also reads the
    /// nearest directory above it that still exists: only that one can tell whether it was renamed
    /// or deleted, and its own report may come in a later batch.
    fn read_reported_directories(
        &self,
        s: &IndexSnapshot,
        jobs: VecDeque<Job>,
        token: &CancellationToken,
    ) -> Option<Vec<(Job, Reading)>> {
        let mut requested: HashSet<u32> = jobs.iter().map(|job| job.entry).collect();
        let mut failed_once = HashSet::new();
        let mut readings = Vec::with_capacity(jobs.len());
        self.scan(jobs, token, |job, rows, queue| {
            if let Some(rows) = rows {
                readings.push((job, Reading::Listed(rows)));
                return;
            }
            if no_longer_at_its_path(s, &job) {
                if let Some(above) = nearest_existing_directory_above(s, &job) {
                    if requested.insert(above.entry) {
                        queue.push_back(above);
                    }
                }
                readings.push((job, Reading::NotThere));
                return;
            }
            let first_failure = failed_once.insert(job.entry);
            if first_failure {
                // It may have been renamed away and back just during this read.
                queue.push_back(job);
            } else {
                readings.push((job, Reading::Denied));
            }
        })?;
        Some(readings)
    }

    /// Reads a directory once more if the first reading was of the wrong place: this batch renamed
    /// it or a directory above it, or it was not there.
    fn read_again_if_moved(
        &self,
        s: &IndexSnapshot,
        renamed: &HashMap<u32, Job>,
        job: Job,
        reading: Reading,
        token: &CancellationToken,
    ) -> Option<(Job, Reading)> {
        let after_renames = job_after_renames(s, renamed, job.entry);
        if after_renames.is_none() && !matches!(reading, Reading::NotThere) {
            return Some((job, reading));
        }
        let job = after_renames.unwrap_or(job);
        // A failure now is no proof of missing permission: the directory was just being moved.
        let mut reading = Reading::NotThere;
        self.scan(VecDeque::from([job.clone()]), token, |_, rows, _| {
            if let Some(rows) = rows {
                reading = Reading::Listed(rows);
            }
        })?;
        Some((job, reading))
    }

    /// Reads the unreadable directories that this batch renamed, directly or through a directory
    /// above them. A directory renamed during its first read is marked unreadable, and nothing
    /// reports its contents again. All other unreadable directories are left alone, so one without
    /// permission is not read on every refresh.
    fn compare_unreadable_after_rename(
        &self,
        s: &IndexSnapshot,
        renamed: &HashMap<u32, Job>,
        changes: &mut Changes,
        identified: &std::cell::OnceCell<HashSet<u32>>,
        token: &CancellationToken,
    ) -> Option<()> {
        if renamed.is_empty() {
            return Some(());
        }
        let jobs: VecDeque<Job> = (0..s.flags.len() as u32)
            .filter(|&row| is_unreadable_directory(s.flags[row as usize]))
            .filter_map(|row| job_after_renames(s, renamed, row))
            .collect();
        let mut prior = live_children(s, jobs.iter().map(|job| job.entry));
        self.scan(jobs, token, |job, rows, _| {
            if rows.is_some() {
                let children = prior.remove(&job.entry).unwrap_or_default();
                changes.compare(s, job, rows, children, identified);
            }
        })
    }

    fn refresh(
        &self,
        published: &mut Arc<IndexSnapshot>,
        jobs: VecDeque<Job>,
        token: &CancellationToken,
    ) -> Option<bool> {
        if jobs.is_empty() {
            return Some(false);
        }
        let s = published.as_ref();
        let mut readings = self.read_reported_directories(s, jobs, token)?;
        let mut prior = live_children(s, readings.iter().map(|(job, _)| job.entry));

        // A USN batch can name both a renamed directory and dirty descendants
        // under its old path. Re-read those listings at the new location.
        readings.sort_unstable_by_key(|(job, _)| job.entry);
        let mut renamed = HashMap::new();
        let mut changes = Changes::default();
        let identified = std::cell::OnceCell::new();
        for (job, reading) in readings {
            let children = prior.remove(&job.entry)?;
            let (job, reading) = self.read_again_if_moved(s, &renamed, job, reading, token)?;
            let rows = match reading {
                Reading::Listed(rows) => Some(rows),
                // Without rows, `compare` marks the directory unreadable.
                Reading::Denied => None,
                // Keep what is known: marked unreadable, a renamed directory would stay hidden.
                Reading::NotThere => continue,
            };
            let directory = job.clone();
            let updates_before = changes.updates.len();
            changes.compare(s, job, rows, children, &identified);
            let new_updates = &changes.updates[updates_before..];
            record_renamed_directories(s, &directory, new_updates, &mut renamed);
        }
        self.compare_unreadable_after_rename(s, &renamed, &mut changes, &identified, token)?;
        let Changes {
            updates,
            additions,
            removed,
            readability,
            structural,
        } = changes;
        if updates.is_empty()
            && additions.is_empty()
            && removed.is_empty()
            && readability.is_empty()
        {
            return Some(false);
        }
        drop(identified);
        let has_dir_addition = additions
            .iter()
            .any(|(_, item)| item.flags & (DIR | NOT_ENTERED) == DIR);
        let mut need_names: HashMap<String, Option<u32>> = HashMap::new();
        for (row, item) in &updates {
            if item.name != s.text(*row as usize) {
                need_names.entry(item.name.clone()).or_insert(None);
            }
        }
        for (_, item) in &additions {
            need_names.entry(item.name.clone()).or_insert(None);
        }
        let ids_touched = updates.iter().any(|(_, i)| i.id.is_some())
            || additions.iter().any(|(_, i)| i.id.is_some())
            || has_dir_addition;
        let s = Arc::make_mut(published);
        for row in readability {
            s.flags[row as usize] ^= UNREADABLE;
        }
        for row in removed {
            s.flags[row as usize] |= DEAD;
        }
        if !has_dir_addition && need_names.len() <= 64 {
            if !need_names.is_empty() {
                let mut remaining = need_names.len();
                for id in 0..s.strings.len() as u32 {
                    if let Some(slot) = need_names.get_mut(s.strings.get(id)) {
                        if slot.is_none() {
                            *slot = Some(id);
                            remaining -= 1;
                            if remaining == 0 {
                                break;
                            }
                        }
                    }
                }
                for (text, slot) in &mut need_names {
                    if slot.is_none() {
                        *slot = Some(s.strings.push(text));
                    }
                }
            }
            for (row, item) in updates {
                let name_id = need_names
                    .get(&item.name)
                    .and_then(|v| *v)
                    .unwrap_or(s.name[row as usize]);
                item.update_with_name_id(s, row, name_id);
            }
            for (job, item) in additions {
                let name_id = need_names[&item.name].unwrap();
                item.append_with_name_id(s, name_id, &job);
            }
        } else {
            let mut intern = StringInterner::from_pool(&s.strings);
            for (row, item) in updates {
                let name_id = if item.name == s.text(row as usize) {
                    s.name[row as usize]
                } else {
                    intern.intern(&mut s.strings, &item.name).0
                };
                item.update_with_name_id(s, row, name_id);
            }
            let mut queue = VecDeque::new();
            for (job, item) in additions {
                item.append_with_intern(s, &mut intern, &job, &mut queue);
            }
            self.populate(s, &mut intern, queue, token)?;
            drop(intern);
        }
        if ids_touched {
            s.finalize_ids();
        }
        if structural {
            s.reindex();
        }
        Some(true)
    }
}

/// What came of reading one reported directory.
enum Reading {
    Listed(Vec<Item>),
    /// It is no longer at the path it was read under: renamed, moved or deleted.
    NotThere,
    /// It is there but cannot be read, usually for lack of permission.
    Denied,
}

/// Takes the paths the index knows out of `paths` and returns the directories to read for them.
fn take_known_paths(
    s: &IndexSnapshot,
    paths: &mut Vec<PathBuf>,
    rows_before_batch: usize,
    gated: &impl Fn(&Path) -> bool,
) -> VecDeque<Job> {
    let mut jobs = VecDeque::new();
    let mut requested = HashSet::new();
    let mut still_unknown = Vec::new();
    for path in paths.drain(..) {
        let Some(entry) = s.lookup_dir(&path) else {
            still_unknown.push(path);
            continue;
        };
        // A directory added by this batch was read in full when it was added.
        let added_by_this_batch = entry as usize >= rows_before_batch;
        if !added_by_this_batch && requested.insert(entry) {
            jobs.push_back(Job {
                entry,
                gated: gated(&path),
                path,
            });
        }
    }
    *paths = still_unknown;
    jobs
}

/// The folders with something in them that an older version did not enter and this one does.
/// Reading them again adds what is missing.
fn folders_above_newly_entered(s: &IndexSnapshot) -> HashSet<PathBuf> {
    let rows = 0..s.flags.len() as u32;
    let not_entered =
        rows.filter(|&row| s.flags[row as usize] & (DIR | DEAD | NOT_ENTERED) == DIR | NOT_ENTERED);
    not_entered
        .filter_map(|row| {
            let above = s.path_of(s.parent[row as usize])?;
            can_enter(&above.join(s.text(row as usize))).then(|| key(&above))
        })
        .collect()
}

/// The live rows directly inside each of `directories`.
fn live_children(
    s: &IndexSnapshot,
    directories: impl Iterator<Item = u32>,
) -> HashMap<u32, Vec<u32>> {
    let mut children: HashMap<u32, Vec<u32>> =
        directories.map(|entry| (entry, Vec::new())).collect();
    if children.is_empty() {
        return children;
    }
    for (row, parent) in s.parent.iter().enumerate() {
        if s.flags[row] & DEAD != 0 {
            continue;
        }
        if let Some(rows) = children.get_mut(parent) {
            rows.push(row as u32);
        }
    }
    children
}

fn is_unreadable_directory(flags: u8) -> bool {
    flags & (DIR | DEAD | NOT_ENTERED | UNREADABLE) == DIR | UNREADABLE
}

/// Adds the new place of every directory inside `parent` that `updates` gives another name.
fn record_renamed_directories(
    s: &IndexSnapshot,
    parent: &Job,
    updates: &[(u32, Item)],
    renamed: &mut HashMap<u32, Job>,
) {
    for (row, item) in updates {
        let is_directory = item.flags & DIR != 0;
        if is_directory && item.name != s.text(*row as usize) {
            let new_place = Job {
                entry: *row,
                path: parent.path.join(&item.name),
                gated: parent.gated,
            };
            renamed.insert(*row, new_place);
        }
    }
}

/// Where to read `row` now, if this batch renamed it or a directory above it. `renamed` has the
/// new place of each directory renamed so far.
fn job_after_renames(s: &IndexSnapshot, renamed: &HashMap<u32, Job>, row: u32) -> Option<Job> {
    let mut entry = row;
    let mut names_below = Vec::new();
    while entry != ROOT && s.flags[entry as usize] & DEAD == 0 {
        if let Some(renamed_job) = renamed.get(&entry) {
            let mut path = renamed_job.path.clone();
            path.extend(names_below.into_iter().rev());
            return Some(Job {
                entry: row,
                path,
                gated: renamed_job.gated,
            });
        }
        names_below.push(s.text(entry as usize));
        entry = s.parent[entry as usize];
    }
    None
}

fn no_longer_at_its_path(s: &IndexSnapshot, job: &Job) -> bool {
    // A missing root means its drive is gone, not that it was renamed.
    let is_root = s.parent[job.entry as usize] == ROOT;
    !is_root && matches!(job.path.try_exists(), Ok(false))
}

fn nearest_existing_directory_above(s: &IndexSnapshot, job: &Job) -> Option<Job> {
    let mut entry = job.entry;
    for path in job.path.ancestors().skip(1) {
        entry = s.parent[entry as usize];
        if entry == ROOT {
            return None;
        }
        if path.try_exists().ok()? {
            return Some(Job {
                entry,
                path: path.to_owned(),
                gated: job.gated,
            });
        }
    }
    None
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn next_content_version() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn run_usn_catchup(
    s: &mut IndexSnapshot,
    shared: &Shared,
    dirty: &mut HashSet<PathBuf>,
    report: &impl Fn(IndexEvent),
) {
    let mut volumes: HashMap<PathBuf, Vec<usize>> = HashMap::new();
    for (i, r) in s.roots.iter().enumerate() {
        volumes.entry(r.volume.clone()).or_default().push(i);
    }
    for (volume, indices) in volumes {
        let start = Instant::now();
        let mut cursor = s.roots[indices[0]].clone();
        let valid = cursor.journal != 0
            && indices.iter().all(|i| {
                let root = &s.roots[*i];
                cursor.next = cursor.next.min(root.next);
                root.journal == cursor.journal
                    && root.serial == cursor.serial
                    && journal::file_id(&root.path).and_then(|id| s.get_id(&id)) == Some(root.entry)
            });
        let delta = valid
            .then(|| journal::delta(s, &cursor, &shared.stop))
            .flatten();
        let (count, n, fallback) = match delta {
            Some((end, count, ids)) => {
                let n = ids.len();
                for id in ids {
                    if let Some(path) = s.path_of(id) {
                        dirty.insert(key(&path));
                    }
                }
                for i in indices {
                    s.roots[i].next = end;
                }
                (count, n, false)
            }
            // Non-admin or wrapped USN: trust the saved index + live watchers
            // instead of discarding it and rescanning every fixed drive.
            None => (0, 0, true),
        };
        report(IndexEvent::Usn {
            ms: ms(start),
            volume,
            records: count,
            dirty_dirs: n,
            fallback,
        });
        let mut st = shared.state.lock().unwrap();
        st.usn_runs += 1;
        st.usn_fallback |= fallback;
    }
}

fn run(
    mut config: IndexConfig,
    shared: &Shared,
    batch: Duration,
    save_cooldown: Duration,
    evict_idle: Duration,
    rescan: RescanTiming,
    report: impl Fn(IndexEvent),
) {
    struct FinishGate<'a>(&'a Shared);
    impl Drop for FinishGate<'_> {
        fn drop(&mut self) {
            self.0.load_gate.finish(true);
            // Cancellation may exit mid-scan, before the normal worker wake.
            let _ = self.0.persist_overflow();
        }
    }
    let _finish = FinishGate(shared);

    below_normal();
    config.excluded = config.excluded.iter().map(|p| key(p)).collect();
    let paths = roots(&config);
    // Runtime outputs are not part of the persistent user exclusion list.
    let excluded = config.excluded.clone();
    for path in [
        Some(&config.file),
        Some(&config.file.with_extension("tmp")),
        Some(&disk::dirty_path(&config.file)),
        config.diagnostics.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.clone());
        config.excluded.push(key(&absolute));
    }
    {
        let mut meta = shared.meta.write().unwrap();
        meta.roots = paths.iter().map(|p| key(p)).collect();
        meta.excluded = config.excluded.clone();
        meta.initialized = true;
    }
    let config = Arc::new(config);
    let mut watchers = Vec::new();
    for root in &paths {
        let (base, pending, c) = (root.clone(), shared.pending.clone(), config.clone());
        let (armed, ack) = mpsc::sync_channel(1);
        if let Ok(w) = Watcher::start_with_scope(
            root.clone(),
            move |event| match event {
                WatchEvent::Ready
                | WatchEvent::Failed {
                    abandoned: true, ..
                } => {
                    let _ = armed.try_send(());
                }
                WatchEvent::Reload => pending.overflow(),
                WatchEvent::Changes(changes) => {
                    let dirs: HashSet<_> = changes
                        .into_iter()
                        .map(|e| base.join(e.name))
                        .filter(|p| !skipped(p, &c.excluded))
                        .filter_map(|p| p.parent().map(key))
                        .collect();
                    if !dirs.is_empty() {
                        pending.dirty(dirs);
                    }
                }
                _ => {}
            },
            true,
        ) {
            // Arm before choosing the USN cursor or enumerating a non-journal volume.
            while let Err(mpsc::RecvTimeoutError::Timeout) =
                ack.recv_timeout(Duration::from_millis(40))
            {
                if shared.stop.is_cancelled() {
                    return;
                }
            }
            watchers.push(w);
        }
    }

    let start = Instant::now();
    let (status, header, bytes) = {
        let _io = shared.disk_io.lock().unwrap_or_else(|e| e.into_inner());
        if shared.stop.is_cancelled() {
            return;
        }
        disk::peek_header(&config.file)
    };
    let header_matches = status == LoadStatus::Ok
        && header
            .as_ref()
            .is_some_and(|h| h.roots == paths && h.excluded == excluded);
    let header_stats = header.as_ref().and_then(|h| h.stats);
    report(IndexEvent::Load {
        ms: ms(start),
        status,
        entries: header_stats.map_or(0, |s| s.entries),
        dirs: header_stats.map_or(0, |s| s.dirs),
        distinct: header_stats.map_or(0, |s| s.distinct),
        bytes,
    });

    let gates: HashMap<_, _> = paths
        .iter()
        .filter_map(|p| p.ancestors().last())
        .map(|p| (key(p), journal::seek_penalty(p)))
        .collect();
    let gated = |p: &Path| {
        p.ancestors()
            .last()
            .and_then(|v| gates.get(&key(v)))
            .copied()
            .unwrap_or(false)
    };

    let Ok(pool) = Pool::new(config.clone(), shared.stop.clone()) else {
        report(IndexEvent::Error);
        return;
    };

    let mut published: Option<Arc<IndexSnapshot>> = None;
    let mut content_version = 0u64;
    let mut dormant_dirty: HashSet<PathBuf> = HashSet::new();
    let mut last_scan: LastScan = None;
    let mut usn_checked = false;
    let mut rebuild = !header_matches;
    let mut dirty = HashSet::new();
    let mut load_requested = false;
    let mut save_now = false;
    let mut checkpoint_pending = false;
    let mut last_saved_at: Option<Instant> = None;
    let mut retry_at: Option<Instant> = None;

    if header_matches {
        let (saved_dirty, overflow) = disk::load_dirty(&config.file, MAX_PENDING_DIRTY);
        dormant_dirty = saved_dirty;
        if overflow {
            let mut pending = shared.pending.state.lock().unwrap();
            let now = Instant::now();
            pending
                .overflow
                .get_or_insert(now.checked_sub(rescan.quiet).unwrap_or(now));
            pending.dirty.clear();
            pending.dirty_since = None;
        }
        shared.pending.set_dormant(true);
        let mut st = shared.state.lock().unwrap();
        st.ready = true;
        st.scanning = false;
        st.loads += 1;
        st.roots = paths.len();
        if let Some(stats) = header_stats {
            st.entries = stats.entries;
            st.dirs = stats.dirs;
            st.distinct = stats.distinct;
        }
        let state = st.clone();
        drop(st);
        report(IndexEvent::State(state));
    } else {
        let mut st = shared.state.lock().unwrap();
        st.scanning = true;
        st.loads += 1;
        let state = st.clone();
        drop(st);
        report(IndexEvent::State(state));
    }

    let mut initial = !header_matches;
    while !shared.stop.is_cancelled() {
        let overflow = shared.pending.state.lock().unwrap().overflow.is_some();
        if overflow {
            if shared.persist_overflow().is_err() {
                report(IndexEvent::Error);
            }
            shared.pending.set_dormant(true);
            shared.snapshot.write().unwrap().take();
            published = None;
            dormant_dirty.clear();
            dirty.clear();
            checkpoint_pending = false;
            last_saved_at = None;
            retry_at = None;
        }
        // 1. Handle on-demand load while dormant.
        let mut notify_load = load_requested;
        let scan_requested = overflow && load_requested;
        if published.is_none() && (load_requested || save_now) && !rebuild {
            if overflow {
                if notify_load {
                    shared.load_gate.finish(false);
                    notify_load = false;
                }
            } else {
                let load_start = Instant::now();
                let (load_status, loaded, load_bytes) = {
                    let _io = shared.disk_io.lock().unwrap_or_else(|e| e.into_inner());
                    if shared.stop.is_cancelled() {
                        return;
                    }
                    disk::load(&config.file, &shared.stop)
                };
                if shared.stop.is_cancelled() {
                    return;
                }
                let valid = load_status == LoadStatus::Ok
                    && loaded.as_ref().is_some_and(|s| {
                        s.roots.iter().map(|r| &r.path).eq(paths.iter()) && s.excluded == excluded
                    });
                if let (true, Some(mut s)) = (valid, loaded) {
                    let loaded_entries = s.live_count();
                    report(IndexEvent::Load {
                        ms: ms(load_start),
                        status: LoadStatus::Ok,
                        entries: loaded_entries,
                        dirs: s.dir_count,
                        distinct: s.strings.len(),
                        bytes: load_bytes,
                    });
                    let is_first_load = !usn_checked;
                    if is_first_load {
                        usn_checked = true;
                        run_usn_catchup(&mut s, shared, &mut dirty, &report);
                    }
                    dirty.extend(dormant_dirty.drain());
                    let mut snap = Arc::new(s);
                    let mut mutated = false;
                    if !dirty.is_empty() {
                        let paths = dirty.drain().collect();
                        let Some(changed) =
                            pool.refresh_reported_paths(&mut snap, paths, gated, &shared.stop)
                        else {
                            return;
                        };
                        mutated = changed;
                    }
                    let alive = snap.alive();
                    let entries = alive.iter().filter(|&&live| live).count();
                    if mutated && alive.len() - entries > alive.len() / 4 {
                        Arc::make_mut(&mut snap).compact(alive);
                    }
                    if content_version == 0 || mutated {
                        content_version = next_content_version();
                    }
                    Arc::make_mut(&mut snap).content_version = content_version;
                    let old = shared.snapshot.write().unwrap().replace(snap.clone());
                    drop(old);
                    shared.pending.finish_own_changes();
                    if is_first_load {
                        // Step 2 reads them. The searches that wait for this index get it as it
                        // is, because a cloud drive can take many seconds.
                        dirty = folders_above_newly_entered(&snap);
                    }
                    published = Some(snap);
                    shared.pending.set_dormant(false);
                    shared.touch_access();
                    {
                        let mut st = shared.state.lock().unwrap();
                        st.ready = true;
                        st.scanning = false;
                        st.entries = entries;
                        st.dirs = published.as_ref().unwrap().dir_count;
                        st.distinct = published.as_ref().unwrap().strings.len();
                        st.roots = published.as_ref().unwrap().roots.len();
                        let state = st.clone();
                        drop(st);
                        report(IndexEvent::State(state));
                    }
                    if notify_load {
                        shared.load_gate.finish(false);
                        notify_load = false;
                    }
                    checkpoint_pending |= mutated;
                    if mutated {
                        last_saved_at = Some(Instant::now());
                    }
                } else {
                    if notify_load {
                        shared.load_gate.finish(false);
                        notify_load = false;
                    }
                    rebuild = true;
                    dormant_dirty.clear();
                }
            }
        }

        // 2. Handle full rebuild or live incremental refresh while resident.
        if rebuild || scan_requested {
            rebuild = shared.begin_scan(rebuild, last_scan, rescan);
        }
        let scanning = rebuild || (published.is_some() && !dirty.is_empty());
        let mut mutated = false;
        if scanning {
            if !initial {
                let mut state = shared.state.lock().unwrap();
                state.scanning = true;
                let scanning_state = state.clone();
                drop(state);
                report(IndexEvent::State(scanning_state));
            }
            let start = Instant::now();
            if rebuild {
                let mut jobs = VecDeque::new();
                // A forced rebuild may have raced a fresh overflow since the last wake.
                if shared.persist_overflow().is_err() {
                    report(IndexEvent::Error);
                }
                if shared.stop.is_cancelled() {
                    return;
                }
                dormant_dirty.clear();
                let mut fresh = IndexSnapshot {
                    excluded: excluded.clone(),
                    ..Default::default()
                };
                let mut intern = StringInterner::with_capacity(4096);
                for p in &paths {
                    let volume = p.ancestors().last().unwrap_or(p).to_owned();
                    let (journal, _, next) = journal::cursor(&volume).unwrap_or_default();
                    let entry = fresh.push_with(&mut intern, ROOT, "", DIR, 0, 0);
                    let fid = journal::file_id(p);
                    if let Some(id) = fid {
                        fresh.push_id_unsorted(id, entry);
                    }
                    fresh.roots.push(Root {
                        path: p.clone(),
                        entry,
                        volume,
                        serial: fid.map_or(0, |f| f.volume),
                        journal,
                        next,
                    });
                    jobs.push_back(Job {
                        entry,
                        path: p.clone(),
                        gated: gated(p),
                    });
                }
                if pool
                    .populate(&mut fresh, &mut intern, jobs, &shared.stop)
                    .is_none()
                    || shared.stop.is_cancelled()
                {
                    return;
                }
                drop(intern);
                fresh.finalize_ids();
                fresh.reindex();
                fresh.shrink_to_fit();
                last_scan = Some((Instant::now(), start.elapsed()));
                report(IndexEvent::Scan {
                    ms: ms(start),
                    entries: fresh.flags.len(),
                    dirs: fresh.dir_count,
                    threads: threads(),
                    hdd_gated: gates.values().any(|v| *v),
                });
                published = Some(Arc::new(fresh));
                shared.pending.set_dormant(false);
                shared.touch_access();
                usn_checked = true;
                mutated = true;
                save_now = true;
            } else if let Some(snap) = published.as_mut() {
                let paths = dirty.drain().collect();
                let Some(changed) = pool.refresh_reported_paths(snap, paths, gated, &shared.stop)
                else {
                    return;
                };
                mutated = changed;
            }
            dirty.clear();
        }
        if shared.stop.is_cancelled() {
            return;
        }
        if let Some(snap) = published.as_mut() {
            if initial || mutated {
                let alive = snap.alive();
                let entries = alive.iter().filter(|&&live| live).count();
                if mutated && alive.len() - entries > alive.len() / 4 {
                    Arc::make_mut(snap).compact(alive);
                }
                content_version = next_content_version();
                Arc::make_mut(snap).content_version = content_version;
                let old = shared.snapshot.write().unwrap().replace(snap.clone());
                drop(old);
                let mut st = shared.state.lock().unwrap();
                st.entries = entries;
                st.dirs = snap.dir_count;
                st.distinct = snap.strings.len();
                st.roots = snap.roots.len();
            }
        }
        shared.pending.finish_own_changes();
        if notify_load {
            shared.load_gate.finish(false);
        }

        // 3. Checkpoint save and idle memory eviction when resident.
        let now = Instant::now();
        let evict_at = published
            .as_ref()
            .map(|_| shared.last_access() + evict_idle);
        let evict_due = evict_at.is_some_and(|t| t <= now);
        checkpoint_pending |= mutated || (published.is_some() && save_now);
        let due = retry_at.or_else(|| last_saved_at.map(|t| t + save_cooldown));
        let saving = published.is_some()
            && checkpoint_pending
            // A valid header lets the next startup defer recovery to the first search.
            && (initial || shared.pending.state.lock().unwrap().overflow.is_none())
            && (save_now || evict_due || due.is_none_or(|t| t <= now));
        let mut failed = false;
        if saving {
            if let Some(snap) = published.as_ref() {
                let start = Instant::now();
                let saved = {
                    let _io = shared.disk_io.lock().unwrap_or_else(|e| e.into_inner());
                    if shared.stop.is_cancelled() {
                        return;
                    }
                    let saved = disk::save(&config.file, snap, &shared.stop);
                    if saved.is_ok() {
                        let pending = shared.pending.state.lock().unwrap();
                        if pending.overflow.is_none() {
                            disk::remove_dirty(&config.file);
                        }
                    }
                    saved
                };
                if shared.stop.is_cancelled() {
                    return;
                }
                if let Ok(bytes) = saved {
                    last_saved_at = Some(Instant::now());
                    checkpoint_pending = false;
                    retry_at = None;
                    shared.state.lock().unwrap().saves += 1;
                    report(IndexEvent::Save {
                        ms: ms(start),
                        entries: snap.flags.len(),
                        bytes,
                    });
                } else {
                    retry_at = Some(Instant::now() + SAVE_RETRY);
                    failed = true;
                }
            }
        }
        if initial || scanning || saving {
            let mut st = shared.state.lock().unwrap();
            st.ready = true;
            st.scanning = false;
            let state = st.clone();
            drop(st);
            report(if failed {
                IndexEvent::Error
            } else {
                IndexEvent::State(state)
            });
        }
        initial = false;

        // If resident, idle past evict_idle, and cleanly saved on disk, drop in-memory snapshot.
        if published.is_some()
            && !checkpoint_pending
            && !failed
            && shared.last_access() + evict_idle <= Instant::now()
        {
            let mut pending = shared.pending.state.lock().unwrap();
            if !pending.stop
                && !pending.rebuild
                && !pending.load_requested
                && !pending.save_now
                && pending.dirty.is_empty()
                && shared.last_access() + evict_idle <= Instant::now()
            {
                pending.dormant = true;
                drop(pending);
                let old = shared.snapshot.write().unwrap().take();
                drop(old);
                published = None;
                last_saved_at = None;
                retry_at = None;
            }
        }

        let checkpoint_deadline = if published.is_some() && checkpoint_pending {
            retry_at.or(due)
        } else {
            None
        };
        let evict_deadline = published
            .as_ref()
            .map(|_| shared.last_access() + evict_idle);
        let work = shared
            .pending
            .wait(batch, checkpoint_deadline, evict_deadline);
        if work.stop {
            if published.is_none() && shared.pending.state.lock().unwrap().overflow.is_none() {
                dormant_dirty.extend(work.dirty);
                if !dormant_dirty.is_empty() && dormant_dirty.len() <= MAX_PENDING_DIRTY {
                    disk::save_dirty(&config.file, &dormant_dirty);
                }
            }
            return;
        }
        rebuild = work.rebuild;
        load_requested = work.load_requested;
        save_now = work.save_now;
        dirty = work.dirty;
    }
}
