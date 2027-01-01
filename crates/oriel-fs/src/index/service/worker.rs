//! The thread behind an [`IndexService`]: loads the saved index, scans, follows changes, saves,
//! and gives the memory back.

use super::*;
use crate::index::disk::HeaderMeta;
use std::{cell::OnceCell, convert::Infallible};

pub(super) mod network;

/// The service ends: nothing is published or written any more.
struct Stopped;
type Step<T = ()> = Result<T, Stopped>;

/// How long the thread waits for more before it does something.
#[derive(Clone, Copy)]
pub(super) struct Timing {
    /// From the first change that Windows reports until the folders are read.
    pub batch: Duration,
    /// From one save to the next.
    pub save_cooldown: Duration,
    /// From the last search until the index leaves the memory.
    pub evict_idle: Duration,
    pub rescan: RescanTiming,
}

pub(super) fn run(
    config: IndexConfig,
    shared: &Shared,
    timing: Timing,
    report: impl Fn(IndexEvent),
) {
    struct FinishGate<'a>(&'a Shared);
    impl Drop for FinishGate<'_> {
        fn drop(&mut self) {
            self.0.load_gate.finish(true);
            // Cancellation may exit mid-scan, before the normal worker wake.
            let _ = self.0.hand_over_unread_changes();
        }
    }
    let _finish = FinishGate(shared);

    crate::lower_worker_priority();
    if let Ok(mut worker) = Worker::start(config, shared, timing, report) {
        let Err(Stopped) = worker.work_until_stopped();
    }
}

struct Worker<'a, R> {
    shared: &'a Shared,
    config: Arc<IndexConfig>,
    timing: Timing,
    report: R,
    roots: Vec<PathBuf>,
    /// What the user leaves out. `config.excluded` also has the files of the index itself.
    user_excluded: Vec<PathBuf>,
    /// Asking the drives opens them, so that waits until something is read.
    slow_drives: OnceCell<SlowDrives>,
    pool: Pool,
    watchers: Vec<RootWatch>,
    /// What searches get. `None` while only the file has the index.
    index: Option<Arc<IndexSnapshot>>,
    content_version: u64,
    /// From an earlier run of the program: folders that changed after its last save.
    changed_before_start: HashSet<PathBuf>,
    has_caught_up: bool,
    /// In memory or in the file.
    has_index: bool,
    /// `None` as well if something could not be read since then, so that the next refresh reads
    /// everything.
    last_scan: LastScan,
    is_first_round: bool,
    is_save_pending: bool,
    last_saved_at: Option<Instant>,
    retry_save_at: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Saving {
    NotDue,
    Done,
    Failed,
}

#[derive(Clone, Copy, PartialEq)]
enum Install {
    PublishChanged,
    PublishUnchanged,
    SaveWhileDormant,
}

impl<'a, R: Fn(IndexEvent)> Worker<'a, R> {
    fn start(mut config: IndexConfig, shared: &'a Shared, timing: Timing, report: R) -> Step<Self> {
        config.excluded = config.excluded.iter().map(|p| key(p)).collect();
        // A failed enumeration must never replace a saved index with an empty one.
        let roots = roots(&config).ok_or(Stopped)?;
        if config.updates == IndexUpdates::Network {
            // Each share has its own pool. Keep the load on its server small.
            config.scan_threads = config.scan_threads.clamp(1, 2);
        }
        let user_excluded = config.excluded.clone();
        exclude_own_files(&mut config);
        {
            let mut meta = shared.meta.write().unwrap();
            meta.roots = roots.iter().map(|p| key(p)).collect();
            meta.excluded = config.excluded.clone();
            meta.initialized = true;
        }
        let config = Arc::new(config);
        let watchers = match config.updates {
            // Arm before choosing the USN cursor or enumerating a non-journal volume.
            IndexUpdates::Watched => watch(&roots, &config, shared)?,
            IndexUpdates::OnRequest | IndexUpdates::Network => Vec::new(),
        };
        let saved = read_header(&config.file, shared, &report)?;
        let Ok(pool) = Pool::new(config.clone(), shared.stop.clone()) else {
            report(IndexEvent::Error);
            return Err(Stopped);
        };
        let mut worker = Self {
            shared,
            config,
            timing,
            report,
            roots,
            user_excluded,
            slow_drives: OnceCell::new(),
            pool,
            watchers,
            index: None,
            content_version: 0,
            changed_before_start: HashSet::new(),
            has_caught_up: false,
            has_index: false,
            last_scan: None,
            is_first_round: true,
            is_save_pending: false,
            last_saved_at: None,
            retry_save_at: None,
        };
        worker.announce(saved);
        Ok(worker)
    }

