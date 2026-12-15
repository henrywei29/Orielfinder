use super::{
    launch::{Connection, STARTUP},
    Callback, Event, State, Timings,
};
use crate::pdf::snapshot::{cache_root, SnapshotError, Staging};
use oriel_core::identity;
use oriel_preview::{
    office::{
        check_package, timed_out,
        wire::{Frame, Message, SnapshotDigest},
        Cache, Failure, Format, Key, Package, Phase, Progress, Stage,
    },
    pdf::MAX_PDF_BYTES,
};
use std::{
    collections::{HashMap, VecDeque},
    ffi::c_void,
    fs::{self, File},
    io::{self, Read, Seek, Write},
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc, Arc, Mutex, OnceLock, RwLock,
    },
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::NTSTATUS, Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT};

const RPC_POLL: Duration = Duration::from_millis(2);
const EXPORT_POLL: Duration = Duration::from_millis(100);
type StateReply = Box<dyn FnOnce(Option<State>) + Send>;

pub(super) enum Command {
    Request {
        source: Result<(Key, PathBuf), Failure>,
        format: Format,
        cancelled: Arc<AtomicBool>,
        callback: Callback,
    },
    State(StateReply),
    Idle(u32),
    Progress(u64, Stage),
    Prepared(u64, Box<Result<Prepared, Failure>>),
    Release {
        key: Key,
        job: u64,
    },
    Shutdown,
}

struct Subscriber {
    cancel: Arc<AtomicBool>,
    callback: Callback,
}

struct Task {
    id: u64,
    key: Key,
    source: PathBuf,
    format: Format,
    progress: Progress,
    recipients: Vec<Subscriber>,
    cancel_prep: Arc<AtomicBool>,
    startup_failed: bool,
}

pub(super) struct Prepared {
    staging: Arc<StagedPdf>,
    copy: Duration,
    check: Duration,
    verified_digest: Option<SnapshotDigest>,
}

struct Preparation {
    id: u64,
    source: PathBuf,
    format: Format,
    cancelled: Arc<AtomicBool>,
    cleanup: mpsc::Sender<PrepareCommand>,
}

enum PrepareCommand {
    Copy(Preparation),
    Discard(Arc<StagedFolder>),
}

struct Cached {
    job: u64,
    staging: Arc<StagedPdf>,
    timings: Timings,
}

struct Active {
    id: u64,
    prepared: Prepared,
    sent: Instant,
    accepted: Option<Instant>,
    exporting: Option<Instant>,
}

struct Worker {
    host: Option<Connection>,
    paths: Arc<Paths>,
    stop: Arc<AtomicBool>,
    delay: Arc<AtomicU32>,
    prepare: mpsc::Sender<PrepareCommand>,
    finished: Arc<FinishedFolders>,
    send: mpsc::Sender<Command>,
    cache: Cache<Cached>,
    tasks: HashMap<u64, Task>,
    by_key: HashMap<Key, u64>,
    ready: VecDeque<(u64, Prepared)>,
    active: Option<Active>,
    state: Vec<StateReply>,
    queried: Option<Instant>,
    idle: Option<u32>,
    idle_dirty: bool,
    serial: u64,
}

type Paths = OnceLock<(PathBuf, PathBuf)>;

fn host_exe(dir: &Path) -> PathBuf {
    let packaged = dir.join(identity::CURRENT.officehost_exe_name);
    if packaged.is_file() {
        return packaged;
    }
    let cargo = dir.join(identity::CARGO_OFFICEHOST);
    if cargo.is_file() {
        return cargo;
    }
    // Preserve the original launch error when neither file is installed.
    packaged
}

fn paths(paths: &Paths) -> io::Result<&(PathBuf, PathBuf)> {
    if let Some(paths) = paths.get() {
        return Ok(paths);
    }
    let root = cache_root()?;
    let current = std::env::current_exe()?;
    let exe = host_exe(current.parent().ok_or_else(super::unavailable)?);
    let _ = paths.set((exe, root));
    paths.get().ok_or_else(super::unavailable)
}

