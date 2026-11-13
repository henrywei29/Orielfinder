//! Thumbnails as CPU pixels (top-down PBGRA), produced off the caller's thread.
//!
//! Start after the first frame; drain results on a posted UI message and discard stale
//! generations. The wake callback runs on service threads and must be quick and non-panicking
//! (post a message; never call back into the service synchronously).
//!
//! Order per item: memory LRU (answered inside `request_batch`) → `ThumbCacheV2` disk cache →
//! by route: images ≤ 10 MiB: Windows thumbnail cache → WIC → in-process Shell (Windows' own
//! image handlers); images > 10 MiB: Windows cache → isolated worker → in-process Shell;
//! everything else: isolated worker only (third-party handlers never load in-process);
//! cloud-only files: Windows cache only (never triggers a download).
pub mod disk;
#[doc(hidden)]
pub mod generate;
mod host;
mod logic;
#[doc(hidden)]
pub mod pipe;
#[doc(hidden)]
pub mod protocol;
#[doc(hidden)]
pub mod psd;
mod wic;

use crate::{lock, native::Apartment};
use logic::{Job, Memory, Queue, Route};
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct ThumbConfig {
    /// `None` disables the disk cache and the isolated worker (it hands results over as files).
    pub cache_dir: Option<PathBuf>,
    pub threads: usize,
    pub memory_budget: usize,
    /// Worker executable; `None` = next to the current exe: `{data dir name}.Thumbs.exe`, then
    /// `{data dir name}-Thumbs.exe` (the cargo bin name).
    pub worker_exe: Option<PathBuf>,
    /// Worker log directory; `None` = the worker uses the identity's `logs` directory.
    pub logs_dir: Option<PathBuf>,
}

impl ThumbConfig {
    pub fn new(cache_dir: Option<PathBuf>) -> Self {
        Self {
            cache_dir,
            threads: 4,
            memory_budget: 192 * 1024 * 1024,
            worker_exe: None,
            logs_dir: None,
        }
    }
}

/// `<data dir>\ThumbCacheV2` — never the legacy `ThumbCache`.
pub fn default_cache_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("ThumbCacheV2")
}

/// Decode size class: the smallest of 48/96/128/192/256/384/512 covering `px` (max 512).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ThumbSize(u32);

