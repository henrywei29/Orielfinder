//! Background folder sizes for the Details Size column (spec 13 "FolderSizeService",
//! 03 §5.6): two workers, recursion depth 8 (level 8 and below count 0), directory
//! links and cloud-only entries skipped, inaccessible children ignored, no sizes for
//! server roots or their shares. Results are cached per path (failure = -1) and
//! handed to the UI through `take_results` after a payload-free `notify` wake.
use crate::{enumerate::scan, path::wide_path, CancellationToken, FsError};
use oriel_core::cloud::{local_entry, local_path};
use std::{
    collections::{HashMap, VecDeque},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard},
};

pub const CONCURRENCY: usize = 2;
pub const MAX_DEPTH: u32 = 8;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

#[test]
fn folder_size_includes_local_cloud_entries_but_not_links_or_recall() {
    for tag in [0x9000_301a, 0x9000_701a] {
        assert!(local_entry(0x431, tag));
        assert!(local_entry(0x420, tag));
        assert!(!local_entry(0x1431, tag));
        assert!(!local_entry(0x400420, tag));
    }
    for tag in [0, 0xa000_0003, 0xa000_000c] {
        assert!(!local_entry(0x410, tag));
    }
}

/// Recursive size in bytes. `depth` levels below `path` are counted (the folder
/// itself is level 0); deeper levels count 0. Errors below the root are ignored.
pub fn folder_size(
    path: &Path,
    max_depth: u32,
    cancel: &CancellationToken,
) -> Result<u64, FsError> {
    use std::os::windows::fs::MetadataExt;
    if oriel_core::location::VirtualLocation::from_path(path).is_some() {
        return Err(FsError::from_win32(50, false));
    }
    let attributes = std::fs::symlink_metadata(path)
        .map_err(|e| FsError::from_win32(e.raw_os_error().unwrap_or(1) as u32, false))?
        .file_attributes();
    if !local_path(attributes, || wide_path(path).ok()) {
        return Ok(0);
    }
    fn walk(path: &Path, depth: u32, max: u32, cancel: &CancellationToken) -> Result<u64, FsError> {
        if depth >= max {
            return Ok(0);
        }
        let mut total = 0u64;
        let mut folders = Vec::new();
        scan(path, true, cancel, |name, data| {
            let attributes = data.dwFileAttributes;
            if !local_entry(attributes, data.dwReserved0) {
                return;
            }
            if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                folders.push(path.join(String::from_utf16_lossy(name)));
            } else {
                let size = (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow);
                total = total.saturating_add(size);
            }
        })?;
        for folder in folders {
            if cancel.is_cancelled() {
                break;
            }
            // Access denied / vanished children are ignored (spec 13).
            total = total.saturating_add(walk(&folder, depth + 1, max, cancel).unwrap_or(0));
        }
        Ok(total)
    }
    walk(path, 0, max_depth, cancel)
}

/// `\\server` and `\\server\share` (also `\\?\UNC\…`): never calculated, so a
/// server listing does not start a full SMB recursion per share.
pub fn skips_size(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let rest = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        rest
    } else if let Some(rest) = text.strip_prefix(r"\\").filter(|r| !r.starts_with(r"?\")) {
        rest
    } else {
        return false;
    };
    rest.split(['\\', '/']).filter(|s| !s.is_empty()).count() <= 2
}

fn key(path: &Path) -> Vec<u16> {
    let mut units: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .map(|c| if c == 47 { 92 } else { c })
        .collect();
    while units.len() > 3 && units.last() == Some(&92) {
        units.pop();
    }
    crate::fold_name(&units)
}

const MAX_CACHE_ENTRIES: usize = 8_192;