pub(super) fn spawn(
    supplied: Option<(PathBuf, PathBuf)>,
    send: mpsc::Sender<Command>,
    receive: mpsc::Receiver<Command>,
    stop: Arc<AtomicBool>,
    delay: Arc<AtomicU32>,
    finished: Arc<FinishedFolders>,
) -> io::Result<()> {
    let paths = Arc::new(OnceLock::new());
    if let Some(supplied) = supplied {
        let _ = paths.set(supplied);
    }
    let prepare_paths = paths.clone();
    let updates = send.clone();
    let (prepare, incoming) = mpsc::channel::<PrepareCommand>();
    std::thread::Builder::new()
        .name("office-snapshot".into())
        .spawn(move || {
            while let Ok(command) = incoming.recv() {
                let job = match command {
                    PrepareCommand::Copy(job) => job,
                    PrepareCommand::Discard(staging) => {
                        staging.discard();
                        continue;
                    }
                };
                let result = prepare_job(&prepare_paths, &job, |stage| {
                    let _ = updates.send(Command::Progress(job.id, stage));
                });
                if updates
                    .send(Command::Prepared(job.id, Box::new(result)))
                    .is_err()
                {
                    break;
                }
            }
        })?;
    std::thread::Builder::new()
        .name("office-client".into())
        .spawn(move || {
            Worker {
                host: None,
                paths,
                stop,
                delay,
                prepare,
                finished,
                send,
                cache: Cache::default(),
                tasks: HashMap::new(),
                by_key: HashMap::new(),
                ready: VecDeque::new(),
                active: None,
                state: Vec::new(),
                queried: None,
                idle: None,
                idle_dirty: false,
                serial: 0,
            }
            .run(receive);
        })?;
    Ok(())
}

fn prepare_job(
    paths_config: &Paths,
    job: &Preparation,
    mut progress: impl FnMut(Stage),
) -> Result<Prepared, Failure> {
    let (_, root) = paths(paths_config).map_err(|_| Failure::Access)?;
    let cancelled = || job.cancelled.load(Ordering::Acquire);
    if cancelled() {
        return Err(Failure::Access);
    }
    let start = Instant::now();
    let (staging, mut copy) =
        Staging::copy_office(root, &job.source, job.format, cancelled, |copied, total| {
            progress(Stage::Copying(copied, total))
        })
        .map_err(|e| match e {
            SnapshotError::TooLarge => Failure::TooLarge,
            SnapshotError::Empty => Failure::Access,
            SnapshotError::Io(_) => Failure::Access,
        })?;
    let copy_time = start.elapsed();
    progress(Stage::Checking);
    let start = Instant::now();
    let verified_digest = if job.format.modern() && !cancelled() {
        let mut input = Vec::new();
        copy.rewind().map_err(|_| Failure::Access)?;
        copy.read_to_end(&mut input).map_err(|_| Failure::Access)?;
        match check_package(&input) {
            Package::Clean => snapshot_digest(&input),
            Package::Rewritten(bytes) => {
                if bytes.len() > MAX_PDF_BYTES as usize {
                    return Err(Failure::TooLarge);
                }
                copy.rewind()
                    .and_then(|()| copy.write_all(&bytes))
                    .and_then(|()| copy.set_len(bytes.len() as u64))
                    .map_err(|_| Failure::Access)?;
                snapshot_digest(&bytes)
            }
            Package::Protected => return Err(Failure::Convert),
            Package::Unsafe => return Err(Failure::Unsafe),
        }
    } else {
        None
    };
    Ok(Prepared {
        staging: Arc::new(StagedPdf {
            folder: Arc::new(StagedFolder::new(staging)),
            cleanup: job.cleanup.clone(),
            invalid: AtomicBool::new(false),
        }),
        copy: copy_time,
        check: start.elapsed(),
        verified_digest,
    })
}

// The rest of oriel-shell does not need the generated Cryptography module.
#[link(name = "bcrypt")]
extern "system" {
    fn BCryptHash(
        algorithm: *mut c_void,
        secret: *const u8,
        secret_len: u32,
        input: *const u8,
        input_len: u32,
        output: *mut u8,
        output_len: u32,
    ) -> NTSTATUS;
}

fn snapshot_digest(bytes: &[u8]) -> Option<SnapshotDigest> {
    const BCRYPT_SHA256_ALG_HANDLE: *mut c_void = 0x41_usize as *mut c_void;
    let mut digest = [0; 32];
    // SAFETY: CNG owns the SHA-256 pseudo-handle. The byte slices are live
    // for the entire call and their lengths fit in u32 (snapshot size cap).
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            std::ptr::null(),
            0,
            bytes.as_ptr(),
            bytes.len() as u32,
            digest.as_mut_ptr(),
            digest.len() as u32,
        )
    };
    (status.0 >= 0).then_some(digest)
}