impl ThumbSize {
    pub fn for_pixels(px: u32) -> Self {
        Self(
            [48, 96, 128, 192, 256, 384, 512]
                .into_iter()
                .find(|&n| n >= px)
                .unwrap_or(512),
        )
    }
    pub fn pixels(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThumbPriority {
    Visible,
    Prefetch,
}

#[derive(Clone, Debug)]
pub struct ThumbRequest {
    pub key: u64,
    pub path: PathBuf,
    pub file_size: u64,
    /// UTC FILETIME ticks, supplied by enumeration.
    pub modified: u64,
    /// Win32 attributes; RECALL_ON_DATA_ACCESS / OFFLINE mark cloud-only files.
    pub attributes: u32,
    pub priority: ThumbPriority,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThumbBitmap {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    /// Top-down premultiplied BGRA, exactly `stride * height` bytes. Never upscaled.
    pub pixels: Arc<[u8]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbSource {
    Memory,
    Disk,
    WindowsCache,
    Wic,
    Shell,
    Worker,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThumbOutcome {
    Bitmap(ThumbBitmap),
    /// No thumbnail: show the type icon and do not request this item again.
    None,
}

#[derive(Debug)]
pub enum ThumbResult {
    Thumb {
        generation: u64,
        key: u64,
        outcome: ThumbOutcome,
        source: Option<ThumbSource>,
        /// Processing time, excluding queue wait.
        elapsed: Duration,
    },
    /// A service thread could not start, or the worker process failed (`worker` = STA index
    /// for thread errors, pool slot for worker-process errors).
    WorkerError {
        worker: usize,
        error: windows::core::Error,
    },
}

/// Whether the extension can have a thumbnail (images and the worker types).
pub fn supports_thumbnail(ext: &str) -> bool {
    logic::supported(ext)
}
/// Non-image supported types use isolated handlers. Pure, for the UI's
/// once-per-listing worker prewarm decision (no duplicate extension table).
pub fn needs_worker(ext: &str) -> bool {
    logic::needs_worker(ext)
}
/// Allocation-free classification of enumeration's UTF-16 extension.
pub fn supports_thumbnail_utf16(ext: &[u16]) -> bool {
    logic::supported_utf16(ext)
}
pub fn needs_worker_utf16(ext: &[u16]) -> bool {
    logic::needs_worker_utf16(ext)
}

type Wake = Arc<dyn Fn() + Send + Sync>;

struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
    memory: Mutex<Memory>,
    config: ThumbConfig,
    disk: OnceLock<Option<disk::Cache>>,
    host: OnceLock<host::Host>,
    ready: Mutex<usize>,
    ready_changed: Condvar,
    results: mpsc::Sender<ThumbResult>,
    wake: Wake,
}

/// How a produced outcome is remembered.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    /// Memory LRU and disk cache.
    Persist,
    /// Memory LRU only (Windows-cache hits, cloud misses, worker unavailable / failed).
    Memory,
    /// Neither (the thread's native objects failed to initialize).
    Nothing,
}

/// `None` = handed to the isolated worker; the result arrives through `Shared::worker_done`.
type Produced = Option<(Job, ThumbOutcome, Option<ThumbSource>, Keep)>;

impl Shared {
    fn stop(&self) {
        lock(&self.queue).stop();
        self.changed.notify_all();
        if let Some(host) = self.host.get() {
            host.shutdown();
        }
    }
    fn disk(&self) -> Option<&disk::Cache> {
        self.disk
            .get_or_init(|| {
                self.config
                    .cache_dir
                    .as_ref()
                    .and_then(|p| disk::Cache::open(p.clone()))
            })
            .as_ref()
    }
    fn host(&self) -> &host::Host {
        self.host.get().expect("host is set in start()")
    }
    fn next(&self) -> Option<Job> {
        let mut queue = lock(&self.queue);
        loop {
            if queue.stopped {
                return None;
            }
            if let Some(job) = queue.pop() {
                return Some(job);
            }
            queue = self.changed.wait(queue).unwrap_or_else(|p| p.into_inner());
        }
    }
    fn send(&self, result: ThumbResult) -> bool {
        let sent = self.results.send(result).is_ok();
        if sent {
            (self.wake)();
        }
        sent
    }
    fn finish(&self, job: &Job, outcome: ThumbOutcome, source: Option<ThumbSource>, keep: Keep) {
        if keep != Keep::Nothing {
            lock(&self.memory).insert(job.cache_key, outcome.clone());
        }
        self.send(ThumbResult::Thumb {
            generation: job.generation,
            key: job.request.key,
            outcome: outcome.clone(),
            source,
            elapsed: job.started.elapsed(),
        });
        // Delivery (including the wake) precedes the disk write.
        if keep == Keep::Persist {
            if let Some(cache) = self.disk() {
                cache.write(&job.cache_key, &job.request, job.size, &outcome);
            }
        }
    }
    /// Result of a job handed to the isolated worker (runs on a host thread).
    fn worker_done(&self, job: Job, outcome: host::WorkerOutcome) {
        match outcome {
            host::WorkerOutcome::Ok => {
                let read = self
                    .disk()
                    .and_then(|cache| cache.read(&job.cache_key, &job.request, job.size));
                match read {
                    Some(outcome) => {
                        self.finish(&job, outcome, Some(ThumbSource::Worker), Keep::Memory)
                    }
                    None => self.worker_fallback(job),
                }
            }
            host::WorkerOutcome::NoThumbnail => self.finish(
                &job,
                ThumbOutcome::None,
                Some(ThumbSource::Worker),
                Keep::Persist,
            ),
            host::WorkerOutcome::Failed | host::WorkerOutcome::Unavailable => {
                self.worker_fallback(job)
            }
        }
    }
    /// Large images go back to the in-process queue for the Shell fallback; other types get
    /// "none" for this session (third-party handlers never run in-process).
    fn worker_fallback(&self, mut job: Job) {
        if logic::route(&job.request) == Route::LargeImage && !job.no_worker {
            job.no_worker = true;
            lock(&self.queue).retry(job);
            self.changed.notify_all();
        } else {
            self.finish(&job, ThumbOutcome::None, None, Keep::Memory);
        }
    }
    fn produce(&self, native: Option<&wic::Native>, job: Job) -> Produced {
        let Some(native) = native else {
            return Some((job, ThumbOutcome::None, None, Keep::Nothing));
        };
        let route = logic::route(&job.request);
        if route != Route::Worker {
            if let Ok(bitmap) = native.shell(&job.request.path, job.size, true) {
                let source = Some(ThumbSource::WindowsCache);
                return Some((job, ThumbOutcome::Bitmap(bitmap), source, Keep::Memory));
            }
        }
        match route {
            Route::Cloud => Some((job, ThumbOutcome::None, None, Keep::Memory)),
            Route::Image => match native.decode(&job.request.path, job.size) {
                Ok(bitmap) => Some((
                    job,
                    ThumbOutcome::Bitmap(bitmap),
                    Some(ThumbSource::Wic),
                    Keep::Persist,
                )),
                Err(_) => in_process_shell(native, job),
            },
            Route::LargeImage if job.no_worker => in_process_shell(native, job),
            Route::LargeImage => match self.host().submit(job) {
                Ok(()) => None,
                Err(job) => in_process_shell(native, job),
            },
            Route::Worker => match self.host().submit(job) {
                Ok(()) => None,
                Err(job) => Some((job, ThumbOutcome::None, None, Keep::Memory)),
            },
        }
    }
}

fn in_process_shell(native: &wic::Native, job: Job) -> Produced {
    Some(match native.shell(&job.request.path, job.size, false) {
        Ok(bitmap) => (
            job,
            ThumbOutcome::Bitmap(bitmap),
            Some(ThumbSource::Shell),
            Keep::Persist,
        ),
        Err(_) => (job, ThumbOutcome::None, None, Keep::Persist),
    })
}

pub struct ThumbnailService {
    shared: Arc<Shared>,
    exited: mpsc::Receiver<()>,
}

impl ThumbnailService {
    /// Spawns the STA threads (each prewarms with one Windows-cache lookup). No worker process
    /// is started until it is needed or `prewarm_worker` is called. No I/O on this thread.
    pub fn start(
        config: ThumbConfig,
        results: mpsc::Sender<ThumbResult>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> io::Result<Self> {
        if config.threads == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "thumbnail threads must be positive",
            ));
        }
        let threads = config.threads;
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            changed: Condvar::new(),
            memory: Mutex::new(Memory::new(config.memory_budget)),
            disk: OnceLock::new(),
            host: OnceLock::new(),
            ready: Mutex::new(0),
            ready_changed: Condvar::new(),
            config,
            results,
            wake,
        });
        let weak: Weak<Shared> = Arc::downgrade(&shared);
        let deliver: host::Deliver = Arc::new(move |job, outcome| {
            if let Some(shared) = weak.upgrade() {
                shared.worker_done(job, outcome);
            }
        });
        let weak: Weak<Shared> = Arc::downgrade(&shared);
        let report: host::Report = Arc::new(move |worker, error| {
            if let Some(shared) = weak.upgrade() {
                shared.send(ThumbResult::WorkerError { worker, error });
            }
        });
        let host = host::Host::new(
            host::HostConfig {
                worker_exe: shared.config.worker_exe.clone(),
                cache_dir: shared.config.cache_dir.clone(),
                logs_dir: shared.config.logs_dir.clone(),
            },
            deliver,
            report,
        );
        if shared.host.set(host).is_err() {
            unreachable!("host is set exactly once");
        }
        let (exit_tx, exited) = mpsc::channel();
        for worker in 0..threads {
            let state = shared.clone();
            let exit = exit_tx.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("oriel-thumbs-sta-{worker}"))
                .spawn(move || {
                    worker_loop(worker, &state);
                    drop(state);
                    // The service may already be gone; the notice is best effort.
                    let _ = exit.send(());
                });
            if let Err(error) = spawned {
                shared.stop();
                return Err(error);
            }
        }
        Ok(Self { shared, exited })
    }

    /// Replaces ALL pending work (visible + prefetch). In-flight work finishes. A higher
    /// generation (folder / size change) drops older pending work and cancels older worker
    /// requests. Memory-LRU hits are answered from this call: short mutex, hash lookup, Arc
    /// clone, one send per hit and one wake — no I/O and no COM on the caller's thread.
    pub fn request_batch(&self, generation: u64, size: ThumbSize, items: Vec<ThumbRequest>) {
        let mut queue = lock(&self.shared.queue);
        if !queue.accept(generation) {
            return;
        }
        let keys: HashSet<u64> = items.iter().map(|r| r.key).collect();
        let mut hits = Vec::new();
        let mut misses = Vec::new();
        {
            let mut memory = lock(&self.shared.memory);
            for request in items {
                let start = Instant::now();
                let cache_key = disk::cache_key(&request, size);
                match memory.get(&cache_key) {
                    Some(outcome) => hits.push(ThumbResult::Thumb {
                        generation,
                        key: request.key,
                        outcome,
                        source: Some(ThumbSource::Memory),
                        elapsed: start.elapsed(),
                    }),
                    None => misses.push(Job {
                        generation,
                        size,
                        request,
                        cache_key,
                        no_worker: false,
                        started: start,
                    }),
                }
            }
        }
        queue.replace(misses);
        drop(queue);
        self.shared.changed.notify_all();
        self.shared.host().replace(generation, &keys);
        let any = !hits.is_empty();
        for hit in hits {
            if self.shared.results.send(hit).is_err() {
                break; // receiver gone (shutting down)
            }
        }
        if any {
            (self.shared.wake)();
        }
    }

    /// Starts one isolated worker process in the background if none is running (call on
    /// folder entry). Never blocks.
    pub fn prewarm_worker(&self) {
        self.shared.host().prewarm();
    }

    /// Runs disk-cache cleanup on a background thread (never on `start`; call it a few
    /// seconds after the first frame). Only `ThumbCacheV2\{2 hex}\{40 hex}.thm[.tmp.*]` files
    /// are ever deleted. The handle may be ignored (the app never joins it); tests join it.
    pub fn cleanup_disk_cache(&self) -> Option<std::thread::JoinHandle<()>> {
        let shared = self.shared.clone();
        // A cache-maintenance spawn failure is best effort, like all disk-cache I/O.
        std::thread::Builder::new()
            .name("oriel-thumbs-cleanup".into())
            .spawn(move || {
                if let Some(cache) = shared.disk() {
                    cache.cleanup();
                }
            })
            .ok()
    }

    pub fn memory_bytes(&self) -> usize {
        lock(&self.shared.memory).bytes()
    }
    /// Nonblocking readiness poll for the UI benchmark; never waits for STA
    /// initialization/prewarm or starts an extra thread on the UI's behalf.
    #[doc(hidden)]
    pub fn is_ready(&self) -> bool {
        self.shared
            .ready
            .try_lock()
            .is_ok_and(|n| *n == self.shared.config.threads)
    }

    /// Diagnostic hook for benchmarks / tests: true once every STA finished its prewarm.
    #[doc(hidden)]
    pub fn wait_ready(&self, timeout: Duration) -> bool {
        let start = Instant::now();
        let mut ready = lock(&self.shared.ready);
        while *ready < self.shared.config.threads {
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return false;
            }
            ready = self
                .shared
                .ready_changed
                .wait_timeout(ready, remaining)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        true
    }

    /// Diagnostic hook for tests / benchmarks: PIDs of live worker processes.
    #[doc(hidden)]
    pub fn worker_pids(&self) -> Vec<u32> {
        self.shared.host().pids()
    }

    /// Diagnostic hook: whether the worker route was disabled for this session.
    #[doc(hidden)]
    pub fn worker_disabled(&self) -> bool {
        self.shared.host().disabled()
    }

    /// Discards pending work, terminates worker processes and waits at most `budget` for the
    /// STA threads to exit (never joins). True if every thread exited within the budget.
    pub fn shutdown(self, budget: Duration) -> bool {
        let start = Instant::now();
        self.request_stop();
        self.wait_stopped(budget.saturating_sub(start.elapsed()))
    }
    /// Stop both services before waiting; workers retain their own COM state
    /// until exit. A stuck worker is detached when the app's deadline expires.
    pub fn request_stop(&self) {
        self.shared.stop();
    }
    pub fn wait_stopped(self, budget: Duration) -> bool {
        let start = Instant::now();
        (0..self.shared.config.threads).all(|_| {
            self.exited
                .recv_timeout(budget.saturating_sub(start.elapsed()))
                .is_ok()
        })
    }
}