    /// A saved index of the same folders stays in its file until somebody searches. Without one
    /// the first round scans.
    fn announce(&mut self, saved: Option<HeaderMeta>) {
        let usable = saved.filter(|saved| self.matches_scope(&saved.roots, &saved.excluded));
        self.has_index = usable.is_some();
        self.is_first_round = !self.has_index;
        if let Some(saved) = &usable {
            if self.config.updates == IndexUpdates::Watched {
                self.take_over_unread_changes();
                // Rewrite the trimmed tree even if nobody searches. Otherwise the extra
                // roots and their counts would return at every startup.
                if saved.roots.len() > self.roots.len() {
                    self.shared.pending.state.lock().unwrap().save_now = true;
                }
            }
            self.shared.pending.set_dormant(true);
            if self.config.refresh_on_start {
                self.shared.pending.refresh();
            }
        }
        self.report_state(|state| {
            state.loads += 1;
            state.ready = self.has_index;
            state.scanning = !self.has_index;
            let Some(saved) = usable else { return };
            state.roots = self.roots.len();
            if let Some(stats) = saved.stats {
                state.entries = stats.entries;
                state.dirs = stats.dirs;
                state.distinct = stats.distinct;
            }
        });
    }

    fn take_over_unread_changes(&mut self) {
        let (changed, overflow) = disk::load_dirty(&self.config.file, MAX_PENDING_DIRTY);
        self.changed_before_start = changed;
        if overflow {
            let mut pending = self.shared.pending.state.lock().unwrap();
            let now = Instant::now();
            let quiet_already = now.checked_sub(self.timing.rescan.quiet).unwrap_or(now);
            pending.overflow.get_or_insert(quiet_already);
            pending.dirty.clear();
            pending.renames.clear();
            pending.dirty_since = None;
        }
    }

    fn work_until_stopped(&mut self) -> Result<Infallible, Stopped> {
        if self.config.updates == IndexUpdates::Network {
            return self.follow_share();
        }
        let mut work = Work {
            rebuild: self.is_first_round,
            ..Default::default()
        };
        loop {
            self.go_on()?;
            self.do_round(work)?;
            work = self.wait_for_work();
            if work.stop {
                return Err(Stopped);
            }
        }
    }

    fn go_on(&self) -> Step {
        if self.shared.stop.is_cancelled() {
            return Err(Stopped);
        }
        Ok(())
    }

    fn do_round(&mut self, mut work: Work) -> Step {
        work.refresh &= !self.has_just_scanned();
        let has_overflowed = self.shared.pending.has_overflowed();
        if has_overflowed {
            self.forget_index_after_overflow();
            work.dirty.clear();
        }

        if let Some(release) = work.release {
            return self.release_drive(release, has_overflowed);
        }

        let mut has_waiting_searches = work.load_requested;
        // Reported changes are only here now, even if the refresh that came with them is skipped.
        let is_index_wanted =
            work.load_requested || work.save_now || work.refresh || !work.dirty.is_empty();
        if self.index.is_none() && is_index_wanted && !work.rebuild {
            // After an overflow the file is out of date as well, and a scan would take too long.
            if !has_overflowed {
                match self.load_saved_index(&mut work)? {
                    Some(left_to_read) => work.dirty = left_to_read,
                    None => work.rebuild = true,
                }
            }
            // A search may have arrived during the load triggered by a reconnect.
            // It can use the saved tree before the potentially slow refresh starts.
            if std::mem::take(&mut has_waiting_searches) || work.refresh {
                self.shared.load_gate.finish(false);
            }
        }

        let has_read = self.read_what_is_due(&mut work, has_overflowed)?;
        self.go_on()?;
        self.shared.pending.finish_own_changes();
        if has_waiting_searches {
            self.shared.load_gate.finish(false);
        }

        self.finish_round(work.save_now, has_read)?;
        self.free_memory_if_unused();
        Ok(())
    }