pub(super) fn resolve_source(source: PathBuf) -> Result<(Key, PathBuf), Failure> {
    let source = std::path::absolute(source).map_err(|_| Failure::Access)?;
    Ok((key(&source)?, source))
}

fn key(source: &Path) -> Result<Key, Failure> {
    let meta = fs::symlink_metadata(source).map_err(|_| Failure::Access)?;
    if !meta.is_file()
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || oriel_preview::cloud_only(meta.file_attributes())
    {
        return Err(Failure::Access);
    }
    if meta.len() > u64::from(MAX_PDF_BYTES) {
        return Err(Failure::TooLarge);
    }
    Ok(Key::new(
        source.to_str().ok_or(Failure::Access)?.into(),
        meta.len(),
        meta.last_write_time(),
    ))
}

/// A shared lease on one converted PDF. Read it from a preview worker.
pub struct PreviewPdf {
    staging: Arc<StagedPdf>,
    key: Key,
    job: u64,
    send: mpsc::Sender<Command>,
}

impl PreviewPdf {
    pub fn read(&self) -> io::Result<Vec<u8>> {
        self.staging.read()
    }
}

impl Drop for PreviewPdf {
    fn drop(&mut self) {
        let _ = self.send.send(Command::Release {
            key: self.key.clone(),
            job: self.job,
        });
    }
}

struct StagedPdf {
    folder: Arc<StagedFolder>,
    cleanup: mpsc::Sender<PrepareCommand>,
    invalid: AtomicBool,
}

impl StagedPdf {
    fn directory(&self) -> &Path {
        &self.folder.path
    }

    fn read(&self) -> io::Result<Vec<u8>> {
        let result = self.folder.read(read_pdf);
        if result.is_err() {
            self.invalid.store(true, Ordering::Release);
        }
        result
    }

    fn abandon(&self) {
        // An unconfirmed conversion has never been handed to a reader.
        if let Some(staging) = self.folder.take_staging() {
            staging.abandon();
        }
    }
}

impl Drop for StagedPdf {
    fn drop(&mut self) {
        let _ = self
            .cleanup
            .send(PrepareCommand::Discard(self.folder.clone()));
    }
}

struct StagedFolder {
    path: PathBuf,
    staging: RwLock<Option<Staging>>,
    retiring: AtomicBool,
    retired: AtomicBool,
}

impl StagedFolder {
    fn new(staging: Staging) -> Self {
        Self {
            path: staging.directory().to_owned(),
            staging: RwLock::new(Some(staging)),
            retiring: AtomicBool::new(false),
            retired: AtomicBool::new(false),
        }
    }

    fn read(&self, read: impl FnOnce(File) -> io::Result<Vec<u8>>) -> io::Result<Vec<u8>> {
        let result = (|| {
            // A read already on disk keeps its folder until the file is closed.
            let staging = self.staging.read().unwrap_or_else(|e| e.into_inner());
            if self.retiring.load(Ordering::Acquire) {
                return Err(super::unavailable());
            }
            let staging = staging.as_ref().ok_or_else(super::unavailable)?;
            read(staging.open_converted_pdf()?)
        })();
        if self.retiring.load(Ordering::Acquire) {
            self.discard();
        }
        result
    }

    fn discard(&self) {
        self.retiring.store(true, Ordering::Release);
        // Claim the exact-allowlist cleanup once, with no wait for a disk read.
        // If a read holds the lock, the last reader completes the cleanup.
        if let Some(staging) = self.take_staging() {
            if self.retired.load(Ordering::Acquire) {
                staging.abandon();
            } else {
                drop(staging);
                self.retired.store(true, Ordering::Release);
            }
        }
    }

    fn discard_at_shutdown(&self) {
        self.discard();
        if self.retired.load(Ordering::Acquire) {
            return;
        }
        if let Ok(slot) = self.staging.try_read() {
            if slot
                .as_ref()
                .is_some_and(|staging| staging.unlink_open_converted_pdf().is_ok())
            {
                self.retired.store(true, Ordering::Release);
            }
        }
        // A reader could have closed its handle during the unlink attempt.
        self.discard();
    }

    fn take_staging(&self) -> Option<Staging> {
        self.staging
            .try_write()
            .ok()
            .and_then(|mut slot| slot.take())
    }
}

pub(super) struct FinishedFolders(Mutex<Option<Vec<Arc<StagedFolder>>>>);

