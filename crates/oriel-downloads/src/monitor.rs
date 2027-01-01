use crate::{
    files::{self, OpenFile, Stamp},
    state::State,
    Download, FileId, Rules,
};
use oriel_core::paths::AppPaths;
use oriel_fs::{ChangeKind, WatchEvent, Watcher};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub const MARK_TIMEOUT: Duration = Duration::from_secs(10);
const STABLE: Duration = Duration::from_millis(500);
const RECHECK: Duration = Duration::from_millis(100);
const RETRY_WATCH: Duration = Duration::from_secs(1);
const INBOX_RETRIES: u8 = 3;

enum Command {
    Inbox,
    Watch(WatchEvent),
    Pause(bool),
    Rules(Rules),
    Ack(FileId, Sender<io::Result<()>>),
    MarkHandled(FileId, Sender<io::Result<()>>),
    Stop,
    Observe(Sender<Status>),
}

fn stopped() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "download monitor stopped")
}

/// Own one monitor per data directory. Start, acknowledge and stop off the UI thread.
pub struct Monitor {
    pub downloads: Receiver<Download>,
    tx: Sender<Command>,
    worker: Option<JoinHandle<io::Result<()>>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct WatchStatus {
    pub watching: bool,
    pub folder_available: bool,
    pub save_failed: bool,
}

impl Monitor {
    pub fn start(root: PathBuf, paths: AppPaths, rules: Rules) -> io::Result<Self> {
        Self::start_with_wake(root, paths, rules, true, || {}, |_| {})
    }