    /// Saves if it is time for that, and tells how far the index is.
    fn finish_round(&mut self, save_now: bool, has_read: bool) -> Step {
        let saving = self.save_if_due(save_now)?;
        if self.is_first_round || has_read || saving != Saving::NotDue {
            self.report_end_of_work(saving);
        }
        self.is_first_round = false;
        Ok(())
    }

    /// Reads all folders or only the changed ones. Returns whether there was anything to read.
    fn read_what_is_due(&mut self, work: &mut Work, has_overflowed: bool) -> Step<bool> {
        let is_forced = work.rebuild || work.refresh;
        let is_scan_due = (is_forced || (has_overflowed && work.load_requested))
            && self
                .shared
                .begin_scan(is_forced, self.last_scan, self.timing.rescan);
        let has_changes = self.index.is_some() && !work.dirty.is_empty();
        if !is_scan_due && !has_changes {
            return Ok(false);
        }
        if !self.is_first_round {
            self.report_state(|state| state.scanning = true);
        }
        if !is_scan_due {
            self.follow_changes(work)?;
        } else if let Some(index) = self.scan_everything()? {
            self.go_on()?;
            self.shared.pending.set_dormant(false);
            self.shared.touch_access();
            let known = self.index.take().filter(|_| !work.rebuild);
            match known.filter(|known| known.has_same_files(&index)) {
                // Its version stays, so whoever has built something from it can keep that.
                Some(known) => self.install(known, Install::PublishUnchanged),
                None => {
                    self.install(Arc::new(index), Install::PublishChanged);
                    self.is_save_pending = true;
                    work.save_now = true;
                }
            }
        }
        Ok(true)
    }

    fn has_just_scanned(&self) -> bool {
        self.last_scan
            .is_some_and(|(end, took)| end.elapsed() < rest_after_scan(took))
    }

    fn wait_for_work(&self) -> Work {
        let is_resident = self.index.is_some();
        let save_at = self
            .save_at()
            .filter(|_| is_resident && self.is_save_pending);
        let free_at = is_resident.then(|| self.unused_at());
        self.shared
            .pending
            .wait(self.timing.batch, save_at, free_at)
    }

    /// Too much has changed to know what. Only a scan can tell, and the next search asks for it.
    fn forget_index_after_overflow(&mut self) {
        if self.shared.persist_overflow().is_err() {
            (self.report)(IndexEvent::Error);
        }
        self.shared.pending.set_dormant(true);
        self.shared.snapshot.write().unwrap().take();
        self.index = None;
        self.changed_before_start.clear();
        self.is_save_pending = false;
        self.last_saved_at = None;
        self.retry_save_at = None;
    }