impl Drop for ThumbnailService {
    fn drop(&mut self) {
        self.shared.stop();
    }
}

fn worker_loop(worker: usize, shared: &Shared) {
    let apartment = match Apartment::initialize() {
        Ok(a) => a,
        Err(error) => {
            shared.send(ThumbResult::WorkerError { worker, error });
            *lock(&shared.ready) += 1;
            shared.ready_changed.notify_all();
            return;
        }
    };
    let native = wic::Native::new().ok();
    if let Some(native) = &native {
        native.prewarm();
    }
    *lock(&shared.ready) += 1;
    shared.ready_changed.notify_all();
    while let Some(mut job) = shared.next() {
        job.started = Instant::now();
        let id = (job.generation, job.request.key, job.size);
        let memory = lock(&shared.memory).get(&job.cache_key);
        let disk = || {
            shared
                .disk()
                .and_then(|cache| cache.read(&job.cache_key, &job.request, job.size))
        };
        if let Some(outcome) = memory {
            shared.finish(&job, outcome, Some(ThumbSource::Memory), Keep::Nothing);
            lock(&shared.queue).finish_id(id);
        } else if let Some(outcome) = disk() {
            shared.finish(&job, outcome, Some(ThumbSource::Disk), Keep::Memory);
            lock(&shared.queue).finish_id(id);
        } else {
            if let Some((job, outcome, source, keep)) = shared.produce(native.as_ref(), job) {
                shared.finish(&job, outcome, source, keep);
            }
            lock(&shared.queue).finish_id(id);
        }
    }
    drop(native);
    drop(apartment);
}
