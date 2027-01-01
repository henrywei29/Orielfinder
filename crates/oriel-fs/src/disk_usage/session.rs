use super::{
    scan::{self, Entry, Volume},
    tree::Tree,
    DirView, NodeId, Progress, ScanState, ViewRequest,
};
use crate::CancellationToken;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc, Condvar, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, Instant},
};

const PERIOD: Duration = Duration::from_millis(250);

#[test]
fn review_explicit_view_bypasses_auto_publish_interval() {
    let root = PathBuf::from(oriel_core::test_root::ROOT).join(r"fixtures\readme-demo");
    let s = DiskUsageScan::start(root.clone(), || {});
    super::tests::wait(|| s.shared.lock().idle.is_some());
    let mut session = s.shared.lock().idle.take().unwrap();
    session.tree = Tree::new(root);
    session.progress.state = ScanState::Scanning;
    session.last = Some(Instant::now());
    s.request_view(ViewRequest {
        generation: 77,
        metric: super::Metric::Allocated,
        ..Default::default()
    });
    session
        .walk(&s.shared, &CancellationToken::default(), vec![NodeId::ROOT])
        .unwrap();
    // walk does not publish the terminal snapshot; this must be an interactive result.
    assert_eq!(s.latest_view().unwrap().request.generation, 77);
}

pub struct DiskUsageScan {
    pub(super) shared: Arc<Shared>,
}

pub(super) struct Shared {
    inbox: Mutex<Inbox>,
    closed: AtomicBool,
    notify: Box<dyn Fn() + Send + Sync>,
    #[cfg(test)]
    pub(super) active: Arc<std::sync::atomic::AtomicUsize>,
}

// The tree is parked here only between requests. It is always moved out
// before use, so no work on it ever takes place under the publication lock.
#[derive(Default)]
struct Inbox {
    idle: Option<Box<Session>>,
    request: Option<ViewRequest>,
    commands: VecDeque<Command>,
    latest: Option<Arc<DirView>>,
    unread: bool,
    progress: Progress,
    cancel: CancellationToken,
}
enum Command {
    Remove(Vec<PathBuf>),
    Refresh(Vec<PathBuf>),
    Path(NodeId, mpsc::Sender<Option<PathBuf>>),
}

struct Session {
    tree: Tree,
    volume: Arc<Volume>,
    request: ViewRequest,
    progress: Progress,
    started: Instant,
    last: Option<Instant>,
    dirty: bool,
}

#[cfg(test)]
struct Active(Arc<std::sync::atomic::AtomicUsize>);
#[cfg(test)]
impl Active {
    fn new(s: &Shared) -> Self {
        s.active.fetch_add(1, Ordering::Release);
        Self(s.active.clone())
    }
}
#[cfg(test)]
impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inbox> {
        self.inbox.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn dispatch(self: &Arc<Self>, submit: impl FnOnce(&mut Inbox)) {
        let idle = {
            let mut inbox = self.lock();
            submit(&mut inbox);
            inbox.idle.take()
        };
        if let Some(mut state) = idle {
            let shared = self.clone();
            let result = thread::Builder::new()
                .name("disk-usage".into())
                .spawn(move || {
                    #[cfg(test)]
                    let _active = Active::new(&shared);
                    crate::lower_worker_priority();
                    if state.progress.state == ScanState::Scanning {
                        state.run(&shared, vec![NodeId::ROOT]);
                    }
                    loop {
                        if shared.closed.load(Ordering::Acquire) {
                            return;
                        }
                        let command = {
                            let mut inbox = shared.lock();
                            if let Some(c) = inbox.commands.pop_front() {
                                Some(c)
                            } else if let Some(request) = inbox.request.take() {
                                state.set_request(request);
                                None
                            } else {
                                inbox.idle = Some(state);
                                return;
                            }
                        };
                        if let Some(c) = command {
                            state.handle(&shared, c);
                        }
                        if state.dirty {
                            state.publish(&shared);
                        }
                    }
                });
            if let Err(e) = result {
                self.lock().progress.state =
                    ScanState::Failed(e.raw_os_error().unwrap_or(8) as u32);
                (self.notify)();
            }
        }
    }
}