    /// Loads the index and reads what has changed since it was saved. Returns the folders that
    /// are to be read after that, or `None` if the file has no index of these folders.
    fn load_saved_index(&mut self, work: &mut Work) -> Step<Option<HashSet<PathBuf>>> {
        let Some(mut index) = self.read_saved_index()? else {
            self.changed_before_start.clear();
            self.has_index = false;
            return Ok(None);
        };
        // Without a watcher the next refresh finds everything, and until then no folder is opened.
        let is_watched = self.config.updates == IndexUpdates::Watched;
        let is_first_load = is_watched && !std::mem::replace(&mut self.has_caught_up, true);
        if is_first_load {
            run_usn_catchup(&mut index, self.shared, &mut work.dirty, &self.report);
        }
        work.dirty.extend(self.changed_before_start.drain());
        let mut index = Arc::new(index);
        let Some(is_changed) = self.read_changed_folders(&mut index, work)? else {
            // This index has only a part of the changes now, but the one in the file is complete.
            return self.load_saved_index(&mut Work::default());
        };
        let mode = if is_changed {
            Install::PublishChanged
        } else {
            Install::PublishUnchanged
        };
        self.install(index, mode);
        self.shared.pending.finish_own_changes();
        // The searches that wait for this index get it as it is, because a cloud drive can take
        // many seconds.
        let left_to_read = match &self.index {
            Some(index) if is_first_load => folders_above_newly_entered(index),
            _ => HashSet::new(),
        };
        self.shared.pending.set_dormant(false);
        self.shared.touch_access();
        self.report_end_of_work(Saving::NotDue);
        if is_changed {
            self.is_save_pending = true;
            self.last_saved_at = Some(Instant::now());
        }
        Ok(Some(left_to_read))
    }

    fn release_drive(&mut self, release: DriveRelease, overflow: bool) -> Step {
        let root = key(&release.root);
        let belongs = |p: &Path| key(p).starts_with(&root);
        self.watchers.retain(|watch| !belongs(&watch.root));

        // Match the saved file against the original scope before removing any roots.
        // Overflow already discarded the snapshot. Its file is stale too, so leave
        // the rescan marker and cooldown alone and do not split it.
        let mode = if self.index.is_some() {
            Install::PublishChanged
        } else {
            Install::SaveWhileDormant
        };
        let source = if mode == Install::SaveWhileDormant && !overflow {
            self.read_saved_index()?.map(Arc::new)
        } else {
            self.index.take()
        };
        self.remove_roots(belongs);

        if let Some(index) = source {
            // Save the late copy first. After an interruption, startup can trim a
            // duplicate from main. If this write fails, reconnect will scan the drive.
            let _ = self.write_file(&release.file, &index.select_roots(belongs))?;

            let kept = Arc::new(index.select_roots(|p| !belongs(p)));
            drop(index);
            self.install(kept, mode);
            let saved = self.save_if_due(true)?;
            if mode == Install::SaveWhileDormant {
                self.index = None;
            }
            self.report_end_of_work(saved);
        }

        (release.done)();
        Ok(())
    }

    fn remove_roots(&mut self, belongs: impl Fn(&Path) -> bool) {
        self.roots.retain(|p| !belongs(p));
        self.shared.meta.write().unwrap().roots = self.roots.iter().map(|p| key(p)).collect();
        self.change_state(|s| s.roots = self.roots.len());
    }

    fn matches_scope(&self, saved: &[PathBuf], excluded: &[PathBuf]) -> bool {
        if excluded != self.user_excluded {
            return false;
        }
        match self.config.updates {
            IndexUpdates::Watched => return self.roots.iter().all(|r| saved.contains(r)),
            IndexUpdates::Network => return saved == self.roots,
            IndexUpdates::OnRequest => {}
        }
        // The file belongs to one serial number. Only its drive letter may have changed.
        let relative = |path: &PathBuf| path.components().skip(1).collect::<PathBuf>();
        saved
            .iter()
            .map(relative)
            .eq(self.roots.iter().map(relative))
    }

