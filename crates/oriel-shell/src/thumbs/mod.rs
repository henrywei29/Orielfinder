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
//!
//! A visible HEIF photo without a usable embedded thumbnail needs its full image (~10x slower):
//! it lets the visible items that have not been tried yet go first, once (`Queue::defer`).
//!
//! Disk-cache writes never run on the decode threads: they go to a bounded background writer
//! (`writer.rs`); an entry still waiting there is served to a disk lookup from memory.
pub mod disk;
#[doc(hidden)]
pub mod generate;
#[doc(hidden)]
pub mod heif;
#[doc(hidden)]
pub mod hevc;
mod host;
mod logic;
#[doc(hidden)]
pub mod pipe;
#[doc(hidden)]
pub mod protocol;
mod provider;
#[doc(hidden)]
pub mod psd;
pub(crate) mod wic;
mod writer;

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
    /// Worker executable; `None` tries the identity name beside the current exe,
    /// then the fixed Cargo artifact name.
    pub worker_exe: Option<PathBuf>,
    /// Worker log directory; `None` = the worker uses the identity's `logs` directory.
    pub logs_dir: Option<PathBuf>,
    /// Benchmark diagnostics: one record per processed item and per disk write.
    #[doc(hidden)]
    pub profile: Option<mpsc::Sender<ItemProfile>>,
}

impl ThumbConfig {
    pub fn new(cache_dir: Option<PathBuf>) -> Self {
        Self {
            cache_dir,
            threads: 4,
            memory_budget: 192 * 1024 * 1024,
            worker_exe: None,
            logs_dir: None,
            profile: None,
        }
    }
}

/// Per-stage wall time of one item (diagnostics). WIC is lazy: `reduce` is the DCT-domain
/// `CopyPixels` (JPEG entropy decode at 1/2–1/8 scale), `pixels` the final `CopyPixels`
/// that pulls scaler / rotator / format converter — for codecs without a reduced decode
/// (PNG, …) the full decode happens there.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Stages {
    pub memory: Duration,
    pub disk_read: Duration,
    /// `SIIGBF_INCACHEONLY` lookup incl. `SHCreateItemFromParsingName`.
    pub win_cache: Duration,
    /// Part of `win_cache`: `SHCreateItemFromParsingName`.
    pub win_parse: Duration,
    /// Decoder + frame + size + EXIF query.
    pub open: Duration,
    pub reduce: Duration,
    pub pixels: Duration,
    /// In-process Shell generation (fallback).
    pub shell: Duration,
    pub send: Duration,
    /// Encode + tmp write + rename (writer thread).
    pub disk_write: Duration,
    /// Decoded image size (0 when not decoded by WIC).
    pub width: u32,
    pub height: u32,
    /// Which WIC path produced the pixels: "thumbnail", "reduce", "full", "" = none.
    pub path: &'static str,
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileKind {
    Item,
    Write,
}

#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct ItemProfile {
    pub kind: ProfileKind,
    pub key: u64,
    /// STA index; `usize::MAX` for the disk writer.
    pub thread: usize,
    pub ext: String,
    pub route: &'static str,
    pub source: Option<ThumbSource>,
    /// "bitmap", "none" or "worker" (handed to the isolated worker).
    pub outcome: &'static str,
    /// `request_batch` accepted the item / a thread popped it / it was delivered (written).
    pub queued: Instant,
    pub popped: Instant,
    pub done: Instant,
    pub stages: Stages,
}

fn extension_of(request: &ThumbRequest) -> String {
    request
        .path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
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
    disk: OnceLock<Option<Arc<disk::Cache>>>,
    writer: Arc<writer::Writer>,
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
    /// Neither (native initialization failed or the extension has no provider).
    Nothing,
}

enum Produced {
    Done(Job, ThumbOutcome, Option<ThumbSource>, Keep),
    /// Handed to the isolated worker; the result arrives through `Shared::worker_done`.
    Worker,
    /// Only a slow full decode is left and other visible items wait: goes to `Queue::defer`.
    Deferred(Job),
}

enum Next {
    Job(Job),
    Idle,
    Stopped,
}