impl DiskUsageScan {
    /// Starts with a root list (generation 0, no map). The payload-free callback
    /// should post a wake-up and return promptly.
    pub fn start(root: PathBuf, notify: impl Fn() + Send + Sync + 'static) -> Self {
        let state = Session {
            tree: Tree::new(root),
            volume: Arc::default(),
            request: ViewRequest::default(),
            progress: Progress::default(),
            started: Instant::now(),
            last: None,
            dirty: false,
        };
        let shared = Arc::new(Shared {
            inbox: Mutex::new(Inbox {
                idle: Some(Box::new(state)),
                ..Default::default()
            }),
            closed: AtomicBool::new(false),
            notify: Box::new(notify),
            #[cfg(test)]
            active: Arc::default(),
        });
        shared.dispatch(|_| {});
        Self { shared }
    }
    pub fn cancel(&self) {
        let i = self.shared.lock();
        if i.progress.state == ScanState::Scanning {
            i.cancel.cancel();
        }
    }
    pub fn request_view(&self, request: ViewRequest) {
        self.shared.dispatch(|i| i.request = Some(request));
    }
    pub fn latest_view(&self) -> Option<Arc<DirView>> {
        self.shared.lock().latest.clone()
    }
    /// Returns each publication once, without invalidating latest_view.
    pub fn take_view(&self) -> Option<Arc<DirView>> {
        let mut i = self.shared.lock();
        if !std::mem::take(&mut i.unread) {
            return None;
        }
        i.latest.clone()
    }
    pub fn progress(&self) -> Progress {
        self.shared.lock().progress
    }
    pub fn remove_paths(&self, paths: Vec<PathBuf>) {
        self.command(Command::Remove(paths));
    }
    pub fn refresh_paths(&self, paths: Vec<PathBuf>) {
        self.command(Command::Refresh(paths));
    }
    /// For arbitrary nodes. Use try_recv on UI threads, or DirView::row_path for visible rows.
    pub fn request_path(&self, id: NodeId) -> Receiver<Option<PathBuf>> {
        let (tx, rx) = mpsc::channel();
        self.command(Command::Path(id, tx));
        rx
    }
    fn command(&self, c: Command) {
        self.shared.dispatch(|i| i.commands.push_back(c));
    }
}

impl Drop for DiskUsageScan {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
        let mut i = self.shared.lock();
        i.cancel.cancel();
        // An active coordinator already owns the arena and will release it.
        if let Some(state) = i.idle.take() {
            let view = i.latest.take();
            drop(i);
            let _ = thread::Builder::new()
                .name("disk-usage-release".into())
                .spawn(move || drop((state, view)));
        }
    }
}

