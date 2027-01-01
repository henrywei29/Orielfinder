//! One sequential organizer per data directory. Monitor owns observation only.
mod engine;
mod journal;
#[cfg(test)]
mod tests;
mod transfer;
mod volume;

use crate::{files, Download, FileId, Monitor, Rules};
use engine::Engine;
use journal::{Book, Place, Record, Task};
use oriel_core::paths::AppPaths;
use oriel_ops::jobs::{Control, ShellOps};
use std::{
    collections::HashMap,
    ffi::OsString,
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Instant,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Waiting,
    Copying,
    Done,
    Offline,
    Failed,
    Paused,
    Cancelled,
    Recycling,
    Recycled,
    Kept,
    Returned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issue {
    Busy,
    Disconnected,
    WrongVolume,
    AmbiguousVolume,
    UnknownVolume,
    Folder,
    SourceChanged,
    NoSpace,
    Copy,
    Unmarked,
    Verification,
    Cleanup,
    Restore,
    Recycle,
    ChangedCopy,
    Journal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Pause,
    Resume,
    Cancel,
    Retry,
    Undo,
}

impl Phase {
    pub fn allows(self, action: Action) -> bool {
        match action {
            Action::Pause => matches!(self, Self::Waiting | Self::Copying | Self::Offline),
            Action::Resume => self == Self::Paused,
            Action::Cancel => matches!(
                self,
                Self::Waiting | Self::Copying | Self::Offline | Self::Paused | Self::Failed
            ),
            Action::Retry => self == Self::Failed,
            Action::Undo => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Destination {
    pub folder: PathBuf,
    pub phase: Phase,
    pub issue: Option<Issue>,
    pub path: Option<PathBuf>,
    pub marked: Option<bool>,
    pub bytes: u64,
    pub sampled: Instant,
}

impl From<&Place> for Destination {
    fn from(p: &Place) -> Self {
        let output = p
            .output
            .as_ref()
            .filter(|_| matches!(p.phase, Phase::Done | Phase::Kept | Phase::Recycling));
        Self {
            folder: p.folder.clone(),
            phase: p.phase,
            issue: p.issue,
            path: output.map(|f| f.path.clone()),
            marked: output.map(|f| f.marked),
            bytes: output.map_or(0, |f| f.size),
            sampled: Instant::now(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub id: FileId,
    pub name: OsString,
    pub original: PathBuf,
    pub size: u64,
    pub targets: Vec<Destination>,
    pub moved: bool,
    pub retained: Option<Issue>,
    pub restore: Option<Destination>,
    pub finished: bool,
}

impl Snapshot {
    pub fn allows(&self, action: Action) -> bool {
        if let Some(back) = &self.restore {
            return action == Action::Retry
                && (back.phase == Phase::Failed
                    || self.targets.iter().any(|p| p.phase == Phase::Failed));
        }
        (action == Action::Retry && self.retained == Some(Issue::Busy))
            || action == Action::Undo
            || self.targets.iter().any(|t| t.phase.allows(action))
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    Offline,
    Completed(Box<Snapshot>),
    NeedsAttention(Box<Snapshot>),
    StorageError,
    HistoryFull,
    NotOrganized(Vec<PathBuf>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceStatus {
    pub watching: bool,
    pub folder_available: bool,
    pub storage_ok: bool,
}

#[derive(Default)]
struct View {
    watching: bool,
    folder_available: bool,
    monitor_failed: bool,
    journal_failed: bool,
    wrong: Vec<PathBuf>,
    tasks: Vec<Snapshot>,
    events: Vec<Event>,
    notified: bool,
}

struct Active {
    id: FileId,
    slot: usize,
    paths: [PathBuf; 2],
    control: Arc<Control>,
}

impl Active {
    fn show_pause(&self, tasks: &mut [Snapshot]) {
        let Some(task) = tasks.iter_mut().find(|task| task.id == self.id) else {
            return;
        };
        let Some(place) = task.targets.get_mut(self.slot).or(task.restore.as_mut()) else {
            return;
        };
        if matches!(place.phase, Phase::Copying | Phase::Paused | Phase::Waiting) {
            place.phase = if self.control.paused() {
                Phase::Paused
            } else {
                Phase::Copying
            };
        }
    }
}

/// The UI supplies its existing per-drive query-remove listener.
pub type ProtectTransfer = fn(&Path, oriel_fs::index::StopReading) -> Option<Box<dyn Send>>;

struct Shared {
    protect: Option<ProtectTransfer>,
    released: std::sync::Condvar,
    ejecting: Mutex<std::collections::BTreeMap<PathBuf, Instant>>,
    view: Mutex<View>,
    active: Mutex<Option<Active>>,
    reserved_paths: Mutex<HashMap<Vec<u16>, usize>>,
    stopping: AtomicBool,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            protect: None,
            released: Default::default(),
            ejecting: Mutex::default(),
            view: Mutex::default(),
            active: Mutex::default(),
            reserved_paths: Mutex::default(),
            stopping: AtomicBool::new(false),
            wake: Box::new(wake),
        }
    }

    fn eject(&self, root: &Path, timeout: std::time::Duration) -> bool {
        let active = self.active.lock().unwrap();
        self.ejecting
            .lock()
            .unwrap()
            .insert(root.to_owned(), Instant::now());
        let affected = |a: &Active| a.paths.iter().any(|p| volume::on_drive(p, root));
        let Some(copy) = active.as_ref().filter(|a| affected(a)) else {
            return true;
        };
        copy.control.cancel();
        self.released
            .wait_timeout_while(active, timeout, |a| a.as_ref().is_some_and(affected))
            .unwrap()
            .0
            .as_ref()
            .is_none_or(|a| !affected(a))
    }

    fn blocked(&self, paths: &[impl AsRef<Path>]) -> bool {
        self.ejecting.lock().unwrap().keys().any(|root| {
            paths
                .iter()
                .any(|path| volume::on_drive(path.as_ref(), root))
        })
    }

    fn reserved(&self, path: &Path) -> bool {
        let paths = self.reserved_paths.lock().unwrap();
        !paths.is_empty() && paths.contains_key(&path_key(path))
    }

    fn update(&self, change: impl FnOnce(&mut View)) {
        let mut view = self.view.lock().unwrap();
        change(&mut view);
        if !view.notified {
            view.notified = true;
            drop(view);
            (self.wake)();
        }
    }
}

enum Command {
    Inbox,
    Incoming,
    Organize(Vec<Download>),
    BuiltIn(Download, Sender<io::Result<()>>),
    Claim(FileId, Sender<io::Result<()>>),
    PathReleased,
    Action(FileId, Option<usize>, Action),
    Volumes,
    Ejecting,
    Reselect(PathBuf),
    Rules(Rules),
    Pause(bool),
    History(u32),
    Stop,
}

pub struct Service {
    shared: Arc<Shared>,
    tx: Sender<Command>,
    worker: Option<JoinHandle<io::Result<()>>>,
}

/// A durable handoff from a download worker. Replaying a lost reply is safe.
#[derive(Clone)]
pub struct Copier {
    tx: Sender<Command>,
    shared: Arc<Shared>,
}

fn path_key(path: &Path) -> Vec<u16> {
    let mut key = oriel_fs::fold_name(
        &path
            .as_os_str()
            .encode_wide()
            .map(|unit| {
                if unit == b'/' as u16 {
                    b'\\' as u16
                } else {
                    unit
                }
            })
            .collect::<Vec<_>>(),
    );
    if key.starts_with(&[92, 92, 63, 92]) {
        key.drain(..4);
    }
    key
}

impl Copier {
    /// Reserve a local path before the external downloader can create the file.
    pub fn register_path(&self, path: &Path) {
        *self
            .shared
            .reserved_paths
            .lock()
            .unwrap()
            .entry(path_key(path))
            .or_default() += 1;
    }

    /// Wake the organizer once the last queue task releases this path.
    pub fn unregister_path(&self, path: &Path) {
        let key = path_key(path);
        let mut paths = self.shared.reserved_paths.lock().unwrap();
        if let Some(count) = paths.get_mut(&key) {
            *count -= 1;
            if *count == 0 {
                paths.remove(&key);
                let _ = self.tx.send(Command::PathReleased);
            }
        }
    }

    pub fn submit(
        &self,
        path: &Path,
        id: FileId,
        size: u64,
        marked: bool,
        rule: &crate::Rule,
    ) -> io::Result<()> {
        let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let file = files::OpenFile::open(path)?;
        if file.id != id || file.stamp.size != size {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // An existing primary anchors the organizer even if the user chose
        // a different folder from the first one in the rule.
        let mut folders = vec![parent.to_owned()];
        folders.extend_from_slice(rule.folders());
        let item = Download {
            path: path.to_owned(),
            id,
            size,
            modified: file.stamp.modified,
            site: rule.host().to_owned(),
            rule: crate::Rule::new(rule.host(), folders, true)
                .map_err(|_| io::ErrorKind::InvalidInput)?,
            marked,
        };
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Command::BuiltIn(item, tx))
            .map_err(|_| stopped())?;
        // A paused copy can hold the organizer. The queue persists and retries
        // the same file ID if this acknowledgement is delayed.
        rx.recv_timeout(std::time::Duration::from_millis(500))
            .map_err(|_| stopped())?
    }

    /// Marks an externally downloaded file as already owned by the download queue
    /// so the folder watcher never treats it as an independent browser download.
    pub fn claim(&self, id: FileId) -> io::Result<()> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Command::Claim(id, tx))
            .map_err(|_| stopped())?;
        rx.recv_timeout(std::time::Duration::from_millis(500))
            .map_err(|_| stopped())?
    }
}

fn stopped() -> io::Error {
    io::Error::other("download service stopped")
}

impl Service {
    pub fn copier(&self) -> Copier {
        Copier {
            tx: self.tx.clone(),
            shared: self.shared.clone(),
        }
    }

    /// Start and shut down off the UI thread. Wake should only post a message.
    pub fn start(
        root: PathBuf,
        paths: AppPaths,
        rules: Rules,
        days: u32,
        shell: Arc<dyn ShellOps>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Self> {
        Self::start_on(
            root,
            paths,
            rules,
            days,
            shell,
            Arc::new(Shared::new(wake)),
            Box::new(volume::Local),
        )
    }

    pub fn history(paths: &AppPaths, days: u32) -> io::Result<Vec<Snapshot>> {
        let mut book = Book::load(paths)?;
        book.prune(days);
        Ok(book.tasks.iter().map(Task::snapshot).collect())
    }

    pub fn start_protected(
        root: PathBuf,
        paths: AppPaths,
        rules: Rules,
        days: u32,
        shell: Arc<dyn ShellOps>,
        wake: impl Fn() + Send + Sync + 'static,
        protect: ProtectTransfer,
    ) -> io::Result<Self> {
        Self::start_with_reservations(root, paths, rules, days, shell, wake, protect, |_| Ok(()))
    }

    /// Restore queue reservations before the monitor can publish its first file.
    #[allow(clippy::too_many_arguments)]
    pub fn start_with_reservations(
        root: PathBuf,
        paths: AppPaths,
        rules: Rules,
        days: u32,
        shell: Arc<dyn ShellOps>,
        wake: impl Fn() + Send + Sync + 'static,
        protect: ProtectTransfer,
        reserve: impl FnOnce(Copier) -> io::Result<()>,
    ) -> io::Result<Self> {
        let mut shared = Shared::new(wake);
        shared.protect = Some(protect);
        Self::start_prepared(
            root,
            paths,
            rules,
            days,
            shell,
            Arc::new(shared),
            Box::new(volume::Local),
            reserve,
        )
    }

    fn start_on(
        root: PathBuf,
        paths: AppPaths,
        rules: Rules,
        days: u32,
        shell: Arc<dyn ShellOps>,
        shared: Arc<Shared>,
        volumes: Box<dyn volume::Volumes>,
    ) -> io::Result<Self> {
        Self::start_prepared(root, paths, rules, days, shell, shared, volumes, |_| Ok(()))
    }

    #[allow(clippy::too_many_arguments)]
    fn start_prepared(
        root: PathBuf,
        paths: AppPaths,
        rules: Rules,
        days: u32,
        shell: Arc<dyn ShellOps>,
        shared: Arc<Shared>,
        volumes: Box<dyn volume::Volumes>,
        reserve: impl FnOnce(Copier) -> io::Result<()>,
    ) -> io::Result<Self> {
        let guard = journal::lock(&paths)?;
        let (tx, rx) = mpsc::channel();
        reserve(Copier {
            tx: tx.clone(),
            shared: shared.clone(),
        })?;
        let notify = tx.clone();
        let status = shared.clone();
        let manual_only = shared.protect.is_some() && rules.entries().is_empty();
        let monitor = Monitor::start_with_wake(
            root,
            paths.clone(),
            rules.clone(),
            !manual_only,
            move || {
                let _ = notify.send(Command::Incoming);
            },
            move |watch| {
                status.update(|v| {
                    v.watching = watch.watching;
                    v.folder_available = watch.folder_available;
                    v.monitor_failed = watch.save_failed;
                });
            },
        )?;
        let mut engine = Engine::new(paths, monitor, shell, shared.clone(), volumes, days)?;
        if manual_only {
            engine.manual = Some(Default::default());
        }
        let worker = thread::Builder::new()
            .name("download-organizer".into())
            .spawn(move || {
                let _guard = guard;
                let result = engine.run(rx, rules);
                if result.is_err() {
                    engine.shared.update(|v| v.events.push(Event::StorageError));
                }
                engine.monitor.shutdown()?;
                result
            })?;
        Ok(Self {
            tx,
            shared,
            worker: Some(worker),
        })
    }

    pub fn wrong_folders(&self) -> Vec<PathBuf> {
        self.shared.view.lock().unwrap().wrong.clone()
    }

    pub fn status(&self) -> ServiceStatus {
        let view = self.shared.view.lock().unwrap();
        ServiceStatus {
            watching: view.watching,
            folder_available: view.folder_available,
            storage_ok: !view.monitor_failed && !view.journal_failed,
        }
    }

    /// Drain both together to rearm the coalesced wake without missing a change.
    pub fn snapshot(&self) -> (Vec<Snapshot>, Vec<Event>) {
        let mut view = self.shared.view.lock().unwrap();
        view.notified = false;
        (view.tasks.clone(), std::mem::take(&mut view.events))
    }

    fn send(&self, command: Command) -> io::Result<()> {
        self.tx.send(command).map_err(|_| stopped())
    }

    /// A None target applies to the whole task. Target indices match the snapshot.
    pub fn control(&self, id: FileId, target: Option<usize>, action: Action) -> io::Result<()> {
        if action == Action::Undo && target.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "undo applies to the task",
            ));
        }
        let active = self.shared.active.lock().unwrap();
        self.send(Command::Action(id, target, action))?;
        if let Some(a) = active
            .as_ref()
            .filter(|a| a.id == id && target.is_none_or(|i| i == a.slot))
        {
            match action {
                Action::Pause => a.control.pause(),
                Action::Resume => a.control.resume(),
                Action::Cancel | Action::Undo => a.control.cancel(),
                Action::Retry => {}
            }
            if matches!(action, Action::Pause | Action::Resume) {
                self.shared.update(|v| a.show_pause(&mut v.tasks));
            }
        }
        Ok(())
    }

    /// Queue checked preview rows. Rejected paths arrive together in NotOrganized.
    pub fn organize(&self, selected: Vec<Download>) -> io::Result<()> {
        self.send(Command::Organize(selected))
    }

    pub fn prepare_eject(&self, root: &Path) -> bool {
        let released = self.shared.eject(root, std::time::Duration::from_secs(2));
        // Also wake an idle worker so it can schedule expiry without a device event.
        let _ = self.send(Command::Ejecting);
        released
    }

    pub fn inbox(&self) -> io::Result<()> {
        self.send(Command::Inbox)
    }

    pub fn volumes_changed(&self) -> io::Result<()> {
        let active = self.shared.active.lock().unwrap();
        if let Some(copy) = active.as_ref().filter(|a| a.control.paused()) {
            copy.control.cancel();
        }
        self.send(Command::Volumes)
    }
    pub fn reselect(&self, folder: PathBuf) -> io::Result<()> {
        self.send(Command::Reselect(folder))
    }
    pub fn set_rules(&self, rules: Rules) -> io::Result<()> {
        self.send(Command::Rules(rules))
    }
    pub fn pause_monitor(&self, paused: bool) -> io::Result<()> {
        self.send(Command::Pause(paused))
    }
    pub fn set_history_days(&self, days: u32) -> io::Result<()> {
        self.send(Command::History(days))
    }

    pub fn shutdown(mut self) -> io::Result<()> {
        self.stop()
    }

    fn stop(&mut self) -> io::Result<()> {
        let Some(worker) = self.worker.take() else {
            return Ok(());
        };
        self.shared.stopping.store(true, Ordering::Release);
        if let Some(active) = self.shared.active.lock().unwrap().as_ref() {
            active.control.cancel();
        }
        let _ = self.send(Command::Stop);
        worker.join().map_err(|_| stopped())?
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