impl Shared {
    fn stop(&self) {
        lock(&self.queue).stop();
        self.changed.notify_all();
        self.writer.stop();
        if let Some(host) = self.host.get() {
            host.shutdown();
        }
    }
    fn disk(&self) -> Option<&Arc<disk::Cache>> {
        self.disk
            .get_or_init(|| {
                self.config
                    .cache_dir
                    .as_ref()
                    .and_then(|p| disk::Cache::open(p.clone()))
                    .map(Arc::new)
            })
            .as_ref()
    }
    /// Pending background write first (served from memory), then the file.
    fn disk_read(&self, job: &Job) -> Option<ThumbOutcome> {
        let cache = self.disk()?;
        self.writer
            .pending(&job.cache_key)
            .or_else(|| cache.read(&job.cache_key, &job.request, job.size))
    }
    fn host(&self) -> &host::Host {
        self.host.get().expect("host is set in start()")
    }
    fn next_for(&self, idle: Option<Duration>) -> Next {
        let mut queue = lock(&self.queue);
        let deadline = idle.map(|idle| Instant::now() + idle);
        loop {
            if queue.stopped {
                return Next::Stopped;
            }
            if let Some(job) = queue.pop() {
                return Next::Job(job);
            }
            queue = if let Some(deadline) = deadline {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Next::Idle;
                }
                // Recheck stop and work; spurious notifications do not extend idle.
                self.changed
                    .wait_timeout(queue, remaining)
                    .unwrap_or_else(|p| p.into_inner())
                    .0
            } else {
                self.changed.wait(queue).unwrap_or_else(|p| p.into_inner())
            };
        }
    }
    fn send(&self, result: ThumbResult) -> bool {
        let sent = self.results.send(result).is_ok();
        if sent {
            (self.wake)();
        }
        sent
    }
    /// Remembers and delivers; returns the time spent delivering (send + wake).
    fn finish(
        &self,
        job: &Job,
        outcome: ThumbOutcome,
        source: Option<ThumbSource>,
        keep: Keep,
    ) -> Duration {
        if keep != Keep::Nothing {
            lock(&self.memory).insert(job.cache_key, outcome.clone());
        }
        let send = Instant::now();
        self.send(ThumbResult::Thumb {
            generation: job.generation,
            key: job.request.key,
            outcome: outcome.clone(),
            source,
            elapsed: job.started.elapsed(),
        });
        let send = send.elapsed();
        // Delivery (including the wake) precedes the disk write, which is only enqueued here.
        if keep == Keep::Persist {
            if let Some(cache) = self.disk() {
                self.writer.push(
                    cache,
                    writer::WriteItem {
                        key: job.cache_key,
                        request: job.request.clone(),
                        size: job.size,
                        outcome,
                        queued: Instant::now(),
                    },
                );
            }
        }
        send
    }
    fn profile(&self, record: impl FnOnce() -> ItemProfile) {
        if let Some(profile) = &self.config.profile {
            let _ = profile.send(record()); // Diagnostics only; a gone receiver is fine.
        }
    }
    /// Result of a job handed to the isolated worker (runs on a host thread).
    fn worker_done(&self, job: Job, outcome: host::WorkerOutcome) {
        match outcome {
            host::WorkerOutcome::Ok => {
                // The worker wrote this entry itself; read the file, not the pending queue.
                let read = self
                    .disk()
                    .and_then(|cache| cache.read(&job.cache_key, &job.request, job.size));
                match read {
                    Some(outcome) => {
                        self.finish(&job, outcome, Some(ThumbSource::Worker), Keep::Memory);
                    }
                    None => self.worker_fallback(job),
                }
            }
            host::WorkerOutcome::NoThumbnail => {
                self.finish(
                    &job,
                    ThumbOutcome::None,
                    Some(ThumbSource::Worker),
                    Keep::Persist,
                );
            }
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
    fn produce(&self, native: Option<&wic::Native>, job: Job, st: &mut Stages) -> Produced {
        let Some(native) = native else {
            return Produced::Done(job, ThumbOutcome::None, None, Keep::Nothing);
        };
        let route = logic::route(&job.request);
        if route != Route::Worker && !job.deferred {
            let t = Instant::now();
            let cached = native.shell_timed(&job.request.path, job.size, true, &mut st.win_parse);
            st.win_cache = t.elapsed();
            if let Ok(bitmap) = cached {
                let source = Some(ThumbSource::WindowsCache);
                return Produced::Done(job, ThumbOutcome::Bitmap(bitmap), source, Keep::Memory);
            }
        }
        match route {
            Route::Cloud => Produced::Done(job, ThumbOutcome::None, None, Keep::Memory),
            Route::Image => {
                let (path, size) = (&job.request.path, job.size);
                let decoded = if logic::is_heif(&extension_of(&job.request)) {
                    let defer = || lock(&self.queue).should_defer(&job);
                    match native.decode_heif_or_defer(path, size, st, defer) {
                        Ok(None) => return Produced::Deferred(job),
                        Ok(Some(bitmap)) => Ok(bitmap),
                        Err(_) => native.decode(path, size, st),
                    }
                } else {
                    native.decode(path, size, st)
                };
                match decoded {
                    Ok(bitmap) => Produced::Done(
                        job,
                        ThumbOutcome::Bitmap(bitmap),
                        Some(ThumbSource::Wic),
                        Keep::Persist,
                    ),
                    Err(_) => in_process_shell(native, job, st),
                }
            }
            Route::LargeImage if job.no_worker => in_process_shell(native, job, st),
            Route::LargeImage => match self.host().submit(job) {
                Ok(()) => Produced::Worker,
                Err(job) => in_process_shell(native, job, st),
            },
            Route::Worker => match self.host().submit(job) {
                Ok(()) => Produced::Worker,
                Err(job) => Produced::Done(job, ThumbOutcome::None, None, Keep::Memory),
            },
        }
    }
}

fn in_process_shell(native: &wic::Native, job: Job, st: &mut Stages) -> Produced {
    let t = Instant::now();
    let shell = native.shell(&job.request.path, job.size, false);
    st.shell = t.elapsed();
    match shell {
        Ok(bitmap) => Produced::Done(
            job,
            ThumbOutcome::Bitmap(bitmap),
            Some(ThumbSource::Shell),
            Keep::Persist,
        ),
        Err(_) => Produced::Done(job, ThumbOutcome::None, None, Keep::Persist),
    }
}

fn route_name(request: &ThumbRequest) -> &'static str {
    match logic::route(request) {
        Route::Image => "image",
        Route::LargeImage => "large-image",
        Route::Worker => "worker",
        Route::Cloud => "cloud",
    }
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
            writer: Arc::new(writer::Writer::new(config.profile.clone())),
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

    /// Replaces the owner's pending work (visible + prefetch). In-process work finishes. A higher
    /// generation (folder / size change) cancels that owner's older worker requests.
    /// Memory-LRU hits are answered from this call: short mutex, hash lookup, Arc
    /// clone, one send per hit and one wake — no I/O and no COM on the caller's thread.
    /// Cache keys (SHA-1) are computed before any lock: the decode threads pop from the queue
    /// lock, which is held only for the generation check and the replacement.
    pub fn request_batch(&self, generation: u64, size: ThumbSize, items: Vec<ThumbRequest>) {
        if !lock(&self.shared.queue).can_accept(generation) {
            return;
        }
        let keys: HashSet<u64> = items.iter().map(|r| r.key).collect();
        let hashed: Vec<_> = items
            .into_iter()
            .map(|request| (Instant::now(), disk::cache_key(&request, size), request))
            .collect();
        let mut hits = Vec::new();
        let mut misses = Vec::new();
        {
            let mut memory = lock(&self.shared.memory);
            for (start, cache_key, request) in hashed {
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
                        deferred: false,
                        started: start,
                    }),
                }
            }
        }
        {
            let mut queue = lock(&self.shared.queue);
            // Re-checked: a newer batch may have been accepted while this one was hashed.
            if !queue.accept(generation) {
                return;
            }
            // Update the host before publishing the queue to the decode threads, and order
            // both updates together with retain_owners.
            self.shared.host().replace(generation, &keys);
            queue.replace(crate::owner_of(generation), misses);
        }
        self.shared.changed.notify_all();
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

    /// Drops queued work and cancels isolated worker requests for owners outside `owners`.
    pub fn retain_owners(&self, owners: &[u64]) {
        let mut queue = lock(&self.shared.queue);
        queue.retain_owners(owners);
        self.shared.host().retain_owners(owners);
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

    /// Tests / benchmarks: waits until no disk-cache write is queued or in progress.
    #[doc(hidden)]
    pub fn flush_disk_writes(&self, timeout: Duration) -> bool {
        self.shared.writer.flush(timeout)
    }

    /// Diagnostics: disk-cache writes dropped because the writer queue was full or closed.
    #[doc(hidden)]
    pub fn disk_writes_dropped(&self) -> u64 {
        self.shared.writer.dropped()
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
    /// Waits for the decode threads, then for the disk writer (it drains what they queued for
    /// at most 150 ms after stop), all within the one `budget`. `ZERO` does not wait; the
    /// writer then finishes or abandons on its own and never keeps the process alive.
    pub fn wait_stopped(self, budget: Duration) -> bool {
        let start = Instant::now();
        let threads = (0..self.shared.config.threads).all(|_| {
            self.exited
                .recv_timeout(budget.saturating_sub(start.elapsed()))
                .is_ok()
        });
        if !threads {
            return false;
        }
        // Every decode thread exited: nothing else can be queued.
        self.shared.writer.seal();
        self.shared
            .writer
            .wait_exited(budget.saturating_sub(start.elapsed()))
    }
}

impl Drop for ThumbnailService {
    fn drop(&mut self) {
        self.shared.stop();
    }
}

fn outcome_name(outcome: &ThumbOutcome) -> &'static str {
    match outcome {
        ThumbOutcome::Bitmap(_) => "bitmap",
        ThumbOutcome::None => "none",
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
    loop {
        let idle = generate::idle_timeout(native.as_ref().is_some_and(wic::Native::has_decoder));
        let mut job = match shared.next_for(idle) {
            Next::Job(job) => job,
            Next::Idle => {
                if let Some(native) = &native {
                    native.release_decoder();
                }
                continue;
            }
            Next::Stopped => break,
        };
        let popped = Instant::now();
        let queued = std::mem::replace(&mut job.started, popped);
        let id = (job.generation, job.request.key, job.size);
        let key = job.request.key;
        let profiling = shared.config.profile.is_some();
        let (ext, route) = if profiling {
            (extension_of(&job.request), route_name(&job.request))
        } else {
            (String::new(), "")
        };
        let mut st = Stages::default();
        let t = Instant::now();
        let memory = lock(&shared.memory).get(&job.cache_key);
        st.memory = t.elapsed();
        let needs_lookup = memory.is_none() && !job.deferred;
        let missing = needs_lookup && provider::missing(&job.request);
        let disk = if needs_lookup && !missing {
            let t = Instant::now();
            let result = shared.disk_read(&job);
            st.disk_read = t.elapsed();
            result
        } else {
            None
        };
        let (source, outcome) = if let Some(outcome) = memory {
            let kind = outcome_name(&outcome);
            st.send = shared.finish(&job, outcome, Some(ThumbSource::Memory), Keep::Nothing);
            (Some(ThumbSource::Memory), kind)
        } else if missing {
            // Keep the association decision out of the per-file caches, including on disk.
            st.send = shared.finish(&job, ThumbOutcome::None, None, Keep::Nothing);
            (None, "none")
        } else if let Some(outcome) = disk {
            let kind = outcome_name(&outcome);
            st.send = shared.finish(&job, outcome, Some(ThumbSource::Disk), Keep::Memory);
            (Some(ThumbSource::Disk), kind)
        } else {
            match shared.produce(native.as_ref(), job, &mut st) {
                Produced::Done(job, outcome, source, keep) => {
                    let kind = outcome_name(&outcome);
                    st.send = shared.finish(&job, outcome, source, keep);
                    (source, kind)
                }
                Produced::Worker => (None, "worker"),
                Produced::Deferred(mut job) => {
                    // Not finished and not recorded: its second turn is, with the original wait.
                    job.started = queued;
                    lock(&shared.queue).defer(job);
                    continue;
                }
            }
        };
        lock(&shared.queue).finish_id(id);
        shared.profile(|| ItemProfile {
            kind: ProfileKind::Item,
            key,
            thread: worker,
            ext,
            route,
            source,
            outcome,
            queued,
            popped,
            done: Instant::now(),
            stages: st,
        });
    }
    drop(native);
    drop(apartment);
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn shared() -> Shared {
        Shared {
            queue: Mutex::new(Queue::default()),
            changed: Condvar::new(),
            memory: Mutex::new(Memory::new(1024)),
            config: ThumbConfig::new(None),
            disk: OnceLock::new(),
            writer: Arc::new(writer::Writer::new(None)),
            host: OnceLock::new(),
            ready: Mutex::new(0),
            ready_changed: Condvar::new(),
            results: mpsc::channel().0,
            wake: Arc::new(|| {}),
        }
    }
    #[test]
    fn queue_idle_signal_does_not_stop_the_next_batch() {
        let state = shared();
        assert!(matches!(state.next_for(Some(Duration::ZERO)), Next::Idle));
        let request = ThumbRequest {
            key: 42,
            path: "image.heic".into(),
            file_size: 1,
            modified: 0,
            attributes: 0,
            priority: ThumbPriority::Visible,
        };
        let job = Job {
            generation: 1,
            size: ThumbSize::for_pixels(48),
            cache_key: [0; 20],
            request,
            no_worker: false,
            deferred: false,
            started: Instant::now(),
        };
        lock(&state.queue).accept(1);
        lock(&state.queue).replace(0, vec![job]);
        let Next::Job(job) = state.next_for(None) else {
            panic!("queued job missing")
        };
        assert_eq!(job.request.key, 42);
        state.stop();
        assert!(matches!(state.next_for(None), Next::Stopped));
    }
    #[test]
    fn stopping_interrupts_both_timed_and_untimed_waits() {
        for idle in [None, Some(Duration::from_secs(5))] {
            let state = Arc::new(shared());
            let (started, ready) = mpsc::channel();
            let (tx, rx) = mpsc::channel();
            let waiter = state.clone();
            let thread = std::thread::spawn(move || {
                started.send(()).unwrap();
                tx.send(matches!(waiter.next_for(idle), Next::Stopped))
                    .unwrap();
            });
            ready.recv_timeout(Duration::from_secs(1)).unwrap();
            state.stop();
            assert!(rx.recv_timeout(Duration::from_millis(200)).unwrap());
            thread.join().unwrap();
        }
    }
}
