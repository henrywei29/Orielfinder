//! Main-process client for the isolated thumbnail worker `oriel-thumbhost`
//! (spec 13 § 主进程侧缩略图客户端, § JobObject 绑定的 worker 生命周期).
//!
//! * Lazy: no process until the first worker request or `prewarm`.
//! * One pool thread (`oriel-thumbhost-pool`) spawns / connects workers, dispatches requests and
//!   enforces timeouts; one reader thread per worker delivers results. Callers only enqueue.
//! * Pool of 2, round-robin, back-off 1 s / 3 s / 10 s, permanently disabled after 3 failures per
//!   session; per-folder fallback after 3 failures; job object with KILL_ON_JOB_CLOSE.
use super::logic::Job;
use super::pipe::{OwnedHandle, Pipe};
use super::protocol::{self, ErrorCode, Gen, LineEvent, LineReader, Message};
use crate::owner_of;
use std::collections::{HashMap, HashSet, VecDeque};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{Error, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, E_ACCESSDENIED, E_FAIL, GENERIC_READ, GENERIC_WRITE,
    WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING, SECURITY_IDENTIFICATION,
    SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Com::CoCreateGuid;
use windows::Win32::System::JobObjects::{
    CreateJobObjectW, IsProcessInJob, JobObjectExtendedLimitInformation, SetInformationJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, InitializeProcThreadAttributeList, ResumeThread,
    TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject, CREATE_NO_WINDOW,
    CREATE_SUSPENDED, EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_JOB_LIST, STARTUPINFOEXW,
};

pub(super) const SLOTS: usize = 2;
/// Requests in flight per worker = the worker's generator threads, so a request's deadline
/// measures its own work rather than time spent queued inside the worker.
const MAX_INFLIGHT: usize = 2;
const COLD_TIMEOUT: Duration = Duration::from_secs(7);
const WARM_TIMEOUT: Duration = Duration::from_secs(3);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(1);
const TICK: Duration = Duration::from_millis(100);
const MAX_SESSION_FAILURES: u32 = 3;
const FOLDER_FAILURE_LIMIT: u32 = 3;

pub(super) enum WorkerOutcome {
    /// The worker wrote the cache entry for this job.
    Ok,
    /// The worker produced no thumbnail (`err no-thumbnail`): cache "none".
    NoThumbnail,
    /// Timeout, worker death after one retry, or any other worker error.
    Failed,
    /// The worker route became unavailable (disabled, folder fallback) before dispatch.
    Unavailable,
}
pub(super) type Deliver = Arc<dyn Fn(Job, WorkerOutcome) + Send + Sync>;
pub(super) type Report = Arc<dyn Fn(usize, Error) + Send + Sync>;

pub(super) struct HostConfig {
    pub worker_exe: Option<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    pub logs_dir: Option<PathBuf>,
}

// ---------------------------------------------------------------------------------------------
// Pure state machines (unit-tested with an injected clock)

#[derive(Debug, Default)]
pub(super) struct PoolState {
    failures: [u32; SLOTS],
    retry_at: [Option<Instant>; SLOTS],
    session_failures: u32,
    pub disabled: bool,
    next: usize,
}

impl PoolState {
    pub fn backoff(failures: u32) -> Duration {
        match failures {
            0 | 1 => Duration::from_secs(1),
            2 => Duration::from_secs(3),
            _ => Duration::from_secs(10),
        }
    }
    fn rotate(&mut self) -> usize {
        let start = self.next;
        self.next = (self.next + 1) % SLOTS;
        start
    }
    /// Round-robin pick among slots that can take another request.
    pub fn pick_live(&mut self, capacity: [bool; SLOTS]) -> Option<usize> {
        if !capacity.contains(&true) {
            return None;
        }
        let start = self.rotate();
        (0..SLOTS)
            .map(|i| (start + i) % SLOTS)
            .find(|&s| capacity[s])
    }
    /// Round-robin pick of an empty slot that is not in back-off.
    pub fn spawn_slot(&mut self, now: Instant, occupied: [bool; SLOTS]) -> Option<usize> {
        if self.disabled {
            return None;
        }
        let start = self.next;
        let slot = (0..SLOTS)
            .map(|i| (start + i) % SLOTS)
            .find(|&s| !occupied[s] && self.retry_at[s].is_none_or(|t| now >= t))?;
        self.next = (slot + 1) % SLOTS;
        Some(slot)
    }
    /// Earliest end of a back-off among empty slots (to time the next wake-up).
    pub fn next_retry(&self, occupied: [bool; SLOTS]) -> Option<Instant> {
        (0..SLOTS)
            .filter(|&s| !occupied[s])
            .filter_map(|s| self.retry_at[s])
            .min()
    }
    pub fn failure(&mut self, slot: usize, now: Instant) {
        self.failures[slot] += 1;
        self.session_failures += 1;
        self.retry_at[slot] = Some(now + Self::backoff(self.failures[slot]));
        if self.session_failures >= MAX_SESSION_FAILURES {
            self.disabled = true;
        }
    }
    /// A success resets the slot, never the session count.
    pub fn success(&mut self, slot: usize) {
        self.failures[slot] = 0;
        self.retry_at[slot] = None;
    }
}

#[derive(Debug, Default)]
pub(super) struct FolderFailures(HashMap<String, u32>);

impl FolderFailures {
    fn key(path: &Path) -> String {
        path.parent()
            .map(|p| p.to_string_lossy().replace('/', "\\").to_lowercase())
            .unwrap_or_default()
    }
    pub fn blocked(&self, path: &Path) -> bool {
        self.0
            .get(&Self::key(path))
            .is_some_and(|&n| n >= FOLDER_FAILURE_LIMIT)
    }
    pub fn fail(&mut self, path: &Path) {
        *self.0.entry(Self::key(path)).or_default() += 1;
    }
    pub fn clear(&mut self, path: &Path) {
        self.0.remove(&Self::key(path));
    }
}

/// Process-wide request ids: start at 1, shared by both workers (13).
#[derive(Debug)]
pub(super) struct Ids(AtomicU64);
impl Default for Ids {
    fn default() -> Self {
        Self(AtomicU64::new(1))
    }
}
impl Ids {
    pub fn next(&self) -> u64 {
        self.0.fetch_add(1, Ordering::Relaxed)
    }
}

// ---------------------------------------------------------------------------------------------
// Native worker processes

struct Worker {
    slot: usize,
    pid: u32,
    process: OwnedHandle,
    pipe: Pipe,
    write: Mutex<()>,
}

impl Worker {
    fn send(&self, message: &Message) -> std::io::Result<()> {
        let _guard = self.write.lock().unwrap_or_else(|p| p.into_inner());
        self.pipe
            .write_all(protocol::encode(message).as_bytes(), WRITE_TIMEOUT)
    }
    fn kill(&self) {
        // SAFETY: owned process handle; terminating an exited process just fails.
        let _ = unsafe { TerminateProcess(self.process.raw(), 1) }; // May already have exited.
        self.pipe.cancel();
    }
}

struct InFlight {
    job: Job,
    deadline: Instant,
    retried: bool,
}

struct Live {
    worker: Arc<Worker>,
    warm: bool,
    inflight: HashMap<u64, InFlight>,
}

struct Pending {
    job: Job,
    retried: bool,
}

#[derive(Default)]
struct State {
    thread_started: bool,
    stopping: bool,
    prewarm: bool,
    generations: HashMap<u64, u64>,
    pending: VecDeque<Pending>,
    slots: [Option<Live>; SLOTS],
    pool: PoolState,
    folders: FolderFailures,
    /// (slot, worker PID, first/last id). Caller threads only enqueue; the pool
    /// owns pipe I/O. The PID prevents cancellation of a replacement worker.
    cancels: Vec<(usize, u32, u64, u64)>,
}

type Delivery = (Job, WorkerOutcome);

impl State {
    fn replace(&mut self, generation: u64, keys: &HashSet<u64>) {
        let owner = owner_of(generation);
        let current = self.generations.entry(owner).or_default();
        if generation < *current {
            return;
        }
        if generation > *current {
            *current = generation;
            self.cancel_inflight(|job| {
                owner_of(job.generation) == owner && job.generation < generation
            });
        }
        self.pending.retain(|p| {
            owner_of(p.job.generation) != owner
                || (p.job.generation == generation && keys.contains(&p.job.request.key))
        });
    }

    fn retain_owners(&mut self, owners: &[u64]) {
        self.generations.retain(|owner, _| owners.contains(owner));
        self.pending
            .retain(|p| owners.contains(&owner_of(p.job.generation)));
        self.cancel_inflight(|job| !owners.contains(&owner_of(job.generation)));
    }

    fn cancel_inflight(&mut self, stale: impl Fn(&Job) -> bool) {
        for live in self.slots.iter_mut().flatten() {
            let mut ids: Vec<_> = live
                .inflight
                .iter()
                .map(|(&id, f)| (id, stale(&f.job)))
                .collect();
            ids.sort_unstable();
            // A kept id splits the run. Gaps with no in-flight id can share a range.
            for run in ids.split(|&(_, cancel)| !cancel) {
                if let (Some(&(first, _)), Some(&(last, _))) = (run.first(), run.last()) {
                    for &(id, _) in run {
                        live.inflight.remove(&id);
                    }
                    self.cancels
                        .push((live.worker.slot, live.worker.pid, first, last));
                }
            }
        }
    }

    fn occupied(&self) -> [bool; SLOTS] {
        std::array::from_fn(|s| self.slots[s].is_some())
    }
    fn same(a: &Job, b: &Job) -> bool {
        a.generation == b.generation && a.request.key == b.request.key && a.size == b.size
    }
    fn tracked(&self, job: &Job) -> bool {
        self.pending.iter().any(|p| Self::same(&p.job, job))
            || self
                .slots
                .iter()
                .flatten()
                .any(|l| l.inflight.values().any(|f| Self::same(&f.job, job)))
    }
    fn drain_unavailable(&mut self, out: &mut Vec<Delivery>) {
        out.extend(
            self.pending
                .drain(..)
                .map(|p| (p.job, WorkerOutcome::Unavailable)),
        );
    }
    /// Kills the worker in `slot`; its in-flight requests are retried once, then fail.
    fn fail_worker(&mut self, slot: usize, now: Instant, out: &mut Vec<Delivery>) {
        let Some(live) = self.slots[slot].take() else {
            return;
        };
        live.worker.kill();
        for (_, f) in live.inflight {
            if f.retried {
                out.push((f.job, WorkerOutcome::Failed));
            } else {
                self.pending.push_front(Pending {
                    job: f.job,
                    retried: true,
                });
            }
        }
        self.pool.failure(slot, now);
        if self.pool.disabled {
            self.drain_unavailable(out);
        }
    }
}

struct Inner {
    state: Mutex<State>,
    changed: Condvar,
    ids: Ids,
    deliver: Deliver,
    report: Report,
    config: HostConfig,
    exe: OnceLock<Option<PathBuf>>,
    job_object: Mutex<Option<OwnedHandle>>,
}

pub(super) struct Host {
    inner: Arc<Inner>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Host {
    pub fn new(config: HostConfig, deliver: Deliver, report: Report) -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State::default()),
                changed: Condvar::new(),
                ids: Ids::default(),
                deliver,
                report,
                config,
                exe: OnceLock::new(),
                job_object: Mutex::new(None),
            }),
        }
    }

    fn ensure_thread(&self, state: &mut State) {
        if state.thread_started {
            return;
        }
        state.thread_started = true;
        let inner = self.inner.clone();
        let spawned = std::thread::Builder::new()
            .name("oriel-thumbhost-pool".into())
            .spawn(move || pool_loop(&inner));
        if spawned.is_err() {
            state.pool.disabled = true;
        }
    }

    /// Queues a worker request. `Err(job)` = the worker route is unavailable for this job and
    /// the caller applies its fallback. Never blocks on I/O.
    pub fn submit(&self, job: Job) -> Result<(), Job> {
        let mut state = lock(&self.inner.state);
        if state.generations.get(&owner_of(job.generation)) != Some(&job.generation) {
            return Ok(()); // stale, including work popped before its owner was removed
        }
        if state.stopping
            || state.pool.disabled
            || self.inner.config.cache_dir.is_none()
            || state.folders.blocked(&job.request.path)
        {
            return Err(job);
        }
        if state.tracked(&job) {
            return Ok(()); // already pending / in flight
        }
        state.pending.push_back(Pending {
            job,
            retried: false,
        });
        self.ensure_thread(&mut state);
        if state.pool.disabled {
            let job = state.pending.pop_back().map(|p| p.job);
            return job.map_or(Ok(()), Err);
        }
        drop(state);
        self.inner.changed.notify_all();
        Ok(())
    }

    /// Drops pending requests outside the owner's current batch. A newer generation also
    /// cancels the owner's older in-flight ids with `cancel-batch`.
    pub fn replace(&self, generation: u64, keys: &HashSet<u64>) {
        lock(&self.inner.state).replace(generation, keys);
        self.inner.changed.notify_all();
    }

    pub fn retain_owners(&self, owners: &[u64]) {
        lock(&self.inner.state).retain_owners(owners);
        self.inner.changed.notify_all();
    }

    /// Starts one worker in the background if none is running (13 § 预热).
    pub fn prewarm(&self) {
        let mut state = lock(&self.inner.state);
        if state.stopping
            || state.pool.disabled
            || self.inner.config.cache_dir.is_none()
            || state.slots.iter().any(Option::is_some)
        {
            return;
        }
        state.prewarm = true;
        self.ensure_thread(&mut state);
        drop(state);
        self.inner.changed.notify_all();
    }

    pub fn pids(&self) -> Vec<u32> {
        lock(&self.inner.state)
            .slots
            .iter()
            .flatten()
            .map(|l| l.worker.pid)
            .collect()
    }

    pub fn disabled(&self) -> bool {
        lock(&self.inner.state).pool.disabled
    }

    /// Immediate cancellation: terminate workers and close the job handle
    /// (KILL_ON_JOB_CLOSE). No graceful pipe write or wait on a child/STA.
    pub fn shutdown(&self) {
        let mut state = lock(&self.inner.state);
        state.stopping = true;
        state.pending.clear();
        let workers: Vec<_> = state
            .slots
            .iter_mut()
            .filter_map(Option::take)
            .map(|l| l.worker)
            .collect();
        drop(state);
        self.inner.changed.notify_all();
        for worker in workers {
            worker.kill();
        }
        lock(&self.inner.job_object).take();
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn random_u128() -> u128 {
    // SAFETY: CoCreateGuid needs no apartment and writes only its return value.
    match unsafe { CoCreateGuid() } {
        Ok(g) => {
            (u128::from(g.data1) << 96)
                | (u128::from(g.data2) << 80)
                | (u128::from(g.data3) << 64)
                | u128::from(u64::from_be_bytes(g.data4))
        }
        Err(_) => {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            t.as_nanos() ^ (u128::from(std::process::id()) << 64)
        }
    }
}

enum SpawnError {
    /// Permanent for the session: missing executable or no job object.
    Disable(Error),
    Failed(Error),
}

/// Pure path order; an explicit override is resolved separately by the caller.
fn worker_candidates(dir: &std::path::Path) -> [PathBuf; 2] {
    let identity = oriel_core::identity::CURRENT;
    [
        dir.join(identity.thumbs_exe_name),
        dir.join(format!("{}-Thumbs.exe", identity.data_dir_name)),
    ]
}

#[cfg(test)]
mod resolver_tests {
    use super::*;
    #[test]
    fn queued_cancel_wakes_pool_even_without_pending_generation_jobs() {
        let mut state = State::default();
        state.cancels.push((0, 123, 1, 4));
        assert!(spawned_or_sent_progress(&state));
    }
    #[test]
    fn identity_worker_precedes_cargo_fallback() {
        let dir = std::path::Path::new("D:/app");
        let paths = worker_candidates(dir);
        assert_eq!(
            paths[0],
            dir.join(oriel_core::identity::CURRENT.thumbs_exe_name)
        );
        assert_eq!(
            paths[1],
            dir.join(format!(
                "{}-Thumbs.exe",
                oriel_core::identity::CURRENT.data_dir_name
            ))
        );
        assert_ne!(paths[0], paths[1]);
    }
}

impl Inner {
    fn exe(&self) -> Option<PathBuf> {
        self.exe
            .get_or_init(|| {
                if let Some(exe) = &self.config.worker_exe {
                    return exe.is_file().then(|| exe.clone());
                }
                let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
                worker_candidates(&dir).into_iter().find(|p| p.is_file())
            })
            .clone()
    }

    fn job_object(&self) -> Result<windows::Win32::Foundation::HANDLE, Error> {
        let mut slot = lock(&self.job_object);
        if let Some(job) = slot.as_ref() {
            return Ok(job.raw());
        }
        // SAFETY: anonymous job object; ownership moves into OwnedHandle immediately.
        let job = unsafe { OwnedHandle::new(CreateJobObjectW(None, None)?) }
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: live job handle and a correctly sized, initialized information structure.
        unsafe {
            SetInformationJobObject(
                job.raw(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
        }
        let raw = job.raw();
        *slot = Some(job);
        Ok(raw)
    }

    fn spawn(&self, slot: usize) -> Result<Worker, SpawnError> {
        let missing =
            || SpawnError::Disable(Error::from_hresult(ERROR_FILE_NOT_FOUND.to_hresult()));
        let exe = self.exe().ok_or_else(missing)?;
        let cache = self.config.cache_dir.clone().ok_or_else(missing)?;
        let job = self.job_object().map_err(SpawnError::Disable)?;
        let main_pid = std::process::id();
        let name = protocol::pipe_name(
            oriel_core::identity::CURRENT.data_dir_name,
            main_pid,
            slot,
            random_u128(),
        );
        let mut command = format!(
            "{} --pipe {} --cache {} --parent {main_pid}",
            protocol::quote_arg(&exe.to_string_lossy()),
            protocol::quote_arg(&name),
            protocol::quote_arg(&cache.to_string_lossy()),
        );
        if let Some(logs) = &self.config.logs_dir {
            command += &format!(" --logs {}", protocol::quote_arg(&logs.to_string_lossy()));
        }
        let mut command: Vec<u16> = command.encode_utf16().chain([0]).collect();
        let exe_w: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
        let dir_w: Option<Vec<u16>> = exe
            .parent()
            .map(|d| d.as_os_str().encode_wide().chain([0]).collect());
        // The worker joins the kill-on-close job inside CreateProcess (JOB_LIST): assigning
        // after a suspended creation left a window where a parent that died in between
        // leaked a worker suspended forever (it never ran its parent watch).
        let jobs = [job];
        let attrs = JobList::new(&jobs).map_err(SpawnError::Failed)?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.lpAttributeList = attrs.list;
        let mut info = PROCESS_INFORMATION::default();
        // SAFETY: nul-terminated buffers and the job list live across the call; the command
        // buffer is mutable as CreateProcessW requires; no handles are inherited; returned
        // handles are owned below.
        unsafe {
            CreateProcessW(
                PCWSTR(exe_w.as_ptr()),
                PWSTR(command.as_mut_ptr()),
                None,
                None,
                false,
                CREATE_SUSPENDED | CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
                None,
                dir_w
                    .as_ref()
                    .map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
                &startup.StartupInfo,
                &mut info,
            )
        }
        .map_err(SpawnError::Failed)?;
        drop(attrs);
        // SAFETY: CreateProcessW transferred ownership of both handles to us.
        let (process, thread) = unsafe {
            (
                OwnedHandle::new(info.hProcess),
                OwnedHandle::new(info.hThread),
            )
        };
        let process = process.ok_or_else(|| SpawnError::Failed(Error::from_hresult(E_FAIL)))?;
        // Created inside the job (deviation from 13's "assign after 100 ms", which left an
        // orphan window); the child can never run outside it.
        debug_assert!(
            in_job(job, &process),
            "thumbnail worker created outside its job"
        );
        if let Some(thread) = &thread {
            // SAFETY: owned primary thread handle of the suspended child.
            unsafe { ResumeThread(thread.raw()) };
        }
        drop(thread);
        let pipe = connect(&name, &process, info.dwProcessId).inspect_err(|_| {
            // SAFETY: owned process handle of a child that failed to connect.
            let _ = unsafe { TerminateProcess(process.raw(), 1) }; // Best effort cleanup.
        });
        let pipe = pipe.map_err(SpawnError::Failed)?;
        Ok(Worker {
            slot,
            pid: info.dwProcessId,
            process,
            pipe,
            write: Mutex::new(()),
        })
    }
}

/// The process belongs to the job (checked in debug builds right after creation).
fn in_job(job: windows::Win32::Foundation::HANDLE, process: &OwnedHandle) -> bool {
    let mut member = windows::Win32::Foundation::BOOL::default();
    // SAFETY: both handles are live; the out value is a local BOOL.
    unsafe { IsProcessInJob(process.raw(), job, &mut member) }.is_ok() && member.as_bool()
}

/// A one-entry `PROC_THREAD_ATTRIBUTE_JOB_LIST` attribute list.
struct JobList {
    list: LPPROC_THREAD_ATTRIBUTE_LIST,
    _storage: Vec<usize>,
}

impl JobList {
    fn new(jobs: &[windows::Win32::Foundation::HANDLE]) -> Result<Self, Error> {
        // SAFETY: aligned storage is pinned by its Vec allocation; the job slice lives through
        // CreateProcess at the caller.
        unsafe {
            let mut size = 0;
            let _ = InitializeProcThreadAttributeList(
                LPPROC_THREAD_ATTRIBUTE_LIST::default(),
                1,
                0,
                &mut size,
            );
            let mut storage = vec![0_usize; size.div_ceil(size_of::<usize>())];
            let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast());
            InitializeProcThreadAttributeList(list, 1, 0, &mut size)?;
            let attrs = Self {
                list,
                _storage: storage,
            };
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                Some(jobs.as_ptr().cast()),
                size_of_val(jobs),
                None,
                None,
            )?;
            Ok(attrs)
        }
    }
}

impl Drop for JobList {
    fn drop(&mut self) {
        // SAFETY: this initialized list is backed by live storage until Drop returns.
        unsafe { DeleteProcThreadAttributeList(self.list) };
    }
}

/// Connects within 5 s, failing immediately if the child exits (13: "进程即死" detection), and
/// verifies that the pipe server is our child (defense against a squatted pipe name).
fn connect(name: &str, process: &OwnedHandle, pid: u32) -> Result<Pipe, Error> {
    let path = HSTRING::from(format!(r"\\.\pipe\{name}"));
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    loop {
        // SAFETY: owned process handle; zero timeout polls its state.
        if unsafe { WaitForSingleObject(process.raw(), 0) } == WAIT_OBJECT_0 {
            return Err(Error::new(
                E_FAIL,
                "thumbnail worker exited during start-up",
            ));
        }
        // SAFETY: valid pipe path; identification-level SQOS stops the worker impersonating us.
        let opened = unsafe {
            CreateFileW(
                &path,
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                None,
            )
        };
        match opened {
            Ok(handle) => {
                // SAFETY: freshly opened handle owned from here on.
                let handle = unsafe { OwnedHandle::new(handle) }
                    .ok_or_else(|| Error::from_hresult(E_FAIL))?;
                let mut server = 0u32;
                // SAFETY: live pipe handle and output pointer.
                unsafe { GetNamedPipeServerProcessId(handle.raw(), &mut server)? };
                if server != pid {
                    return Err(Error::new(E_ACCESSDENIED, "pipe server is not the worker"));
                }
                return Ok(Pipe::new(handle));
            }
            Err(e)
                if e.code() == ERROR_FILE_NOT_FOUND.to_hresult()
                    || e.code() == ERROR_PIPE_BUSY.to_hresult() =>
            {
                if Instant::now() >= deadline {
                    return Err(Error::new(
                        e.code(),
                        "thumbnail worker pipe connect timed out",
                    ));
                }
                // SAFETY: owned process handle; returns early if the child exits.
                let _ = unsafe { WaitForSingleObject(process.raw(), 10) }; // Pacing only.
            }
            Err(e) => return Err(e),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Pool thread and reader threads

fn gen_message(id: u64, job: &Job, cache_path: &Path) -> Message {
    Message::Gen(Gen {
        id,
        path: job.request.path.to_string_lossy().into_owned(),
        size: job.size.pixels() as i32,
        mode: "SingleItem".into(),
        is_cloud_only: super::logic::cloud(job.request.attributes),
        apply_exif: true,
        theme: "Default".into(),
        dpi: 96,
        cache_path: cache_path.to_string_lossy().into_owned(),
        file_size: job.request.file_size,
        mtime: job.request.modified,
    })
}

fn entry_path(cache_dir: &Path, job: &Job) -> PathBuf {
    super::disk::entry_path(cache_dir, &job.cache_key)
}

fn pool_loop(inner: &Arc<Inner>) {
    let Some(cache_dir) = inner.config.cache_dir.clone() else {
        return;
    };
    let mut state = lock(&inner.state);
    loop {
        if state.stopping {
            return;
        }
        let now = Instant::now();
        let mut out: Vec<Delivery> = Vec::new();
        let mut sends: Vec<(Arc<Worker>, Message)> = std::mem::take(&mut state.cancels)
            .into_iter()
            .filter_map(|(slot, pid, min_id, max_id)| {
                let live = state.slots[slot].as_ref()?;
                (live.worker.pid == pid)
                    .then(|| (live.worker.clone(), Message::CancelBatch { min_id, max_id }))
            })
            .collect();
        let mut reports: Vec<(usize, Error)> = Vec::new();

        // 1. Timeouts: kill the worker and count the folder failure. The timed-out request
        //    fails without a retry (one hanging file must not cost two worker kills); the
        //    worker's other in-flight requests are retried once.
        for slot in 0..SLOTS {
            let Some(live) = state.slots[slot].as_mut() else {
                continue;
            };
            let mut expired: Vec<PathBuf> = Vec::new();
            for f in live.inflight.values_mut().filter(|f| now >= f.deadline) {
                f.retried = true;
                expired.push(f.job.request.path.clone());
            }
            if !expired.is_empty() {
                for path in &expired {
                    state.folders.fail(path);
                }
                state.fail_worker(slot, now, &mut out);
                reports.push((
                    slot,
                    Error::new(E_FAIL, "thumbnail worker request timed out"),
                ));
            }
        }

        // 2. Dispatch to live workers with capacity.
        while !state.pending.is_empty() {
            let capacity: [bool; SLOTS] = std::array::from_fn(|s| {
                state.slots[s]
                    .as_ref()
                    .is_some_and(|l| l.inflight.len() < MAX_INFLIGHT)
            });
            let Some(slot) = state.pool.pick_live(capacity) else {
                break;
            };
            let Some(p) = state.pending.pop_front() else {
                break;
            };
            if state.folders.blocked(&p.job.request.path) {
                out.push((p.job, WorkerOutcome::Unavailable));
                continue;
            }
            let id = inner.ids.next();
            let message = gen_message(id, &p.job, &entry_path(&cache_dir, &p.job));
            let Some(live) = state.slots[slot].as_mut() else {
                break;
            };
            let timeout = if live.warm {
                WARM_TIMEOUT
            } else {
                COLD_TIMEOUT
            };
            live.inflight.insert(
                id,
                InFlight {
                    job: p.job,
                    deadline: now + timeout,
                    retried: p.retried,
                },
            );
            sends.push((live.worker.clone(), message));
        }

        // 3. Spawn when work cannot be placed (or for prewarm) and a slot is free.
        let occupied = state.occupied();
        let live_count = occupied.iter().filter(|&&o| o).count();
        let wants_worker =
            (!state.pending.is_empty() && live_count < SLOTS) || (state.prewarm && live_count == 0);
        if live_count > 0 {
            state.prewarm = false;
        }
        let spawn_slot = if wants_worker {
            state.pool.spawn_slot(now, occupied)
        } else {
            None
        };
        if state.pool.disabled {
            state.drain_unavailable(&mut out);
        }

        // Run I/O and callbacks without the lock.
        drop(state);
        let mut write_failures = Vec::new();
        for (worker, message) in sends {
            if worker.send(&message).is_err() {
                write_failures.push(worker);
            }
        }
        for (job, outcome) in out {
            (inner.deliver)(job, outcome);
        }
        for (slot, error) in reports.drain(..) {
            (inner.report)(slot, error);
        }
        let spawned = spawn_slot.map(|slot| (slot, inner.spawn(slot)));
        state = lock(&inner.state);
        let mut out = Vec::new();
        for worker in write_failures {
            if state.slots[worker.slot]
                .as_ref()
                .is_some_and(|l| Arc::ptr_eq(&l.worker, &worker))
            {
                state.fail_worker(worker.slot, Instant::now(), &mut out);
            }
        }
        if let Some((slot, result)) = spawned {
            match result {
                Ok(worker) if !state.stopping => {
                    let worker = Arc::new(worker);
                    let reader = worker.clone();
                    let reader_inner = inner.clone();
                    let started = std::thread::Builder::new()
                        .name(format!("oriel-thumbhost-read-{slot}"))
                        .spawn(move || read_loop(&reader_inner, &reader));
                    if started.is_ok() {
                        state.slots[slot] = Some(Live {
                            worker,
                            warm: false,
                            inflight: HashMap::new(),
                        });
                        state.prewarm = false;
                    } else {
                        worker.kill();
                        state.pool.failure(slot, Instant::now());
                    }
                }
                Ok(worker) => worker.kill(),
                Err(SpawnError::Disable(error)) => {
                    state.pool.disabled = true;
                    reports.push((slot, error));
                }
                Err(SpawnError::Failed(error)) => {
                    state.pool.failure(slot, Instant::now());
                    reports.push((slot, error));
                }
            }
            if state.pool.disabled {
                state.drain_unavailable(&mut out);
                state.prewarm = false;
            }
        }
        if !out.is_empty() || !reports.is_empty() {
            drop(state);
            for (job, outcome) in out {
                (inner.deliver)(job, outcome);
            }
            for (slot, error) in reports {
                (inner.report)(slot, error);
            }
            state = lock(&inner.state);
            continue;
        }
        if spawned_or_sent_progress(&state) {
            continue;
        }
        // 4. Sleep: tick while requests are in flight; otherwise until the next back-off ends
        //    or something changes.
        let busy = state.slots.iter().flatten().any(|l| !l.inflight.is_empty());
        let waiting = !state.pending.is_empty() || state.prewarm;
        let retry = state.pool.next_retry(state.occupied());
        let timeout = if busy {
            Some(TICK)
        } else if waiting {
            retry.map(|t| {
                t.saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(1))
            })
        } else {
            None
        };
        state = match timeout {
            Some(t) => {
                inner
                    .changed
                    .wait_timeout(state, t)
                    .unwrap_or_else(|p| p.into_inner())
                    .0
            }
            None => inner.changed.wait(state).unwrap_or_else(|p| p.into_inner()),
        };
    }
}

/// True when pending work could be dispatched right away (a worker has capacity).
fn spawned_or_sent_progress(state: &State) -> bool {
    !state.cancels.is_empty()
        || (!state.pending.is_empty()
            && state
                .slots
                .iter()
                .flatten()
                .any(|l| l.inflight.len() < MAX_INFLIGHT))
}

fn read_loop(inner: &Arc<Inner>, worker: &Arc<Worker>) {
    let mut reader = LineReader::default();
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        let n = match worker.pipe.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        for event in reader.push(&buffer[..n]) {
            let LineEvent::Line(line) = event else {
                continue; // oversized / invalid UTF-8: skipped, connection kept (13)
            };
            match protocol::decode(&line) {
                Ok(Some(Message::Ok { id, .. })) => complete(inner, worker, id, None),
                Ok(Some(Message::Err { id, error, .. })) => {
                    complete(inner, worker, id, Some(ErrorCode::parse(&error)))
                }
                _ => {} // pong / unknown / unparsable lines are ignored (13)
            }
        }
    }
    // Disconnected (EOF, crash, kill or shutdown).
    let mut state = lock(&inner.state);
    let mut out = Vec::new();
    let ours = state.slots[worker.slot]
        .as_ref()
        .is_some_and(|l| Arc::ptr_eq(&l.worker, worker));
    let failed = ours && !state.stopping;
    if failed {
        state.fail_worker(worker.slot, Instant::now(), &mut out);
    }
    drop(state);
    inner.changed.notify_all();
    if failed {
        (inner.report)(
            worker.slot,
            Error::new(E_FAIL, "thumbnail worker disconnected"),
        );
    }
    for (job, outcome) in out {
        (inner.deliver)(job, outcome);
    }
}

fn complete(inner: &Arc<Inner>, worker: &Arc<Worker>, id: u64, error: Option<ErrorCode>) {
    let mut state = lock(&inner.state);
    let slot = worker.slot;
    let Some(live) = state.slots[slot]
        .as_mut()
        .filter(|l| Arc::ptr_eq(&l.worker, worker))
    else {
        return;
    };
    let Some(f) = live.inflight.remove(&id) else {
        return; // cancelled / timed out / stale
    };
    let outcome = match error {
        None => {
            live.warm = true;
            state.pool.success(slot);
            state.folders.clear(&f.job.request.path);
            WorkerOutcome::Ok
        }
        Some(ErrorCode::NoThumbnail) => WorkerOutcome::NoThumbnail,
        Some(code) => {
            state.folders.fail(&f.job.request.path);
            if code.retryable() && !f.retried {
                state.pending.push_front(Pending {
                    job: f.job,
                    retried: true,
                });
                drop(state);
                inner.changed.notify_all();
                return;
            }
            WorkerOutcome::Failed
        }
    };
    drop(state);
    inner.changed.notify_all();
    (inner.deliver)(f.job, outcome);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thumbs::{ThumbPriority, ThumbRequest, ThumbSize};

    /// M9.13 regression (same gap as the PdfHost orphans): a worker created suspended is
    /// already inside the kill-on-close job, so the main process going away (its job handle
    /// closing) ends the worker even if it never ran.
    #[test]
    fn suspended_worker_is_in_the_job_and_dies_with_the_job_handle() {
        // SAFETY: anonymous job object, owned immediately.
        let job = unsafe { OwnedHandle::new(CreateJobObjectW(None, None).unwrap()) }.unwrap();
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: live job handle and a correctly sized information structure.
        unsafe {
            SetInformationJobObject(
                job.raw(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .unwrap();
        }
        let jobs = [job.raw()];
        let attrs = JobList::new(&jobs).unwrap();
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.lpAttributeList = attrs.list;
        // The worker never runs: any executable works, this test binary is at hand.
        let exe = std::env::current_exe().unwrap();
        let image: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
        let mut command: Vec<u16> = format!("\"{}\" --list", exe.display())
            .encode_utf16()
            .chain([0])
            .collect();
        let mut info = PROCESS_INFORMATION::default();
        // SAFETY: live buffers and job list; the returned handles are owned below.
        unsafe {
            CreateProcessW(
                PCWSTR(image.as_ptr()),
                PWSTR(command.as_mut_ptr()),
                None,
                None,
                false,
                CREATE_SUSPENDED | CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
                None,
                PCWSTR::null(),
                &startup.StartupInfo,
                &mut info,
            )
            .unwrap();
        }
        // SAFETY: CreateProcessW transferred ownership of both handles.
        let process = unsafe { OwnedHandle::new(info.hProcess) }.unwrap();
        let _thread = unsafe { OwnedHandle::new(info.hThread) };
        assert!(in_job(job.raw(), &process), "created outside the job");
        drop(job);
        // SAFETY: live process handle.
        let wait = unsafe { WaitForSingleObject(process.raw(), 5000) };
        assert_eq!(wait, WAIT_OBJECT_0, "suspended worker outlived its job");
    }

    fn job(generation: u64, key: u64) -> Job {
        Job {
            generation,
            size: ThumbSize::for_pixels(96),
            request: ThumbRequest {
                key,
                path: "movie.mp4".into(),
                file_size: 1,
                modified: 0,
                attributes: 0,
                priority: ThumbPriority::Visible,
            },
            cache_key: [0; 20],
            no_worker: false,
            started: Instant::now(),
        }
    }

    fn live(slot: usize, pid: u32, jobs: &[(u64, u64)]) -> Live {
        fn event() -> OwnedHandle {
            use windows::Win32::System::Threading::CreateEventW;

            // SAFETY: anonymous event with no security attributes, transferred to OwnedHandle.
            unsafe { OwnedHandle::new(CreateEventW(None, true, false, None).unwrap()).unwrap() }
        }

        Live {
            // Stand-ins for the handles. These tests only mutate State and never use worker I/O.
            worker: Arc::new(Worker {
                slot,
                pid,
                process: event(),
                pipe: Pipe::new(event()),
                write: Mutex::new(()),
            }),
            warm: true,
            inflight: jobs
                .iter()
                .map(|&(id, generation)| {
                    (
                        id,
                        InFlight {
                            job: job(generation, id),
                            deadline: Instant::now() + WARM_TIMEOUT,
                            retried: false,
                        },
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn replace_cancels_only_stale_runs_of_the_owner() {
        let a = (2 << crate::OWNER_SHIFT) | 3;
        let b = (1 << crate::OWNER_SHIFT) | 7;
        let mut state = State::default();
        state.replace(a, &HashSet::new());
        state.replace(b, &HashSet::new());
        state.slots[0] = Some(live(0, 123, &[(5, a), (2, a), (3, b), (4, a), (1, a)]));
        state.slots[1] = Some(live(1, 456, &[(6, a), (9, a), (10, b)]));
        for (generation, key) in [(b, 11), (a, 12), (b, 13), (a + 1, 14), (a + 1, 15)] {
            state.pending.push_back(Pending {
                job: job(generation, key),
                retried: false,
            });
        }

        state.replace(a + 1, &HashSet::from([12, 14]));
        state.replace(a, &HashSet::new());

        assert_eq!(
            state.cancels,
            [(0, 123, 1, 2), (0, 123, 4, 5), (1, 456, 6, 9)]
        );
        let slot_0 = state.slots[0].as_ref().unwrap();
        let slot_1 = state.slots[1].as_ref().unwrap();
        assert_eq!(slot_0.inflight.keys().copied().collect::<Vec<_>>(), [3]);
        assert_eq!(slot_1.inflight.keys().copied().collect::<Vec<_>>(), [10]);
        let pending: Vec<_> = state.pending.iter().map(|p| p.job.request.key).collect();
        assert_eq!(pending, [11, 13, 14]);
        assert_eq!(state.generations, HashMap::from([(1, b), (2, a + 1)]));

        state.replace(b, &HashSet::from([13]));
        let pending: Vec<_> = state.pending.iter().map(|p| p.job.request.key).collect();
        assert_eq!(pending, [13, 14]);
        assert_eq!(state.cancels.len(), 3);
        assert!(state.slots[0].as_ref().unwrap().inflight.contains_key(&3));
    }

    #[test]
    fn retain_owners_cancels_exact_runs_and_forgets_generations() {
        let a = (1 << crate::OWNER_SHIFT) | 3;
        let b = (2 << crate::OWNER_SHIFT) | 7;
        let mut state = State::default();
        state.replace(a, &HashSet::new());
        state.replace(b, &HashSet::new());
        state.slots[0] = Some(live(0, 123, &[(7, a), (9, b), (11, a)]));
        for (generation, key) in [(b, 12), (a, 13), (b, 14)] {
            state.pending.push_back(Pending {
                job: job(generation, key),
                retried: false,
            });
        }

        state.retain_owners(&[2]);

        assert_eq!(state.cancels, [(0, 123, 7, 7), (0, 123, 11, 11)]);
        let slot_0 = state.slots[0].as_ref().unwrap();
        assert_eq!(slot_0.inflight.keys().copied().collect::<Vec<_>>(), [9]);
        let pending: Vec<_> = state.pending.iter().map(|p| p.job.request.key).collect();
        assert_eq!(pending, [12, 14]);
        assert_eq!(state.generations, HashMap::from([(2, b)]));
        state.replace(a - 1, &HashSet::new());
        assert_eq!(state.generations.get(&1), Some(&(a - 1)));

        state.retain_owners(&[]);
        assert_eq!(state.cancels.last(), Some(&(0, 123, 9, 9)));
        assert!(state.slots[0].as_ref().unwrap().inflight.is_empty());
        assert!(state.pending.is_empty());
        assert!(state.generations.is_empty());
    }

    #[test]
    fn submit_drops_late_jobs_for_retired_owners() {
        let host = Host::new(
            HostConfig {
                worker_exe: None,
                cache_dir: None,
                logs_dir: None,
            },
            Arc::new(|_, _| {}),
            Arc::new(|_, _| {}),
        );
        let a = (1 << crate::OWNER_SHIFT) | 3;
        let b = (2 << crate::OWNER_SHIFT) | 7;
        host.replace(a, &HashSet::new());
        host.replace(b, &HashSet::new());
        host.retain_owners(&[2]);

        assert!(host.submit(job(a, 1)).is_ok());
        assert!(host.submit(job(b - 1, 2)).is_ok());
        assert!(host.submit(job(b, 3)).is_err()); // Current job takes the unavailable route.
    }

    #[test]
    fn backoff_1_3_10_and_disable_after_three_session_failures() {
        let t0 = Instant::now();
        let mut p = PoolState::default();
        assert_eq!(p.spawn_slot(t0, [false; SLOTS]), Some(0));
        p.failure(0, t0);
        assert_eq!(p.retry_at[0], Some(t0 + Duration::from_secs(1)));
        // Slot 0 in back-off: slot 1 is chosen; slot 0 again once the back-off ended.
        assert_eq!(p.spawn_slot(t0, [false; SLOTS]), Some(1));
        assert_eq!(
            p.spawn_slot(t0 + Duration::from_millis(999), [false, true]),
            None
        );
        assert_eq!(
            p.next_retry([false, true]),
            Some(t0 + Duration::from_secs(1))
        );
        assert_eq!(
            p.spawn_slot(t0 + Duration::from_secs(1), [false, true]),
            Some(0)
        );
        p.failure(0, t0);
        assert_eq!(p.retry_at[0], Some(t0 + Duration::from_secs(3)));
        assert!(!p.disabled);
        // Success resets the slot but not the session count.
        p.success(0);
        assert_eq!((p.failures[0], p.retry_at[0]), (0, None));
        p.failure(1, t0);
        assert!(
            p.disabled,
            "third session failure disables the worker route"
        );
        assert_eq!(
            p.spawn_slot(t0 + Duration::from_secs(60), [false; SLOTS]),
            None
        );
        let mut q = PoolState::default();
        for n in 1..=3 {
            q.failure(0, t0);
            assert_eq!(q.retry_at[0], Some(t0 + PoolState::backoff(n)));
        }
        assert_eq!(PoolState::backoff(3), Duration::from_secs(10));
        assert_eq!(PoolState::backoff(9), Duration::from_secs(10));
    }

    #[test]
    fn round_robin_wraps_over_live_workers() {
        let mut p = PoolState::default();
        let picks: Vec<_> = (0..5).map(|_| p.pick_live([true, true])).collect();
        assert_eq!(picks, [Some(0), Some(1), Some(0), Some(1), Some(0)]);
        assert_eq!(p.pick_live([false, true]), Some(1));
        assert_eq!(p.pick_live([false, true]), Some(1));
        assert_eq!(p.pick_live([false, false]), None);
        let mut p = PoolState::default();
        assert_eq!(p.spawn_slot(Instant::now(), [true, false]), Some(1));
        assert_eq!(p.spawn_slot(Instant::now(), [true, true]), None);
    }

    #[test]
    fn folder_fallback_after_three_failures_case_insensitive() {
        let mut f = FolderFailures::default();
        let a = Path::new("D:\\Videos\\a.mp4");
        for _ in 0..2 {
            f.fail(a);
        }
        assert!(!f.blocked(Path::new("d:/videos/b.MKV")));
        f.fail(Path::new("d:/VIDEOS/c.mov"));
        assert!(f.blocked(Path::new("D:\\Videos\\z.mp4")));
        assert!(!f.blocked(Path::new("D:\\Other\\z.mp4")));
        f.clear(a);
        assert!(!f.blocked(a));
    }

    #[test]
    fn ids_start_at_one_and_increase() {
        let ids = Ids::default();
        assert_eq!((ids.next(), ids.next(), ids.next()), (1, 2, 3));
    }
}