    fn read_saved_index(&self) -> Step<Option<IndexSnapshot>> {
        let start = Instant::now();
        let (status, index, bytes) = {
            let _io = self
                .shared
                .disk_io
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.go_on()?;
            disk::load(&self.config.file, &self.shared.stop)
        };
        self.go_on()?;
        let index = index.and_then(|mut index| {
            let paths: Vec<_> = index.roots.iter().map(|root| root.path.clone()).collect();
            if !self.matches_scope(&paths, &index.excluded) {
                return None;
            }
            if self.config.updates == IndexUpdates::Watched {
                if paths.len() > self.roots.len() {
                    index = index.select_roots(|path| self.roots.iter().any(|r| r == path));
                }
                return Some(index);
            }
            for (root, path) in index.roots.iter_mut().zip(&self.roots) {
                root.path.clone_from(path);
                root.volume = path.ancestors().last().unwrap_or(path).to_owned();
            }
            Some(index)
        });
        if let Some(index) = &index {
            (self.report)(IndexEvent::Load {
                ms: ms(start),
                status,
                entries: index.live_count(),
                dirs: index.dir_count,
                distinct: index.strings.len(),
                bytes,
            });
        }
        Ok(index)
    }

    fn follow_changes(&mut self, work: &mut Work) -> Step {
        let Some(mut index) = self.index.clone() else {
            return Ok(());
        };
        if self.read_changed_folders(&mut index, work)? == Some(true) {
            self.install(index, Install::PublishChanged);
            self.is_save_pending = true;
        }
        Ok(())
    }

    /// Whether anything is different now, or `None` if the reading was stopped.
    fn read_changed_folders(
        &mut self,
        index: &mut Arc<IndexSnapshot>,
        work: &mut Work,
    ) -> Step<Option<bool>> {
        if work.dirty.is_empty() {
            return Ok(Some(false));
        }
        let folders = work.dirty.drain().collect();
        let renames = std::mem::take(&mut work.renames);
        let is_slow = |path: &Path| self.slow_drives().have(path);
        let result = self.read_folders(|pool, stop| {
            pool.refresh_reported_paths(index, folders, renames, is_slow, stop)
        })?;
        if result.is_none() {
            self.last_scan = None;
        }
        Ok(result)
    }

    fn slow_drives(&self) -> &SlowDrives {
        self.slow_drives.get_or_init(|| match self.config.updates {
            // The drives of a server are its own business.
            IndexUpdates::Network => SlowDrives(HashSet::new()),
            IndexUpdates::Watched | IndexUpdates::OnRequest => SlowDrives::of(&self.roots),
        })
    }

    /// `None` if reading stopped, is forbidden or the drive is missing. All folders close then too.
    fn read_folders<T>(
        &self,
        read: impl FnOnce(&Pool, &CancellationToken) -> Option<T>,
    ) -> Step<Option<T>> {
        let _registration = if let Some(protect) = &self.config.protect_read {
            let pending = self.shared.pending.clone();
            let stop = Box::new(move |limit| pending.stop_reading(limit));
            let Some(guard) = protect(stop) else {
                return Ok(None);
            };
            Some(guard)
        } else {
            None
        };
        let Some(stop) = self.shared.pending.begin_reading() else {
            self.go_on()?;
            return Ok(None);
        };
        // A missing drive can also look like an unreadable folder in an incremental update.
        let available = || {
            self.config.updates != IndexUpdates::OnRequest
                || self.roots.iter().all(|root| is_available(root))
        };
        let result = if available() {
            read(&self.pool, &stop).filter(|_| available())
        } else {
            None
        };
        self.pool.close_folders();
        self.shared.pending.end_reading();
        self.go_on()?;
        Ok(result)
    }

    /// `None` if the reading was stopped, or if the drive of an index without a watcher is gone:
    /// files that were not found there are not deleted.
    fn scan_everything(&mut self) -> Step<Option<IndexSnapshot>> {
        let start = Instant::now();
        self.last_scan = None;
        // A forced rebuild may have raced a fresh overflow since the last wake.
        if self.shared.persist_overflow().is_err() {
            (self.report)(IndexEvent::Error);
        }
        self.go_on()?;
        self.changed_before_start.clear();
        let Some(mut index) = self.read_folders(|pool, stop| self.read_all_roots(pool, stop))?
        else {
            return Ok(None);
        };
        index.finalize_ids();
        index.reindex();
        index.shrink_to_fit();
        self.last_scan = Some((Instant::now(), start.elapsed()));
        self.change_state(|state| state.last_scan = Some(Instant::now()));
        self.has_caught_up = true;
        (self.report)(IndexEvent::Scan {
            ms: ms(start),
            entries: index.flags.len(),
            dirs: index.dir_count,
            threads: self.config.scan_threads,
            hdd_gated: self.slow_drives().are_there(),
        });
        Ok(Some(index))
    }