impl Session {
    fn set_request(&mut self, request: ViewRequest) {
        if request != self.request {
            self.request = request;
            self.dirty = true;
        }
    }
    fn publish(&mut self, shared: &Shared) {
        if shared.closed.load(Ordering::Acquire) {
            return;
        }
        let view = Arc::new(self.tree.view(self.request));
        self.request = view.request;
        self.progress.summary = self.tree.summary();
        self.progress.tree_bytes = self.tree.bytes();
        if self.progress.state == ScanState::Scanning {
            self.progress.elapsed = self.started.elapsed();
        }
        let old = {
            let mut i = shared.lock();
            i.progress = self.progress;
            i.unread = true;
            i.latest.replace(view)
        };
        drop(old);
        self.dirty = false;
        self.last = Some(Instant::now());
        if !shared.closed.load(Ordering::Acquire) {
            (shared.notify)();
        }
    }
    fn handle(&mut self, shared: &Shared, command: Command) {
        match command {
            Command::Path(id, reply) => {
                let _ = reply.send(self.tree.live(id).then(|| self.tree.path(id)));
            }
            Command::Remove(paths) => {
                for path in paths {
                    if shared.closed.load(Ordering::Acquire) {
                        break;
                    }
                    if let Some(id) = self.tree.find(&path) {
                        if id != NodeId::ROOT && scan::missing(&path) {
                            self.tree.remove(id);
                            self.dirty = true;
                        }
                    }
                }
            }
            Command::Refresh(paths) => self.refresh(shared, paths),
        }
    }
    fn refresh(&mut self, shared: &Shared, paths: Vec<PathBuf>) {
        let cancel = shared.lock().cancel.clone();
        let mut jobs = Vec::new();
        let mut buf = vec![0u64; 8192];
        let mut prepared = false;
        let mut by_parent: HashMap<NodeId, HashSet<Vec<u16>>> = HashMap::new();
        for path in paths {
            let Some(parent) = path.parent().and_then(|p| self.tree.find(p)) else {
                continue;
            };
            if let Some(name) = path.file_name() {
                by_parent
                    .entry(parent)
                    .or_default()
                    .insert(name.encode_wide().collect());
            }
        }
        for (parent, names) in by_parent {
            if cancel.is_cancelled() {
                break;
            }
            if !self.tree.can_scan(parent) {
                continue;
            }
            // One enumeration per parent, even for a multi-selection undo.
            let path = self.tree.path(parent);
            let mut found = Vec::new();
            let result = scan::read(&path, &cancel, &self.volume, &mut buf, |e| {
                if names.contains(&e.name) {
                    found.push(e);
                }
            });
            if result.is_err() || found.is_empty() || cancel.is_cancelled() {
                continue;
            }
            if !prepared {
                self.tree.prepare_refresh();
                prepared = true;
            }
            for entry in found {
                if let Some(old) = self.tree.find(&path.join(OsString::from_wide(&entry.name))) {
                    self.tree.remove(old);
                }
                let id = self.insert(parent, entry);
                if self.tree.can_scan(id) {
                    jobs.push(id);
                }
                self.dirty = true;
            }
        }
        if !jobs.is_empty() {
            self.run(shared, jobs);
        } else if prepared {
            self.tree.compact();
        }
    }
    fn insert(&mut self, parent: NodeId, e: Entry) -> NodeId {
        self.tree
            .add(parent, &e.name, e.flags, e.size, e.allocated, e.key)
    }
    fn run(&mut self, shared: &Shared, roots: Vec<NodeId>) {
        let cancel = shared.lock().cancel.clone();
        let previous = self.progress.state;
        self.progress.state = ScanState::Scanning;
        let result = self.walk(shared, &cancel, roots);
        if shared.closed.load(Ordering::Acquire) {
            return;
        }
        self.progress.state = match result {
            _ if cancel.is_cancelled() => ScanState::Cancelled,
            Err(code) => ScanState::Failed(code),
            Ok(()) if previous == ScanState::Cancelled => ScanState::Cancelled,
            Ok(()) => ScanState::Done,
        };
        self.tree.compact();
        self.progress.elapsed = self.started.elapsed();
        self.publish(shared);
        shared.lock().cancel = CancellationToken::default();
    }
    fn walk(
        &mut self,
        shared: &Shared,
        cancel: &CancellationToken,
        roots: Vec<NodeId>,
    ) -> Result<(), u32> {
        let (tx, rx) = mpsc::sync_channel(16);
        let queue = Arc::new(Queue::default());
        let _stop = Stop(queue.clone());
        let count = (thread::available_parallelism().map_or(4, usize::from) / 2).clamp(2, 8);
        for i in 0..count {
            let (q, tx, token, volume) = (
                queue.clone(),
                tx.clone(),
                cancel.clone(),
                self.volume.clone(),
            );
            #[cfg(test)]
            let active = Active::new(shared);
            thread::Builder::new()
                .name(format!("disk-scan-{i}"))
                .spawn(move || {
                    #[cfg(test)]
                    let _active = active;
                    worker(q, tx, token, volume);
                })
                .map_err(|e| e.raw_os_error().unwrap_or(8) as u32)?;
        }
        drop(tx);
        let mut pending = 0usize;
        for id in roots {
            if self.tree.can_scan(id) {
                queue.push(id, self.tree.path(id));
                pending += 1;
            }
        }
        while pending != 0 && !cancel.is_cancelled() {
            let mut interactive = false;
            let command = {
                let mut inbox = shared.lock();
                if let Some(request) = inbox.request.take() {
                    interactive = request != self.request;
                    self.set_request(request);
                }
                // Restores are serialized after the active walk to avoid
                // inserting a name twice while its parent is still arriving.
                if matches!(inbox.commands.front(), Some(Command::Refresh(_))) {
                    None
                } else {
                    inbox.commands.pop_front()
                }
            };
            if let Some(c) = command {
                self.handle(shared, c);
            }
            if self.dirty && (interactive || self.last.is_none_or(|last| last.elapsed() >= PERIOD))
            {
                self.publish(shared);
            }
            match rx.recv_timeout(Duration::from_millis(10)) {
                Ok(Event::Batch(parent, batch)) if self.tree.live(parent) => {
                    for entry in batch {
                        let id = self.insert(parent, entry);
                        if self.tree.can_scan(id) {
                            queue.push(id, self.tree.path(id));
                            pending += 1;
                        }
                    }
                    self.dirty = true;
                }
                Ok(Event::Batch(..)) => {}
                Ok(Event::End(id, result)) => {
                    pending -= 1;
                    if self.tree.live(id) {
                        self.tree.finish(id, result.is_err());
                        if id == NodeId::ROOT {
                            result?;
                        }
                        self.dirty = true;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(31),
            }
        }
        Ok(())
    }
}

enum Event {
    Batch(NodeId, Vec<Entry>),
    End(NodeId, Result<(), u32>),
}
#[derive(Default)]
struct Queue {
    jobs: Mutex<VecDeque<(NodeId, PathBuf)>>,
    ready: Condvar,
    stopped: AtomicBool,
}
impl Queue {
    fn push(&self, id: NodeId, path: PathBuf) {
        self.jobs.lock().unwrap().push_back((id, path));
        self.ready.notify_one();
    }
    fn pop(&self) -> Option<(NodeId, PathBuf)> {
        let mut jobs = self.jobs.lock().unwrap();
        while !self.stopped.load(Ordering::Acquire) {
            if let Some(job) = jobs.pop_front() {
                return Some(job);
            }
            jobs = self.ready.wait(jobs).unwrap();
        }
        None
    }
}
struct Stop(Arc<Queue>);
impl Drop for Stop {
    fn drop(&mut self) {
        let _guard = self.0.jobs.lock().unwrap();
        self.0.stopped.store(true, Ordering::Release);
        self.0.ready.notify_all();
    }
}

fn worker(
    queue: Arc<Queue>,
    tx: SyncSender<Event>,
    cancel: CancellationToken,
    volume: Arc<Volume>,
) {
    crate::lower_worker_priority();
    let mut buf = vec![0u64; 8192];
    while let Some((id, path)) = queue.pop() {
        if cancel.is_cancelled() {
            break;
        }
        let mut batch = Vec::new();
        let result = scan::read(&path, &cancel, &volume, &mut buf, |entry| {
            batch.push(entry);
            if batch.len() == 256
                && tx
                    .send(Event::Batch(id, std::mem::take(&mut batch)))
                    .is_err()
            {
                cancel.cancel();
            }
        });
        if cancel.is_cancelled()
            || (!batch.is_empty() && tx.send(Event::Batch(id, batch)).is_err())
            || tx.send(Event::End(id, result)).is_err()
        {
            break;
        }
    }
}

#[cfg(test)]
#[test]
fn confirm_removal_and_reattach_from_read_only_fixture() {
    use super::{tests::wait, tree::Flags};
    use oriel_core::test_root::ROOT;
    let root = PathBuf::from(ROOT).join(r"fixtures\readme-demo");
    let parent = root.join("en");
    let restored = parent.join("Code");
    let gone = parent.join("missing-imp017");
    let s = DiskUsageScan::start(root, || {});
    wait(|| s.shared.lock().idle.is_some());
    let before = s.progress().summary;
    assert_eq!(s.progress().state, ScanState::Done);
    let (dir, original, phantom) = {
        let mut i = s.shared.lock();
        let t = &mut i.idle.as_mut().unwrap().tree;
        let id = t.find(&parent).unwrap();
        let original = t
            .view(ViewRequest {
                directory: id,
                ..Default::default()
            })
            .summary;
        // Simulate the state just before the Shell's delete completion arrives.
        let phantom = t.add(
            id,
            &"missing-imp017".encode_utf16().collect::<Vec<_>>(),
            Flags::default(),
            17,
            4096,
            [0; 16],
        );
        (id, original, phantom)
    };
    s.remove_paths(vec![gone, restored.clone()]);
    assert_eq!(
        s.request_path(phantom)
            .recv_timeout(Duration::from_secs(5))
            .unwrap(),
        None
    );
    assert_eq!(s.progress().summary, before);
    wait(|| s.shared.lock().idle.is_some());
    let old = {
        let mut i = s.shared.lock();
        let state = i.idle.as_mut().unwrap();
        let old = state.tree.find(&restored).unwrap();
        state.tree.remove(old);
        assert!(state.tree.summary().files < before.files);
        old
    };
    s.refresh_paths(vec![restored]);
    s.request_view(ViewRequest {
        directory: dir,
        generation: 3,
        ..Default::default()
    });
    wait(|| s.shared.lock().idle.is_some());
    let v = s.latest_view().unwrap();
    assert_eq!(v.request.generation, 3);
    assert_eq!(v.summary, original);
    assert_eq!(s.progress().summary, before);
    assert!(v.rows.iter().any(|r| r.name == "Code" && r.id != old));
}