impl FinishedFolders {
    pub(super) fn new() -> Self {
        Self(Mutex::new(Some(Vec::new())))
    }

    fn register(&self, folder: &Arc<StagedFolder>) -> bool {
        let mut state = crate::lock(&self.0);
        let Some(folders) = state.as_mut() else {
            return false;
        };
        // Pruning must not compete with real reads or a pending deletion.
        folders.retain(|folder| !folder.retired.load(Ordering::Acquire));
        // Keep the folder registered through eviction and queued cleanup.
        folders.push(folder.clone());
        true
    }

    pub(super) fn discard_all(&self) {
        // Close registration and transfer the list before doing any disk I/O.
        let folders = crate::lock(&self.0).take();
        for folder in folders.into_iter().flatten() {
            folder.discard_at_shutdown();
        }
    }
}

fn read_pdf(file: File) -> io::Result<Vec<u8>> {
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || !(6..=u64::from(MAX_PDF_BYTES)).contains(&meta.len())
    {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    let mut bytes = Vec::new();
    file.take(u64::from(MAX_PDF_BYTES) + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_PDF_BYTES as usize || !bytes.starts_with(b"%PDF-") {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    Ok(bytes)
}

impl Worker {
    fn run(mut self, messages: mpsc::Receiver<Command>) {
        while !self.stop.load(Ordering::Acquire) {
            let command = if self.active.is_some() || self.queried.is_some() {
                match messages.recv_timeout(RPC_POLL) {
                    Ok(command) => Some(command),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else if self.ready.is_empty() {
                match messages.recv() {
                    Ok(command) => Some(command),
                    Err(_) => break,
                }
            } else {
                messages.try_recv().ok()
            };
            if let Some(command) = command {
                self.command(command);
            }
            for command in messages.try_iter().take(31) {
                self.command(command);
            }
            self.prune();
            if self.stop.load(Ordering::Acquire) {
                break;
            }
            self.poll_host();
            if self.active.is_none() {
                self.dispatch();
            }
        }
        for task in self.tasks.values() {
            task.cancel_prep.store(true, Ordering::Release);
        }
        drop(self.host.take());
        if let Some(active) = self.active.take() {
            active.prepared.staging.abandon();
        }
        self.respond_state(None);
    }

    fn command(&mut self, command: Command) {
        if self.stop.load(Ordering::Acquire) {
            return;
        }
        match command {
            Command::Request {
                source,
                format,
                cancelled,
                callback,
            } => {
                if !cancelled.load(Ordering::Acquire) {
                    self.request(
                        source,
                        format,
                        Subscriber {
                            cancel: cancelled,
                            callback,
                        },
                    );
                }
            }
            Command::State(reply) => self.state.push(reply),
            Command::Idle(ms) => {
                self.idle = Some(ms);
                self.idle_dirty = true;
            }
            Command::Progress(id, stage) => self.progress(id, stage),
            Command::Prepared(id, result) => match *result {
                Ok(prepared) if self.tasks.contains_key(&id) => {
                    self.progress(id, Stage::Queued);
                    self.ready.push_back((id, prepared));
                }
                Ok(_) => {}
                Err(reason) => self.fail(id, reason),
            },
            Command::Release { key, job } => {
                if self.cache.get(&key).is_some_and(|cached| cached.job == job) {
                    drop(self.cache.trim_after_release(&key));
                }
            }
            Command::Shutdown => {}
        }
    }

    fn request(
        &mut self,
        source: Result<(Key, PathBuf), Failure>,
        format: Format,
        recipient: Subscriber,
    ) {
        let (key, source) = match source {
            Ok(value) => value,
            Err(reason) => {
                (recipient.callback)(Event::Failed(reason));
                return;
            }
        };
        drop(self.cache.invalidate(&key));
        let (phase, created) = self.cache.request(key.clone());
        if phase == Phase::Finished {
            if let Some(cached) = self
                .cache
                .get(&key)
                .filter(|cached| !cached.staging.invalid.load(Ordering::Acquire))
            {
                (recipient.callback)(Event::Progress(Stage::Ready));
                (recipient.callback)(self.ready_event(&key, cached));
                return;
            }
            drop(self.cache.finish(&key, None));
            self.cache.request(key.clone());
        } else if !created {
            if let Some(task) = self.by_key.get(&key).and_then(|id| self.tasks.get_mut(id)) {
                (recipient.callback)(Event::Progress(task.progress.stage));
                task.recipients.push(recipient);
                return;
            }
        }
        self.serial += 1;
        let id = self.serial;
        let cancel_prep = Arc::new(AtomicBool::new(false));
        let progress = Progress::new(id);
        (recipient.callback)(Event::Progress(progress.stage));
        self.by_key.insert(key.clone(), id);
        self.tasks.insert(
            id,
            Task {
                id,
                key,
                source: source.clone(),
                format,
                progress,
                recipients: vec![recipient],
                cancel_prep: cancel_prep.clone(),
                startup_failed: false,
            },
        );
        if self
            .prepare
            .send(PrepareCommand::Copy(Preparation {
                id,
                source,
                format,
                cancelled: cancel_prep,
                cleanup: self.prepare.clone(),
            }))
            .is_err()
        {
            self.fail(id, Failure::Access);
        } else if self.host.is_none() && self.start_host(id).is_err() {
            // Let preparation report any snapshot error first, as when the
            // worker used to start the host only after preparation completed.
            if let Some(task) = self.tasks.get_mut(&id) {
                task.startup_failed = true;
            }
        }
    }

    fn prune(&mut self) {
        let mut remove = Vec::new();
        for task in self.tasks.values_mut() {
            task.recipients.retain(|recipient| {
                if !recipient.cancel.load(Ordering::Acquire) {
                    return true;
                }
                if self.cache.release(&task.key) == Some(Phase::Queued) {
                    remove.push(task.id);
                }
                false
            });
        }
        for id in remove {
            if let Some(task) = self.remove(id) {
                task.cancel_prep.store(true, Ordering::Release);
            }
        }
        self.ready.retain(|(id, _)| self.tasks.contains_key(id));
    }

    fn notify(&self, id: u64, event: impl Fn() -> Event) {
        if let Some(task) = self.tasks.get(&id) {
            for recipient in &task.recipients {
                if !recipient.cancel.load(Ordering::Acquire) {
                    (recipient.callback)(event());
                }
            }
        }
    }

    fn ready_event(&self, key: &Key, cached: &Cached) -> Event {
        Event::Ready {
            pdf: PreviewPdf {
                staging: cached.staging.clone(),
                key: key.clone(),
                job: cached.job,
                send: self.send.clone(),
            },
            timings: cached.timings,
        }
    }

    fn progress(&mut self, id: u64, stage: Stage) {
        if self
            .tasks
            .get_mut(&id)
            .is_some_and(|task| task.progress.apply(id, stage))
        {
            self.notify(id, || Event::Progress(stage));
        }
    }

    fn remove(&mut self, id: u64) -> Option<Task> {
        let task = self.tasks.remove(&id)?;
        self.by_key.remove(&task.key);
        Some(task)
    }

    fn fail(&mut self, id: u64, reason: Failure) {
        self.notify(id, || Event::Failed(reason));
        if let Some(task) = self.remove(id) {
            drop(self.cache.finish(&task.key, None));
        }
    }

    fn start_host(&mut self, id: u64) -> io::Result<()> {
        let started = Instant::now();
        let (exe, root) = paths(&self.paths)?;
        let host = Connection::spawn(exe, root, || self.stop.load(Ordering::Acquire))?;
        let pid = host.pid();
        self.host = Some(host);
        self.notify(id, || Event::Spawned {
            pid,
            elapsed: started.elapsed(),
        });
        self.idle_dirty = self.idle.is_some();
        if let Err(error) = self.apply_idle() {
            self.lost(Failure::HostLost);
            return Err(error);
        }
        Ok(())
    }

    fn apply_idle(&mut self) -> io::Result<()> {
        if let (Some(host), Some(ms)) = (&self.host, self.idle) {
            if self.idle_dirty {
                host.send(0, Message::TestIdle(ms))?;
                self.idle_dirty = false;
            }
        }
        Ok(())
    }

    fn dispatch(&mut self) {
        if self.queried.is_some() {
            return;
        }
        if self.apply_idle().is_err() {
            self.lost(Failure::HostLost);
        }
        if !self.state.is_empty() {
            if let Some(host) = &self.host {
                if host.send(0, Message::State).is_ok() {
                    self.queried = Some(Instant::now());
                    return;
                }
                self.lost(Failure::HostLost);
            } else {
                self.respond_state(None);
            }
        }
        let Some((id, prepared)) = self.ready.pop_front() else {
            return;
        };
        let Some(task) = self.tasks.get(&id) else {
            return;
        };
        if self.host.is_none() && (task.startup_failed || self.start_host(id).is_err()) {
            self.fail(id, Failure::HostLost);
            return;
        }
        self.prune();
        let Some(task) = self.tasks.get(&id) else {
            return;
        };
        if !self.cache.start(&task.key) || self.stop.load(Ordering::Acquire) {
            return;
        }
        let dir = prepared.staging.directory();
        let convert = Message::Convert {
            app: task.format.app(),
            source: dir
                .join(task.format.leaf())
                .as_os_str()
                .encode_wide()
                .collect(),
            output: dir
                .join("preview.pending.pdf")
                .as_os_str()
                .encode_wide()
                .collect(),
            delay_ms: self.delay.swap(0, Ordering::AcqRel),
            verified_digest: prepared.verified_digest,
        };
        self.progress(id, Stage::Converting);
        self.active = Some(Active {
            id,
            prepared,
            sent: Instant::now(),
            accepted: None,
            exporting: None,
        });
        if self
            .host
            .as_ref()
            .is_none_or(|host| host.send(id, convert).is_err())
        {
            self.lost(Failure::HostLost);
        }
    }

    fn poll_host(&mut self) {
        if let Some(host) = &mut self.host {
            if !host.alive() {
                self.lost(Failure::HostLost);
                return;
            }
        } else {
            return;
        }
        if let Some(active) = &self.active {
            if active
                .accepted
                .is_some_and(|start| timed_out(start.elapsed()))
            {
                self.lost(Failure::Timeout);
                return;
            }
            if active.accepted.is_none() && active.sent.elapsed() >= STARTUP {
                self.lost(Failure::HostLost);
                return;
            }
        }
        if self
            .queried
            .is_some_and(|started| started.elapsed() >= STARTUP)
        {
            self.lost(Failure::HostLost);
            return;
        }
        while let Some(host) = &self.host {
            match host.receive() {
                Ok(Some(frame)) => self.frame(frame),
                Ok(None) => break,
                Err(_) => self.lost(Failure::HostLost),
            }
        }
        if let Some(active) = &mut self.active {
            if active
                .exporting
                .is_some_and(|last| last.elapsed() >= EXPORT_POLL)
            {
                active.exporting = Some(Instant::now());
                let id = active.id;
                let bytes = fs::metadata(
                    active
                        .prepared
                        .staging
                        .directory()
                        .join("preview.pending.pdf"),
                )
                .map_or(0, |m| m.len());
                self.progress(id, Stage::Exporting(bytes));
            }
        }
    }

    fn frame(&mut self, frame: Frame) {
        if let Message::Status { pid, owned } = frame.message {
            if frame.job == 0
                && self.queried.is_some()
                && self.host.as_ref().is_some_and(|host| host.pid() == pid)
            {
                self.respond_state(Some(State { pid, owned }));
            } else {
                self.lost(Failure::HostLost);
            }
            return;
        }
        let Some(active) = self.active.as_mut().filter(|active| active.id == frame.job) else {
            self.lost(Failure::HostLost);
            return;
        };
        match frame.message {
            Message::Accepted if active.accepted.is_none() => {
                active.accepted = Some(Instant::now())
            }
            Message::OpeningDocument if active.accepted.is_some() => {
                self.progress(frame.job, Stage::Opening)
            }
            Message::Exporting if active.accepted.is_some() => {
                active.exporting = Some(Instant::now());
                self.progress(frame.job, Stage::Exporting(0));
            }
            Message::Done { warm } if active.exporting.is_some() => self.finish(warm),
            Message::Failed(reason) if active.accepted.is_some() => {
                drop(self.active.take());
                self.fail(frame.job, reason);
            }
            _ => self.lost(Failure::HostLost),
        }
    }

    fn finish(&mut self, warm: bool) {
        let Some(active) = self.active.take() else {
            return;
        };
        if !self.finished.register(&active.prepared.staging.folder) {
            active.prepared.staging.folder.discard();
            return;
        }
        let Some(task) = self.tasks.get(&active.id) else {
            return;
        };
        if !key(&task.source).is_ok_and(|current| current == task.key) {
            self.fail(active.id, Failure::Access);
            return;
        }
        let timings = Timings {
            warm,
            app: task.format.app(),
            copy: active.prepared.copy,
            check: active.prepared.check,
            convert: active.accepted.unwrap_or(active.sent).elapsed(),
        };
        self.progress(active.id, Stage::Ready);
        if let Some(task) = self.remove(active.id) {
            let cached = Cached {
                job: active.id,
                staging: active.prepared.staging,
                timings,
            };
            for recipient in task.recipients {
                if recipient.cancel.load(Ordering::Acquire) {
                    self.cache.release(&task.key);
                } else {
                    (recipient.callback)(self.ready_event(&task.key, &cached));
                }
            }
            drop(self.cache.finish(&task.key, Some(cached)));
        }
    }

    fn lost(&mut self, reason: Failure) {
        drop(self.host.take());
        self.respond_state(None);
        if let Some(active) = self.active.take() {
            active.prepared.staging.abandon();
            self.fail(active.id, reason);
        }
    }

    fn respond_state(&mut self, state: Option<State>) {
        self.queried = None;
        for reply in self.state.drain(..) {
            reply(state.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{office::OfficeHost, pdf::snapshot::sweep_stale_at};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch(test: &str) -> PathBuf {
        let exe = std::env::current_exe().unwrap();
        let target = exe.ancestors().nth(3).unwrap();
        static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = target.join(format!(
            "office-{test}-{}-{nonce}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn office_host_prefers_identity_then_cargo_fallback() {
        let dir = scratch("resolver");
        let cargo = dir.join("OrielFolderDev-OfficeHost.exe");
        let packaged = dir.join(identity::CURRENT.officehost_exe_name);
        fs::write(&cargo, []).unwrap();
        assert_eq!(host_exe(&dir), cargo);
        fs::write(&packaged, []).unwrap();
        assert_eq!(host_exe(&dir), packaged);
        fs::remove_file(cargo).unwrap();
        fs::remove_file(packaged).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    fn staged(root: &Path, source: &Path) -> Staging {
        let (staging, copy) =
            Staging::copy_office(root, source, Format::Docx, || false, |_, _| {}).unwrap();
        drop(copy);
        staging
    }

    #[test]
    fn office_shutdown_deletes_finished_folder_held_by_a_preview_lease() {
        let scratch = scratch("live-lease");
        let source = scratch.join("original.docx");
        let root = scratch.join("preview-cache-v2");
        fs::write(&source, b"fixture").unwrap();
        let folder = Arc::new(StagedFolder::new(staged(&root, &source)));
        fs::write(folder.path.join("preview.pdf"), b"%PDF-fixture").unwrap();
        let client = OfficeHost::start(None).unwrap();
        assert!(client.finished.register(&folder));
        let (cleanup, pending_cleanup) = mpsc::channel();
        let lease = PreviewPdf {
            staging: Arc::new(StagedPdf {
                folder: folder.clone(),
                cleanup,
                invalid: AtomicBool::new(false),
            }),
            key: key(&source).unwrap(),
            job: 1,
            send: client.send.clone(),
        };

        let bytes = lease.read().unwrap();
        client.shutdown();
        assert!(!folder.path.exists());
        assert_eq!(bytes, b"%PDF-fixture");
        drop(lease);
        assert!(matches!(
            pending_cleanup.try_recv(),
            Ok(PrepareCommand::Discard(_))
        ));
        fs::remove_dir(root).unwrap();
        fs::remove_file(source).unwrap();
        fs::remove_dir(scratch).unwrap();
    }

    #[test]
    fn office_shutdown_deletes_finished_folders_before_signaling_the_worker() {
        let scratch = scratch("shutdown-order");
        let source = scratch.join("original.docx");
        let root = scratch.join("preview-cache-v2");
        fs::write(&source, b"fixture").unwrap();
        let folder = Arc::new(StagedFolder::new(staged(&root, &source)));
        fs::write(folder.path.join("preview.pdf"), b"%PDF-fixture").unwrap();
        let client = OfficeHost::start(None).unwrap();
        assert!(client.finished.register(&folder));

        // Hold registration still while shutdown starts. A worker woken too
        // early can dequeue the cache's last folder and be preempted before I/O.
        let registry = crate::lock(&client.finished.0);
        let claimed = std::thread::scope(|scope| {
            let (started, entered) = mpsc::channel();
            let client = &client;
            let shutdown = scope.spawn(move || {
                started.send(()).unwrap();
                client.shutdown();
            });
            entered.recv().unwrap();
            let deadline = Instant::now() + Duration::from_millis(100);
            while !client.stop.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::yield_now();
            }
            let claimed = client
                .stop
                .load(Ordering::Acquire)
                .then(|| folder.take_staging())
                .flatten();
            drop(registry);
            shutdown.join().unwrap();
            claimed
        });
        assert!(
            !folder.path.exists(),
            "shutdown returned before deleting the finished folder"
        );
        drop(claimed);
        fs::remove_dir(root).unwrap();
        fs::remove_file(source).unwrap();
        fs::remove_dir(scratch).unwrap();
    }

    #[test]
    fn office_shutdown_deletes_finished_folders_and_sweep_reclaims_abandoned() {
        let scratch = scratch("shutdown");
        let source = scratch.join("original.docx");
        let root = scratch.join("preview-cache-v2");
        fs::write(&source, b"fixture").unwrap();
        // Keep the cleanup queue unserviced to prove shutdown does the work
        // itself, including cleanup already queued by an evicted result.
        let (cleanup, pending_cleanup) = mpsc::channel();
        let client = OfficeHost::start(None).unwrap();
        let mut leases = Vec::new();
        for _ in 0..4 {
            let staging = staged(&root, &source);
            fs::write(staging.directory().join("preview.pdf"), b"%PDF-fixture").unwrap();
            let folder = Arc::new(StagedFolder::new(staging));
            assert!(client.finished.register(&folder));
            leases.push(StagedPdf {
                folder,
                cleanup: cleanup.clone(),
                invalid: AtomicBool::new(false),
            });
        }
        let bytes = leases[0].read().unwrap();
        drop(leases.pop());
        let active = StagedPdf {
            folder: Arc::new(StagedFolder::new(staged(&root, &source))),
            cleanup,
            invalid: AtomicBool::new(false),
        };
        let active_path = active.directory().to_owned();
        fs::write(active_path.join("preview.pending.pdf"), b"%PDF-fixture").unwrap();
        client.shutdown();
        assert!(!client.finished.register(&active.folder));
        assert_eq!(
            fs::read_dir(&root)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .collect::<Vec<_>>(),
            [active_path]
        );
        assert_eq!(bytes, b"%PDF-fixture");
        assert!(leases[0].read().is_err());
        drop(leases);
        for command in pending_cleanup.try_iter() {
            if let PrepareCommand::Discard(folder) = command {
                folder.discard();
            }
        }
        let next_start = SystemTime::now() + Duration::from_secs(601);
        assert_eq!(sweep_stale_at(&root, next_start).unwrap(), 0);
        active.abandon();
        assert_eq!(sweep_stale_at(&root, next_start).unwrap(), 1);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir(&root).unwrap();
        fs::remove_file(&source).unwrap();
        fs::remove_dir(scratch).unwrap();
    }

    #[test]
    fn office_shutdown_unlinks_finished_folder_while_an_open_reader_can_finish() {
        let scratch = scratch("reader");
        let source = scratch.join("original.docx");
        let root = scratch.join("preview-cache-v2");
        fs::write(&source, b"fixture").unwrap();
        let folder = Arc::new(StagedFolder::new(staged(&root, &source)));
        fs::write(folder.path.join("preview.pdf"), b"%PDF-fixture").unwrap();
        let client = OfficeHost::start(None).unwrap();
        assert!(client.finished.register(&folder));

        let bytes = folder
            .read(|file| {
                client.shutdown();
                assert!(!folder.path.exists());
                read_pdf(file)
            })
            .unwrap();
        assert_eq!(bytes, b"%PDF-fixture");
        assert!(!folder.path.exists());
        fs::remove_dir(&root).unwrap();
        fs::remove_file(&source).unwrap();
        fs::remove_dir(scratch).unwrap();
    }

    #[test]
    fn office_protected_snapshot_fails_during_preparation() {
        let scratch = scratch("protected");
        let source = scratch.join("protected.docx");
        let root = scratch.join("preview-cache-v2");
        fs::write(&source, [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]).unwrap();
        let paths = OnceLock::from((scratch.join("unused.exe"), root.clone()));
        let (cleanup, _pending_cleanup) = mpsc::channel();
        let job = Preparation {
            id: 1,
            source: source.clone(),
            format: Format::Docx,
            cancelled: Arc::new(AtomicBool::new(false)),
            cleanup,
        };
        assert!(matches!(
            prepare_job(&paths, &job, |_| {}),
            Err(Failure::Convert)
        ));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir(&root).unwrap();
        fs::remove_file(&source).unwrap();
        fs::remove_dir(scratch).unwrap();
    }
}