    fn read_all_roots(&self, pool: &Pool, stop: &CancellationToken) -> Option<IndexSnapshot> {
        let mut index = IndexSnapshot {
            excluded: self.user_excluded.clone(),
            ..Default::default()
        };
        let mut intern = StringInterner::with_capacity(4096);
        let mut jobs = VecDeque::new();
        for root in &self.roots {
            let entry = add_root(&mut index, &mut intern, root, self.config.updates);
            jobs.push_back(Job {
                entry,
                path: root.clone(),
                gated: self.slow_drives().have(root),
            });
        }
        pool.populate(&mut index, &mut intern, jobs, stop)?;
        Some(index)
    }

    fn install(&mut self, mut index: Arc<IndexSnapshot>, mode: Install) {
        let is_changed = mode != Install::PublishUnchanged;
        if self.config.updates == IndexUpdates::Network && !index.network {
            Arc::make_mut(&mut index).network = true;
        }
        let alive = index.alive();
        let entries = alive.iter().filter(|&&live| live).count();
        if is_changed && alive.len() - entries > alive.len() / 4 {
            Arc::make_mut(&mut index).compact(alive);
        }
        if is_changed || self.content_version == 0 {
            self.content_version = next_content_version();
        }
        // To change it copies everything if a search has it as well.
        if index.content_version != self.content_version {
            Arc::make_mut(&mut index).content_version = self.content_version;
        }
        if mode != Install::SaveWhileDormant {
            let old = self.shared.snapshot.write().unwrap().replace(index.clone());
            drop(old);
        }
        self.change_state(|state| {
            state.entries = entries;
            state.dirs = index.dir_count;
            state.distinct = index.strings.len();
            state.roots = index.roots.len();
        });
        self.index = Some(index);
        self.has_index = true;
    }

    fn save_if_due(&mut self, is_requested: bool) -> Step<Saving> {
        let Some(index) = self.index.clone() else {
            return Ok(Saving::NotDue);
        };
        self.is_save_pending |= is_requested;
        let now = Instant::now();
        // A valid header lets the next startup defer recovery to the first search.
        let is_worth_saving = self.is_first_round || !self.shared.pending.has_overflowed();
        let is_due =
            is_requested || self.is_unused() || self.save_at().is_none_or(|save_at| save_at <= now);
        if !(self.is_save_pending && is_worth_saving && is_due) {
            return Ok(Saving::NotDue);
        }
        let Ok(bytes) = self.write_file(&self.config.file, &index)? else {
            self.retry_save_at = Some(Instant::now() + SAVE_RETRY);
            return Ok(Saving::Failed);
        };
        self.is_save_pending = false;
        self.last_saved_at = Some(Instant::now());
        self.retry_save_at = None;
        self.shared.state.lock().unwrap().saves += 1;
        (self.report)(IndexEvent::Save {
            ms: ms(now),
            entries: index.flags.len(),
            bytes,
        });
        Ok(Saving::Done)
    }

    fn write_file(&self, file: &Path, index: &IndexSnapshot) -> Step<io::Result<usize>> {
        let written = {
            let _io = self
                .shared
                .disk_io
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.go_on()?;
            let written = disk::save(file, index, &self.shared.stop);
            if written.is_ok() && file == self.config.file {
                // Held meanwhile, so that no overflow is marked in between and lost.
                let mut pending = self.shared.pending.state.lock().unwrap();
                if pending.dormant {
                    // A dormant split only copied saved rows. Keep the record of changes
                    // that have yet to be read into this snapshot.
                    return Ok(written);
                }
                pending.unsaved.clear();
                if pending.overflow.is_none() && self.config.updates == IndexUpdates::Watched {
                    disk::remove_dirty(file);
                }
            }
            written
        };
        self.go_on()?;
        Ok(written)
    }

