//! Process-wide PDF preview service. Round 2 reserves WM_APP + 66 for delivery
//! to the owner's HWND. Callbacks run on the IO worker and should enqueue the
//! event and post the wake message promptly. The UI still checks generation
//! before applying results already posted before cancellation.
mod export;
pub(crate) mod launch;
mod section;
pub mod snapshot;
mod worker;

use crate::{lock, thumbs::pipe::OwnedHandle};
pub use export::{Export, PendingExport};
pub use oriel_preview::pdf::{ErrorCode, Rotation, TextChar};
use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc, Arc, Mutex, OnceLock, Weak,
    },
    time::Instant,
};

static SERVICE: OnceLock<io::Result<PdfHost>> = OnceLock::new();
static EXITING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Owner {
    pub window: isize,
    pub pane: u64,
    pub generation: u64,
}

pub enum Source {
    /// Prepared on the caller's preview worker, before entering the host queue.
    Snapshot(snapshot::Snapshot),
    Bytes(Vec<u8>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket(pub u64);

#[derive(Debug)]
pub enum PdfError {
    Document(ErrorCode),
    Source(io::Error),
    InvalidPage,
    InvalidSize,
    HostLost,
    HostUnavailable,
}

#[derive(Debug)]
pub enum Output {
    Opened {
        pages: Vec<[f32; 2]>,
    },
    Rendered {
        page: u32,
        rotation: Rotation,
        bitmap: crate::IconBitmap,
    },
    Text {
        page: u32,
        chars: Vec<TextChar>,
    },
}

#[derive(Debug)]
pub struct Event {
    pub owner: Owner,
    pub doc_id: u64,
    /// Host lifecycle notifications have no request ticket.
    pub ticket: Option<Ticket>,
    pub at: Instant,
    pub result: Result<Output, PdfError>,
}

type Callback = Arc<dyn Fn(Event) + Send + Sync>;

struct DocumentKey {
    id: u64,
    owner: Owner,
    owner_cancelled: Arc<AtomicBool>,
    closed: AtomicBool,
    callback: Callback,
}

impl DocumentKey {
    fn cancelled(&self) -> bool {
        self.closed.load(Ordering::Acquire) || self.owner_cancelled.load(Ordering::Acquire)
    }
}

pub struct DocHandle {
    key: Arc<DocumentKey>,
    queue: Queue,
}

impl DocHandle {
    pub fn id(&self) -> u64 {
        self.key.id
    }
    pub fn owner(&self) -> Owner {
        self.key.owner
    }
    pub fn open_ticket(&self) -> Ticket {
        Ticket(self.key.id)
    }
}

impl Drop for DocHandle {
    fn drop(&mut self) {
        self.key.closed.store(true, Ordering::Release);
        let _ = self.queue.send(Command::Close(self.key.id));
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counters {
    pub spawns: u64,
    pub deaths: u64,
    pub last_ready_ms: u64,
    pub last_spawn_ms: u64,
    pub integrity_rid: u32,
    pub integrity_fallback: bool,
}

struct Control {
    quit: Arc<OwnedHandle>,
    ready: OwnedHandle,
    job: Mutex<Option<OwnedHandle>>,
    stopped: AtomicBool,
    test_killed: AtomicBool,
    pid: AtomicU32,
    spawns: AtomicU64,
    deaths: AtomicU64,
    last_ready_ms: AtomicU64,
    last_spawn_ms: AtomicU64,
    integrity_rid: AtomicU32,
    integrity_fallback: AtomicBool,
}

#[derive(Clone)]
struct Queue {
    tx: mpsc::Sender<Command>,
    control: Arc<Control>,
}

impl Queue {
    fn send(&self, command: Command) -> Result<(), PdfError> {
        if self.control.stopped.load(Ordering::Acquire) {
            return Err(PdfError::HostUnavailable);
        }
        self.tx
            .send(command)
            .map_err(|_| PdfError::HostUnavailable)?;
        launch::signal(&self.control.ready);
        Ok(())
    }
}

enum Operation {
    Reopen,
    Render {
        page: u32,
        bound: [u32; 2],
        rotation: Rotation,
        cancel: Option<Arc<AtomicBool>>,
    },
    Text {
        page: u32,
    },
    #[cfg(debug_assertions)]
    Hang,
}

enum Command {
    Prespawn,
    Open(Arc<DocumentKey>, Source),
    Request(Arc<DocumentKey>, Ticket, Operation),
    Close(u64),
    Cancel,
    Export(Box<export::ExportJob>),
    #[cfg(debug_assertions)]
    Crash,
}

pub struct PdfHost {
    queue: Queue,
    prewarm_requested: AtomicBool,
    next: AtomicU64,
    owners: Mutex<HashMap<Owner, Weak<AtomicBool>>>,
}

impl PdfHost {
    pub fn global() -> io::Result<&'static Self> {
        if EXITING.load(Ordering::Acquire) {
            return Err(io::Error::other("PDF service exiting"));
        }
        let service = SERVICE
            .get_or_init(|| Self::start(None, false))
            .as_ref()
            .map_err(|e| io::Error::new(e.kind(), e.to_string()))?;
        if EXITING.load(Ordering::Acquire) {
            service.shutdown();
            return Err(io::Error::other("PDF service exiting"));
        }
        Ok(service)
    }

    pub fn shutdown_global() {
        EXITING.store(true, Ordering::Release);
        if let Some(Ok(service)) = SERVICE.get() {
            service.shutdown();
        }
    }

    pub fn existing() -> Option<&'static Self> {
        SERVICE.get().and_then(|service| service.as_ref().ok())
    }

    fn start(exe: Option<PathBuf>, allow_test: bool) -> io::Result<Self> {
        let control = Arc::new(Control {
            quit: Arc::new(launch::event(true)?),
            ready: launch::event(false)?,
            job: Mutex::new(None),
            stopped: AtomicBool::new(false),
            test_killed: AtomicBool::new(false),
            pid: AtomicU32::new(0),
            spawns: AtomicU64::new(0),
            deaths: AtomicU64::new(0),
            last_ready_ms: AtomicU64::new(0),
            last_spawn_ms: AtomicU64::new(0),
            integrity_rid: AtomicU32::new(0),
            integrity_fallback: AtomicBool::new(false),
        });
        let (tx, rx) = mpsc::channel();
        let worker_control = Arc::clone(&control);
        std::thread::Builder::new()
            .name("oriel-pdf-io".into())
            .spawn(move || worker::run(worker_control, rx, exe, allow_test))?;
        Ok(Self {
            queue: Queue { tx, control },
            prewarm_requested: AtomicBool::new(false),
            next: AtomicU64::new(1),
            owners: Mutex::default(),
        })
    }

    #[cfg(debug_assertions)]
    #[doc(hidden)]
    pub fn for_test(exe: PathBuf, allow_test: bool) -> io::Result<Self> {
        Self::start(Some(exe), allow_test)
    }

    #[cfg(debug_assertions)]
    #[doc(hidden)]
    pub fn crash_for_test(&self) -> Result<(), PdfError> {
        self.queue.send(Command::Crash)
    }

    #[cfg(debug_assertions)]
    #[doc(hidden)]
    pub fn hang_for_test(&self, doc: &DocHandle) -> Result<Ticket, PdfError> {
        self.request(doc, Operation::Hang)
    }

    /// The Dev hook may interrupt a running exchange, including in an optimized build.
    #[doc(hidden)]
    pub fn kill_host_for_test(&self) -> Result<(), PdfError> {
        use oriel_core::identity;
        if identity::CURRENT.exe_name != identity::DEV.exe_name {
            return Err(PdfError::HostUnavailable);
        }
        let control = &self.queue.control;
        let job = control
            .job
            .try_lock()
            .map_err(|_| PdfError::HostUnavailable)?;
        let job = job.as_ref().ok_or(PdfError::HostUnavailable)?;
        control.test_killed.store(true, Ordering::Release);
        if let Err(error) = launch::kill_job(job) {
            control.test_killed.store(false, Ordering::Release);
            return Err(PdfError::Source(error));
        }
        Ok(())
    }

    /// Enqueues prewarming after the first frame. No process or file access here.
    pub fn prespawn(&self) -> Result<(), PdfError> {
        if self.queue.control.stopped.load(Ordering::Acquire) {
            return Err(PdfError::HostUnavailable);
        }
        if !self.prewarm_requested.swap(true, Ordering::AcqRel) {
            self.queue.send(Command::Prespawn)?;
        }
        Ok(())
    }

    pub fn open(
        &self,
        source: Source,
        owner: Owner,
        callback: Callback,
    ) -> Result<DocHandle, PdfError> {
        let owner_cancelled = {
            let mut owners = lock(&self.owners);
            owners.retain(|_, flag| flag.strong_count() > 0);
            if let Some(flag) = owners.get(&owner).and_then(Weak::upgrade) {
                flag
            } else {
                let flag = Arc::new(AtomicBool::new(false));
                owners.insert(owner, Arc::downgrade(&flag));
                flag
            }
        };
        let key = Arc::new(DocumentKey {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            owner,
            owner_cancelled,
            closed: AtomicBool::new(false),
            callback,
        });
        self.queue.send(Command::Open(Arc::clone(&key), source))?;
        Ok(DocHandle {
            key,
            queue: self.queue.clone(),
        })
    }

    pub fn render(
        &self,
        doc: &DocHandle,
        page: u32,
        bound: [u32; 2],
        rotation: Rotation,
    ) -> Result<Ticket, PdfError> {
        self.request(
            doc,
            Operation::Render {
                page,
                bound,
                rotation,
                cancel: None,
            },
        )
    }

    pub fn render_cancellable(
        &self,
        doc: &DocHandle,
        page: u32,
        bound: [u32; 2],
        cancel: Arc<AtomicBool>,
    ) -> Result<Ticket, PdfError> {
        self.request(
            doc,
            Operation::Render {
                page,
                bound,
                rotation: Rotation::R0,
                cancel: Some(cancel),
            },
        )
    }

    pub fn text(&self, doc: &DocHandle, page: u32) -> Result<Ticket, PdfError> {
        self.request(doc, Operation::Text { page })
    }

    /// Returns page metadata again, reopening the retained section if needed.
    pub fn reopen(&self, doc: &DocHandle) -> Result<Ticket, PdfError> {
        self.request(doc, Operation::Reopen)
    }

    fn request(&self, doc: &DocHandle, op: Operation) -> Result<Ticket, PdfError> {
        if !Arc::ptr_eq(&self.queue.control, &doc.queue.control) || doc.key.cancelled() {
            return Err(PdfError::HostUnavailable);
        }
        let ticket = Ticket(self.next.fetch_add(1, Ordering::Relaxed));
        self.queue
            .send(Command::Request(Arc::clone(&doc.key), ticket, op))?;
        Ok(ticket)
    }

    pub fn close(&self, doc: DocHandle) {
        drop(doc);
    }

    pub fn cancel_owner(&self, owner: Owner) {
        if let Some(flag) = lock(&self.owners)
            .remove(&owner)
            .and_then(|flag| flag.upgrade())
        {
            flag.store(true, Ordering::Release);
            let _ = self.queue.send(Command::Cancel);
        }
    }

    /// Process exit path. Signal the child, close the job when published, and
    /// interrupt the worker's pipe wait. Only the worker closes the pipe, after
    /// reaping any cancelled I/O. This call never waits for either process.
    pub fn shutdown(&self) {
        let control = &self.queue.control;
        control.stopped.store(true, Ordering::Release);
        launch::signal(&control.quit);
        if let Ok(mut slot) = control.job.try_lock() {
            let job = slot.take();
            drop(slot);
            drop(job);
        }
    }

    pub fn pids(&self) -> Vec<u32> {
        self.pid().into_iter().collect()
    }

    pub fn pid(&self) -> Option<u32> {
        let pid = self.queue.control.pid.load(Ordering::Acquire);
        (pid != 0).then_some(pid)
    }

    pub fn counters(&self) -> Counters {
        let control = &self.queue.control;
        Counters {
            spawns: control.spawns.load(Ordering::Acquire),
            deaths: control.deaths.load(Ordering::Acquire),
            last_ready_ms: control.last_ready_ms.load(Ordering::Acquire),
            last_spawn_ms: control.last_spawn_ms.load(Ordering::Acquire),
            integrity_rid: control.integrity_rid.load(Ordering::Acquire),
            integrity_fallback: control.integrity_fallback.load(Ordering::Acquire),
        }
    }
}

impl Drop for PdfHost {
    fn drop(&mut self) {
        self.shutdown();
    }
}