#[derive(Default)]
struct State {
    cache: HashMap<Vec<u16>, (i64, u64)>,
    stamp: u64,
    queue: VecDeque<(Vec<u16>, PathBuf)>,
    running: HashMap<Vec<u16>, CancellationToken>,
    done: Vec<(PathBuf, i64)>,
    workers: usize,
    stop: bool,
}
impl State {
    fn cached(&mut self, key: &[u16]) -> Option<i64> {
        let (bytes, touched) = self.cache.get_mut(key)?;
        self.stamp += 1;
        *touched = self.stamp;
        Some(*bytes)
    }
    fn insert(&mut self, key: Vec<u16>, bytes: i64) {
        self.stamp += 1;
        self.cache.insert(key, (bytes, self.stamp));
        if self.cache.len() > MAX_CACHE_ENTRIES {
            let mut stamps: Vec<_> = self.cache.values().map(|&(_, stamp)| stamp).collect();
            let discard = stamps.len() - MAX_CACHE_ENTRIES * 3 / 4;
            let cutoff = *stamps.select_nth_unstable(discard).1;
            self.cache.retain(|_, (_, stamp)| *stamp >= cutoff);
        }
    }
}
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    notify: Box<dyn Fn() + Send + Sync>,
    max_depth: u32,
}
impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// One per process (UI thread owner); cheap to clone.
#[derive(Clone)]
pub struct FolderSizes(Arc<Shared>);
impl FolderSizes {
    pub fn new(notify: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with_depth(MAX_DEPTH, notify)
    }
    pub fn with_depth(max_depth: u32, notify: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(Shared {
            state: Mutex::default(),
            wake: Condvar::new(),
            notify: Box::new(notify),
            max_depth,
        }))
    }
    /// Cached bytes, or -1 when the calculation failed (shown empty).
    pub fn cached(&self, path: &Path) -> Option<i64> {
        self.0.lock().cached(&key(path))
    }
    /// Queues a calculation unless cached, queued, running or a server / share.
    /// Returns true when a new calculation was queued.
    pub fn request(&self, path: &Path) -> bool {
        if skips_size(path) {
            return false;
        }
        let k = key(path);
        let mut state = self.0.lock();
        if state.stop
            || state.cached(&k).is_some()
            || state.running.contains_key(&k)
            || state.queue.iter().any(|(q, _)| *q == k)
        {
            return false;
        }
        state.queue.push_back((k, path.to_path_buf()));
        if state.workers < CONCURRENCY && state.workers < state.queue.len() + state.running.len() {
            state.workers += 1;
            let shared = self.0.clone();
            let spawned = std::thread::Builder::new()
                .name("folder-size".into())
                .spawn(move || worker(shared));
            if spawned.is_err() {
                state.workers -= 1;
            }
        }
        drop(state);
        self.0.wake.notify_one();
        true
    }
    /// Row unload: drops queued requests whose path `keep` rejects (running
    /// calculations finish and are cached, as in the legacy service).
    pub fn retain_queued(&self, keep: impl Fn(&Path) -> bool) {
        self.0.lock().queue.retain(|(_, p)| keep(p));
    }
    /// Navigation: drops the queue and cancels running calculations (not cached).
    pub fn cancel_all(&self) {
        let mut state = self.0.lock();
        state.queue.clear();
        for token in state.running.values() {
            token.cancel();
        }
    }
    /// The folder changed (watcher / refresh): the next request recalculates.
    pub fn invalidate(&self, path: &Path) {
        self.0.lock().cache.remove(&key(path));
    }
    /// Completed results since the last call (UI thread).
    pub fn take_results(&self) -> Vec<(PathBuf, i64)> {
        std::mem::take(&mut self.0.lock().done)
    }
    pub fn pending(&self) -> usize {
        let state = self.0.lock();
        state.queue.len() + state.running.len()
    }
    /// Stops the workers (running calculations are cancelled, nothing joins).
    pub fn shutdown(&self) {
        self.cancel_all();
        self.0.lock().stop = true;
        self.0.wake.notify_all();
    }
}

fn worker(shared: Arc<Shared>) {
    crate::lower_worker_priority();
    loop {
        let (k, path, token) = {
            let mut state = shared.lock();
            loop {
                if state.stop {
                    state.workers -= 1;
                    return;
                }
                if let Some((k, path)) = state.queue.pop_front() {
                    let token = CancellationToken::default();
                    state.running.insert(k.clone(), token.clone());
                    break (k, path, token);
                }
                state = shared.wake.wait(state).unwrap_or_else(|e| e.into_inner());
            }
        };
        let result = folder_size(&path, shared.max_depth, &token);
        let notify = {
            let mut state = shared.lock();
            state.running.remove(&k);
            if token.is_cancelled() {
                false
            } else {
                let bytes = result.map_or(-1, |b| i64::try_from(b).unwrap_or(i64::MAX));
                state.insert(k, bytes);
                state.done.push((path, bytes));
                true
            }
        };
        if notify {
            (shared.notify)();
        }
    }
}

#[test]
fn folder_size_cache_evicts_when_over_limit() {
    let mut state = State::default();
    for i in 0..MAX_CACHE_ENTRIES {
        state.insert(vec![i as u16], i as i64);
    }
    assert_eq!(state.cached(&[0]), Some(0));
    state.insert(vec![u16::MAX], -1);
    assert_eq!(state.cache.len(), MAX_CACHE_ENTRIES * 3 / 4);
    assert_eq!(state.cached(&[0]), Some(0));
    assert_eq!(state.cached(&[1]), None);
    assert_eq!(state.cached(&[u16::MAX]), Some(-1));
}

#[test]
fn folder_size_worker_runs_below_normal_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, GetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };

    let (tx, rx) = std::sync::mpsc::channel();
    let service = FolderSizes::new(move || {
        // SAFETY: the callback runs on the worker and reads its pseudo-handle.
        let priority = unsafe { GetThreadPriority(GetCurrentThread()) };
        let _ = tx.send(priority);
    });
    // An invalid path still completes a request and invokes the worker's callback.
    assert!(service.request(Path::new(r"?:\oriel-folder-size-priority")));
    let priority = rx.recv_timeout(std::time::Duration::from_secs(5));
    service.shutdown();
    assert_eq!(priority.unwrap(), THREAD_PRIORITY_BELOW_NORMAL.0);
}