    /// `None`: at once.
    fn save_at(&self) -> Option<Instant> {
        let after_the_last = self.last_saved_at.map(|at| at + self.timing.save_cooldown);
        self.retry_save_at.or(after_the_last)
    }

    fn unused_at(&self) -> Instant {
        self.shared.last_access() + self.timing.evict_idle
    }

    fn is_unused(&self) -> bool {
        self.unused_at() <= Instant::now()
    }

    /// Only what is in the file can leave the memory.
    fn free_memory_if_unused(&mut self) {
        if self.index.is_none() || self.is_save_pending || !self.is_unused() {
            return;
        }
        let mut pending = self.shared.pending.state.lock().unwrap();
        let has_work = pending.stop
            || pending.rebuild
            || pending.load_requested
            || pending.save_now
            || !pending.dirty.is_empty();
        // Asked again, because a search can have come before the lock.
        if has_work || !self.is_unused() {
            return;
        }
        pending.dormant = true;
        drop(pending);
        let old = self.shared.snapshot.write().unwrap().take();
        drop(old);
        self.index = None;
        self.last_saved_at = None;
        self.retry_save_at = None;
    }

    fn report_end_of_work(&self, saving: Saving) {
        let state = self.change_state(|state| {
            state.ready = self.has_index;
            state.scanning = false;
        });
        (self.report)(match saving {
            Saving::Failed => IndexEvent::Error,
            Saving::NotDue | Saving::Done => IndexEvent::State(state),
        });
    }

    fn report_state(&self, change: impl FnOnce(&mut IndexState)) {
        let state = self.change_state(change);
        (self.report)(IndexEvent::State(state));
    }

    /// The lock ends here, because whoever gets a report may ask for the state.
    fn change_state(&self, change: impl FnOnce(&mut IndexState)) -> IndexState {
        let mut state = self.shared.state.lock().unwrap();
        change(&mut state);
        state.clone()
    }
}

/// The program writes these itself. They are not part of what the user leaves out.
fn exclude_own_files(config: &mut IndexConfig) {
    let mut own_outputs = config.own_outputs.clone();
    own_outputs.push(config.file.clone());
    own_outputs.push(config.file.with_extension("tmp"));
    own_outputs.push(disk::dirty_path(&config.file));
    for path in own_outputs {
        let absolute = std::path::absolute(&path).unwrap_or(path);
        config.excluded.push(key(&absolute));
    }
}

struct RootWatch {
    root: PathBuf,
    // Dropping this handle stops the watch for this root.
    _watcher: Watcher,
}

fn watch(roots: &[PathBuf], config: &Arc<IndexConfig>, shared: &Shared) -> Step<Vec<RootWatch>> {
    let mut watchers = Vec::new();
    for root in roots {
        let (base, pending, c) = (root.clone(), shared.pending.clone(), config.clone());
        let (armed, ack) = mpsc::sync_channel(1);
        let watcher = Watcher::spawn(
            root.clone(),
            move |event| match event {
                WatchEvent::Ready | WatchEvent::Failed { .. } => {
                    let _ = armed.try_send(());
                }
                event => note_changes(event, &base, &c.excluded, &pending),
            },
            true,
            crate::watch_policy::Failure::INDEX,
        );
        let Ok(watcher) = watcher else { continue };
        while let Err(mpsc::RecvTimeoutError::Timeout) = ack.recv_timeout(Duration::from_millis(40))
        {
            if shared.stop.is_cancelled() {
                return Err(Stopped);
            }
        }
        watchers.push(RootWatch {
            root: root.clone(),
            _watcher: watcher,
        });
    }
    Ok(watchers)
}