    pub(crate) fn start_with_wake(
        root: PathBuf,
        paths: AppPaths,
        rules: Rules,
        watch: bool,
        wake: impl Fn() + Send + 'static,
        on_status: impl Fn(WatchStatus) + Send + 'static,
    ) -> io::Result<Self> {
        let root = files::resolve_folder(&root).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("download folder: {e:?}"),
            )
        })?;
        let state = State::open(paths, files::directory_id(&root)?)?;
        let (tx, rx) = mpsc::channel();
        let (out, downloads) = mpsc::channel();
        let worker = Worker {
            root,
            rules,
            state,
            out,
            wake: Box::new(wake),
            pending: HashMap::new(),
            sent: HashMap::new(),
            receipts: HashMap::new(),
            paused: false,
            ready: false,
            retry_save: None,
            retry_inbox: None,
            #[cfg(test)]
            timeouts: Default::default(),
        };
        let commands = tx.clone();
        let thread = thread::Builder::new()
            .name("download-monitor".into())
            .spawn(move || worker.run(commands, rx, watch, on_status))?;
        Ok(Self {
            downloads,
            tx,
            worker: Some(thread),
        })
    }

    pub(crate) fn inbox(&self) -> io::Result<()> {
        self.tx.send(Command::Inbox).map_err(|_| stopped())
    }

    pub fn set_paused(&self, paused: bool) -> io::Result<()> {
        self.tx.send(Command::Pause(paused)).map_err(|_| stopped())
    }

    pub fn set_rules(&self, rules: Rules) -> io::Result<()> {
        self.tx.send(Command::Rules(rules)).map_err(|_| stopped())
    }

    /// Only acknowledge after the caller has durably handled the download.
    pub fn acknowledge(&self, id: FileId) -> io::Result<()> {
        let (tx, rx) = mpsc::channel();
        self.tx.send(Command::Ack(id, tx)).map_err(|_| stopped())?;
        rx.recv().map_err(|_| stopped())?
    }

    /// Register an undo before exposing its final name. Wait for success before renaming.
    pub fn mark_handled(&self, id: FileId) -> io::Result<()> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Command::MarkHandled(id, tx))
            .map_err(|_| stopped())?;
        rx.recv().map_err(|_| stopped())?
    }

    pub fn status(&self) -> io::Result<Status> {
        let (tx, rx) = mpsc::channel();
        self.tx.send(Command::Observe(tx)).map_err(|_| stopped())?;
        rx.recv().map_err(|_| stopped())
    }

    pub fn shutdown(mut self) -> io::Result<()> {
        self.stop()
    }

    fn stop(&mut self) -> io::Result<()> {
        let Some(worker) = self.worker.take() else {
            return Ok(());
        };
        let _ = self.tx.send(Command::Stop);
        worker.join().map_err(|_| stopped())?
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

struct Candidate {
    stamp: Option<Stamp>,
    since: Instant,
    waiting_mark: Option<Instant>,
}

impl Candidate {
    fn new() -> Self {
        Self {
            stamp: None,
            since: Instant::now(),
            waiting_mark: None,
        }
    }

    fn stable(&mut self, stamp: Stamp) -> bool {
        if self.stamp != Some(stamp) {
            self.stamp = Some(stamp);
            self.since = Instant::now();
            self.waiting_mark = None;
        }
        self.since.elapsed() >= STABLE
    }
}

struct Worker {
    root: PathBuf,
    rules: Rules,
    state: State,
    out: Sender<Download>,
    wake: Box<dyn Fn() + Send>,
    pending: HashMap<PathBuf, Candidate>,
    sent: HashMap<FileId, u64>,
    receipts: HashMap<FileId, Vec<PathBuf>>,
    paused: bool,
    ready: bool,
    retry_save: Option<Instant>,
    retry_inbox: Option<(Instant, u8)>,
    #[cfg(test)]
    timeouts: std::cell::Cell<usize>,
}

impl Worker {
    fn watch(&self, tx: Sender<Command>) -> io::Result<Watcher> {
        Watcher::start(self.root.clone(), move |event| {
            let _ = tx.send(Command::Watch(event));
        })
    }

    fn run(
        mut self,
        tx: Sender<Command>,
        rx: Receiver<Command>,
        watch: bool,
        on_status: impl Fn(WatchStatus),
    ) -> io::Result<()> {
        let mut last_status = None;
        let mut folder_available = true;
        let mut watcher = None;
        // A history-only session still records restored originals, but never watches.
        let mut reconnect = watch.then(Instant::now);
        let _ = self.save(std::iter::empty());
        if watch {
            self.read_inbox(INBOX_RETRIES);
        }
        let mut check = Instant::now();
        loop {
            let now = Instant::now();
            if reconnect.is_some_and(|at| now >= at) {
                watcher = self.watch(tx.clone()).ok();
                folder_available = self.directory_available();
                reconnect = watcher.is_none().then(|| Instant::now() + RETRY_WATCH);
            }
            if self.retry_save.is_some_and(|at| now >= at)
                && self.save(std::iter::empty()).is_ok()
                && watch
            {
                self.read_inbox(INBOX_RETRIES);
            }
            if let Some((_, remaining)) = self.retry_inbox.filter(|(at, _)| now >= *at) {
                self.read_inbox(remaining);
            }
            // A storage outage must not postpone matching until after a rule change.
            if !self.pending.is_empty() && now >= check {
                self.check_pending();
                check = Instant::now() + RECHECK;
            }
            let status = WatchStatus {
                watching: self.ready && !self.paused,
                folder_available,
                save_failed: self.retry_save.is_some(),
            };
            if last_status != Some(status) {
                on_status(status);
                last_status = Some(status);
            }
            // No periodic timer with an armed watcher and no downloads in progress.
            let pending = (!self.pending.is_empty()).then_some(check);
            let due = [
                reconnect,
                self.retry_save,
                pending,
                self.retry_inbox.map(|r| r.0),
            ]
            .into_iter()
            .flatten()
            .min();
            let command = match due {
                None => rx.recv().map_err(|_| stopped())?,
                Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(command) => command,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(_) => return Err(stopped()),
                },
            };
            let rescan = match command {
                Command::Inbox => {
                    if watch {
                        self.read_inbox(INBOX_RETRIES);
                    }
                    continue;
                }
                Command::Stop => break,
                Command::Pause(paused) => {
                    self.paused = paused;
                    self.pending.clear();
                    if watch && !paused {
                        self.read_inbox(INBOX_RETRIES);
                    }
                    true
                }
                Command::Rules(rules) => {
                    self.rules = rules;
                    true
                }
                Command::Ack(id, reply) => {
                    let result = if self.sent.contains_key(&id) {
                        self.mark_handled(id)
                    } else {
                        Err(io::Error::other("unknown download"))
                    };
                    let _ = reply.send(result);
                    continue;
                }
                Command::MarkHandled(id, reply) => {
                    let _ = reply.send(self.mark_handled(id));
                    continue;
                }
                Command::Watch(WatchEvent::Failed { abandoned, .. }) => {
                    self.ready = false;
                    folder_available = self.directory_available();
                    self.pending.clear();
                    // Watcher retries transient failures and emits Reload on recovery.
                    if abandoned {
                        drop(watcher.take());
                        reconnect = Some(Instant::now() + RETRY_WATCH);
                    }
                    continue;
                }
                Command::Watch(WatchEvent::Ready | WatchEvent::Reload) => {
                    self.ready = true;
                    folder_available = self.directory_available();
                    true
                }
                Command::Watch(WatchEvent::Changes(changes)) => {
                    if !self.ready || self.paused {
                        continue;
                    }
                    for change in changes {
                        let path = self.root.join(change.name);
                        if matches!(
                            change.kind,
                            ChangeKind::Removed | ChangeKind::RenamedOldName
                        ) {
                            self.pending.remove(&path);
                        } else {
                            self.enqueue(path);
                        }
                    }
                    false
                }
                Command::Observe(reply) => {
                    let _ = reply.send(Status {
                        ready: self.ready,
                        save_failed: self.retry_save.is_some(),
                        #[cfg(test)]
                        pending: self.pending.len(),
                        #[cfg(test)]
                        size: self.pending.values().find_map(|c| c.stamp.map(|s| s.size)),
                        #[cfg(test)]
                        waiting_mark: self.pending.values().any(|c| c.waiting_mark.is_some()),
                        #[cfg(test)]
                        inbox_retry: self.retry_inbox.map(|(_, n)| n),
                        #[cfg(test)]
                        timeouts: self.timeouts.get(),
                    });
                    continue;
                }
            };
            // A missing or replaced directory can race a reload. Re-arm first,
            // then scan only when the original directory is accessible again.
            if self.ready && (!folder_available || (!self.paused && self.refresh(rescan).is_err()))
            {
                folder_available = false;
                self.ready = false;
                self.pending.clear();
                drop(watcher.take());
                reconnect = Some(Instant::now() + RETRY_WATCH);
            }
        }
        let stopped = watcher.map_or(Ok(()), Watcher::shutdown);
        if self.retry_save.is_some() {
            self.save(std::iter::empty())?;
        }
        stopped
    }

    fn read_inbox(&mut self, remaining: u8) {
        use crate::browser;
        self.retry_inbox = None;
        if self.paused || self.retry_save.is_some() || self.rules.entries().is_empty() {
            return;
        }
        let retry = remaining
            .checked_sub(1)
            .map(|n| (Instant::now() + Duration::from_secs(3), n));
        if !self.directory_available() {
            self.retry_inbox = retry;
            return;
        }
        let rows = match browser::reports(&self.state.paths) {
            Ok(rows) => rows,
            Err(error) => {
                if !browser::permanent(&error) {
                    self.retry_inbox = retry;
                }
                return;
            }
        };
        let mut deliveries = HashMap::new();
        for name in rows {
            let checked = browser::read(&name).and_then(|value| {
                browser::Report::parse(&value)
                    .ok_or(io::ErrorKind::InvalidData)?
                    .download(&self.root, &self.rules, &name)
            });
            let (item, created) = match checked {
                Ok(pair) if self.state.new_enough(pair.1) => pair,
                Err(error) if !browser::permanent(&error) => {
                    self.retry_inbox = retry;
                    continue;
                }
                _ => {
                    let _ = fs::remove_file(name);
                    continue;
                }
            };
            self.state.reopen_unmatched(item.id);
            if self.state.handled(item.id, created) {
                let _ = fs::remove_file(name);
                continue;
            }
            // Hold the report until the organizer has durably journaled this ID.
            let receipts = self.receipts.entry(item.id).or_default();
            if !receipts.contains(&name) {
                receipts.push(name);
            }
            if !self.sent.contains_key(&item.id) {
                deliveries.insert(item.id, (item, created));
            }
        }
        if !deliveries.is_empty() && self.save(deliveries.keys().copied()).is_ok() {
            self.deliver(deliveries);
        }
    }

    fn mark_handled(&mut self, id: FileId) -> io::Result<()> {
        self.state.mark_handled(id, self.sent.get(&id).copied());
        self.save(std::iter::empty())?;
        self.sent.remove(&id);
        for name in self.receipts.remove(&id).into_iter().flatten() {
            let _ = fs::remove_file(name);
        }
        Ok(())
    }

    fn save(&mut self, deliveries: impl Iterator<Item = FileId>) -> io::Result<()> {
        let result = self.state.save(deliveries);
        self.retry_save = result.is_err().then(|| Instant::now() + RETRY_WATCH);
        result
    }

    fn directory_available(&self) -> bool {
        files::directory_id(&self.root)
            .and_then(|id| self.state.check_directory(id))
            .is_ok()
    }

    fn refresh(&mut self, rescan: bool) -> io::Result<()> {
        self.state
            .check_directory(files::directory_id(&self.root)?)?;
        if rescan {
            for entry in fs::read_dir(&self.root)? {
                self.enqueue(entry?.path());
            }
        }
        Ok(())
    }

    fn enqueue(&mut self, path: PathBuf) {
        if path.parent() == Some(self.root.as_path()) && !files::temporary(&path) {
            self.pending.entry(path).or_insert_with(Candidate::new);
        }
    }

    fn check_pending(&mut self) {
        let mut deliveries = HashMap::new();
        let mut skipped = false;
        let mut pending = std::mem::take(&mut self.pending);
        pending.retain(|path, candidate| match self.inspect(path, candidate) {
            Decision::Retry => true,
            Decision::Ignore => false,
            Decision::Skip(id, created) => {
                self.state.skip_unmatched(id, created);
                skipped = true;
                false
            }
            Decision::Deliver(item, created) => {
                deliveries.insert(item.id, (item, created));
                false
            }
        });
        self.pending = pending;
        if !skipped && deliveries.is_empty() {
            return;
        }
        if self.retry_save.is_some() || self.save(deliveries.keys().copied()).is_err() {
            // Paths, marks and rules may change while the disk is unavailable.
            for (item, _) in deliveries.into_values() {
                self.enqueue(item.path);
            }
            return;
        }
        self.deliver(deliveries);
    }

    fn deliver(&mut self, deliveries: HashMap<FileId, (Download, u64)>) {
        for (item, created) in deliveries.into_values() {
            self.sent.insert(item.id, created);
            let _ = self.out.send(item);
            (self.wake)();
        }
    }

    fn inspect(&self, path: &Path, candidate: &mut Candidate) -> Decision {
        let stamp = match files::inspect(path) {
            Ok(Some(stamp)) if self.state.new_enough(stamp.created) => stamp,
            Err(e)
                if e.kind() != io::ErrorKind::NotFound
                    && candidate.since.elapsed() < MARK_TIMEOUT =>
            {
                return Decision::Retry
            }
            _ => return Decision::Ignore,
        };
        if !candidate.stable(stamp) {
            return Decision::Retry;
        }
        let Ok(file) = OpenFile::open(path) else {
            return if candidate.since.elapsed() < STABLE + MARK_TIMEOUT {
                Decision::Retry
            } else {
                Decision::Ignore
            };
        };
        if file.stamp != stamp {
            candidate.stable(file.stamp);
            return Decision::Retry;
        }
        if self.sent.contains_key(&file.id) || self.state.handled(file.id, stamp.created) {
            return Decision::Ignore;
        }
        let source = crate::source::read_stream(path);
        if matches!(&source, Ok(mark) if mark.built_in) {
            return Decision::Ignore;
        }
        let Some(site) = source.as_ref().ok().and_then(crate::Source::site) else {
            let waiting = candidate.waiting_mark.get_or_insert_with(Instant::now);
            if waiting.elapsed() < MARK_TIMEOUT {
                return Decision::Retry;
            }
            // Skip records this identity before processing another watcher event.
            let mark = source.unwrap_or_else(|_| crate::source::unreadable());
            oriel_core::log::warn(&mark.diagnostic(path));
            #[cfg(test)]
            self.timeouts.set(self.timeouts.get() + 1);
            return Decision::Skip(file.id, stamp.created);
        };
        match file.matched(path, site.to_owned(), &self.rules) {
            Some(item) => Decision::Deliver(item, stamp.created),
            None => Decision::Skip(file.id, stamp.created),
        }
    }
}

enum Decision {
    Retry,
    Ignore,
    Skip(FileId, u64),
    Deliver(Download, u64),
}

pub struct Status {
    pub ready: bool,
    pub save_failed: bool,
    #[cfg(test)]
    pending: usize,
    #[cfg(test)]
    size: Option<u64>,
    #[cfg(test)]
    waiting_mark: bool,
    #[cfg(test)]
    inbox_retry: Option<u8>,
    #[cfg(test)]
    timeouts: usize,
}

#[cfg(test)]
mod tests;