/// Takes over what the watcher of `root` has seen.
fn note_changes(event: WatchEvent, root: &Path, excluded: &[PathBuf], pending: &Pending) {
    match event {
        WatchEvent::Reload => pending.overflow(),
        WatchEvent::Changes(changes) => {
            use crate::ChangeKind::{RenamedNewName, RenamedOldName};

            // The previous worker round may already have seen C on disk before Windows
            // reports B -> C. Keep the original reports too: B can have a new owner.
            let mut folders = HashSet::new();
            let mut renames = HashMap::new();
            let mut previous = None;
            for change in changes {
                let old = previous.take();
                let path = root.join(change.name);
                if skipped(&path, excluded) {
                    continue;
                }
                if let Some(parent) = path.parent() {
                    folders.insert(key(parent));
                }
                if change.kind == RenamedOldName {
                    previous = Some(key(&path));
                } else if let (RenamedNewName, Some(old)) = (change.kind, old) {
                    renames.insert(old, key(&path));
                }
            }
            if renames.is_empty() {
                pending.dirty(folders);
            } else {
                let mut state = pending.state.lock().unwrap();
                pending.dirty_locked(&mut state, folders);
                // Hints are optional. A burst of file renames in one folder must not
                // turn into an overflow and force a full scan.
                if !state.dirty.is_empty() {
                    let room = MAX_PENDING_DIRTY - state.renames.len();
                    state.renames.extend(renames.into_iter().take(room));
                }
            }
        }
        WatchEvent::Ready | WatchEvent::Failed { .. } => {}
    }
}

fn read_header(
    file: &Path,
    shared: &Shared,
    report: &impl Fn(IndexEvent),
) -> Step<Option<HeaderMeta>> {
    let start = Instant::now();
    let (status, header, bytes) = {
        let _io = shared.disk_io.lock().unwrap_or_else(|e| e.into_inner());
        if shared.stop.is_cancelled() {
            return Err(Stopped);
        }
        disk::peek_header(file)
    };
    let stats = header.as_ref().and_then(|header| header.stats);
    report(IndexEvent::Load {
        ms: ms(start),
        status,
        entries: stats.map_or(0, |stats| stats.entries),
        dirs: stats.map_or(0, |stats| stats.dirs),
        distinct: stats.map_or(0, |stats| stats.distinct),
        bytes,
    });
    Ok(header)
}

/// Returns its row.
fn add_root(
    index: &mut IndexSnapshot,
    intern: &mut StringInterner,
    root: &Path,
    updates: IndexUpdates,
) -> u32 {
    let volume = root.ancestors().last().unwrap_or(root).to_owned();
    // Only a watched index asks the journal later what has changed.
    let cursor = (updates == IndexUpdates::Watched)
        .then(|| journal::cursor(&volume))
        .flatten();
    let (journal, _, next) = cursor.unwrap_or_default();
    let entry = index.push_with(intern, ROOT, "", DIR, 0, 0);
    let id = (updates != IndexUpdates::Network)
        .then(|| journal::file_id(root))
        .flatten();
    if let Some(id) = id {
        index.push_id_unsorted(id, entry);
    }
    index.roots.push(Root {
        path: root.to_owned(),
        entry,
        volume,
        serial: id.map_or(0, |id| id.volume),
        journal,
        next,
    });
    entry
}

/// The drives with moving parts. They are only read while nobody uses the computer.
struct SlowDrives(HashSet<PathBuf>);

impl SlowDrives {
    fn of(roots: &[PathBuf]) -> Self {
        let drives = roots.iter().filter_map(|root| root.ancestors().last());
        let slow = drives.filter(|drive| journal::seek_penalty(drive));
        Self(slow.map(key).collect())
    }

    fn have(&self, path: &Path) -> bool {
        let drive = path.ancestors().last();
        drive.is_some_and(|drive| self.0.contains(&key(drive)))
    }

    fn are_there(&self) -> bool {
        !self.0.is_empty()
    }
}

#[cfg(test)]
mod tests;
