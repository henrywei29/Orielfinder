//! Recursive, bounded streaming enumeration. No UI/COM, no joins (including Drop).
//! A directory is scheduled only after its own entry has reached the channel.
use crate::{cloud::is_link_to_folder, path::wide_path, should_hide, CancellationToken};
use oriel_search::{LocalDateTime, PreparedName};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError},
        Arc, Condvar, Mutex,
    },
    thread::JoinHandle,
    time::Duration,
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{FILETIME, HANDLE, SYSTEMTIME},
        Storage::FileSystem::{
            FileTimeToLocalFileTime, FindClose, FindExInfoBasic, FindExSearchNameMatch,
            FindFirstFileExW, FindNextFileW, FILE_ATTRIBUTE_DIRECTORY, FIND_FIRST_EX_LARGE_FETCH,
            WIN32_FIND_DATAW,
        },
        System::Time::FileTimeToSystemTime,
    },
};

pub const CORPUS_CAP: usize = 1_000_000;
pub const BATCH_SIZE: usize = 200;
const WORKERS: usize = 4;
const CHANNEL_BATCHES: usize = 8;

pub struct WalkEntry {
    pub id: usize,
    pub parent: Option<usize>,
    pub name: PreparedName,
    pub attributes: u32,
    pub size: u64,
    pub modified: Option<LocalDateTime>,
    pub modified_ticks: u64,
}
pub enum WalkEvent {
    Batch(Vec<WalkEntry>),
    Done { entries: usize, capped: bool },
}
pub struct Walk {
    pub events: WalkEvents,
    cancel: CancellationToken,
    shared: Arc<Shared>,
    completion: WalkCompletion,
}
/// Retains detached thread handles solely for nonblocking completion checks.
#[derive(Clone)]
pub struct WalkCompletion(Arc<Vec<JoinHandle<()>>>);
impl WalkCompletion {
    pub fn is_finished(&self) -> bool {
        self.0.iter().all(JoinHandle::is_finished)
    }
}
pub struct WalkEvents {
    receiver: Receiver<WalkEvent>,
    shared: Arc<Shared>,
}
impl WalkEvents {
    pub fn try_recv(&self) -> Result<WalkEvent, TryRecvError> {
        // Pair this lock with send's full-channel wait to avoid a lost space wake.
        let _guard = self
            .shared
            .space_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let event = self.receiver.try_recv();
        if event.is_ok() {
            self.shared.space.notify_all();
        }
        event
    }
    pub fn recv_timeout(&self, timeout: Duration) -> Result<WalkEvent, RecvTimeoutError> {
        let event = self.receiver.recv_timeout(timeout);
        if event.is_ok() {
            let _guard = self
                .shared
                .space_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.shared.space.notify_all();
        }
        event
    }
}
impl Walk {
    pub fn start(root: PathBuf, show_hidden: bool) -> std::io::Result<Self> {
        Self::with_limit(root, show_hidden, CORPUS_CAP)
    }
    /// A smaller limit is useful for callers measuring corpus-cap behaviour.
    pub fn with_limit(root: PathBuf, show_hidden: bool, limit: usize) -> std::io::Result<Self> {
        Self::with_cancel(root, show_hidden, limit, CancellationToken::default())
    }
    pub fn with_cancel(
        root: PathBuf,
        show_hidden: bool,
        limit: usize,
        cancel: CancellationToken,
    ) -> std::io::Result<Self> {
        Self::spawn(root, show_hidden, limit, cancel, None)
    }
    /// One coalesced wake channel for owner requests and newly enqueued walk data.
    pub fn with_wake(
        root: PathBuf,
        show_hidden: bool,
        limit: usize,
        cancel: CancellationToken,
        wake: SyncSender<()>,
    ) -> std::io::Result<Self> {
        Self::spawn(root, show_hidden, limit, cancel, Some(wake))
    }
    fn spawn(
        root: PathBuf,
        show_hidden: bool,
        limit: usize,
        cancel: CancellationToken,
        wake: Option<SyncSender<()>>,
    ) -> std::io::Result<Self> {
        let (tx, events) = mpsc::sync_channel(CHANNEL_BATCHES);
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue {
                dirs: VecDeque::from([Directory {
                    path: root,
                    parent: None,
                }]),
                outstanding: 1,
                started: false,
            }),
            ready: Condvar::new(),
            count: AtomicUsize::new(0),
            alive: AtomicUsize::new(0),
            capped: AtomicBool::new(false),
            limit: limit.min(CORPUS_CAP),
            space: Condvar::new(),
            space_lock: Mutex::new(()),
            wake,
        });
        let mut threads = Vec::with_capacity(WORKERS);
        for index in 0..WORKERS {
            let state = shared.clone();
            let token = cancel.clone();
            let sender = tx.clone();
            shared.alive.fetch_add(1, Ordering::AcqRel);
            let finished = state.clone();
            match std::thread::Builder::new()
                .name(format!("search-walk-{index}"))
                .spawn(move || {
                    worker(state, token, sender, show_hidden);
                    finished.wake_owner();
                }) {
                Ok(thread) => threads.push(thread),
                Err(error) => {
                    shared.alive.fetch_sub(1, Ordering::AcqRel);
                    cancel.cancel();
                    if let Ok(mut queue) = shared.queue.lock() {
                        queue.started = true;
                    }
                    shared.ready.notify_all();
                    return Err(error);
                }
            }
        }
        if let Ok(mut queue) = shared.queue.lock() {
            queue.started = true;
        }
        shared.ready.notify_all();
        Ok(Self {
            events: WalkEvents {
                receiver: events,
                shared: shared.clone(),
            },
            cancel,
            shared,
            completion: WalkCompletion(Arc::new(threads)),
        })
    }
    pub fn cancel(&self) {
        self.cancel.cancel();
        self.shared.ready.notify_all();
        self.shared.space.notify_all();
    }
    pub fn completion(&self) -> WalkCompletion {
        self.completion.clone()
    }
    /// Nonblocking diagnostic, also used to verify cancellation without joining.
    pub fn workers_running(&self) -> usize {
        self.completion
            .0
            .iter()
            .filter(|thread| !thread.is_finished())
            .count()
    }
}
impl Drop for Walk {
    fn drop(&mut self) {
        self.cancel();
    }
}
struct Directory {
    path: PathBuf,
    parent: Option<usize>,
}
struct Queue {
    dirs: VecDeque<Directory>,
    outstanding: usize,
    started: bool,
}
struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
    count: AtomicUsize,
    alive: AtomicUsize,
    capped: AtomicBool,
    limit: usize,
    space: Condvar,
    space_lock: Mutex<()>,
    wake: Option<SyncSender<()>>,
}
impl Shared {
    fn wake_owner(&self) {
        if let Some(wake) = &self.wake {
            let _ = wake.try_send(());
        }
    }
}
fn send(
    shared: &Shared,
    tx: &SyncSender<WalkEvent>,
    mut event: WalkEvent,
    cancel: &CancellationToken,
) -> bool {
    let mut guard = shared.space_lock.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if cancel.is_cancelled() {
            return false;
        }
        match tx.try_send(event) {
            Ok(()) => {
                shared.wake_owner();
                return true;
            }
            Err(TrySendError::Disconnected(_)) => return false,
            Err(TrySendError::Full(back)) => {
                event = back;
                guard = shared
                    .space
                    .wait_timeout(guard, Duration::from_millis(10))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
        }
    }
}
fn worker(shared: Arc<Shared>, cancel: CancellationToken, tx: SyncSender<WalkEvent>, hidden: bool) {
    loop {
        let dir = {
            let Ok(mut queue) = shared.queue.lock() else {
                break;
            };
            loop {
                if cancel.is_cancelled() || shared.capped.load(Ordering::Acquire) {
                    break None;
                }
                if queue.started {
                    if let Some(dir) = queue.dirs.pop_front() {
                        break Some(dir);
                    }
                    if queue.outstanding == 0 {
                        break None;
                    }
                }
                let Ok(next) = shared.ready.wait_timeout(queue, Duration::from_millis(10)) else {
                    return;
                };
                queue = next.0;
            }
        };
        let Some(dir) = dir else { break };
        scan_directory(&shared, &cancel, &tx, hidden, dir);
        if let Ok(mut queue) = shared.queue.lock() {
            queue.outstanding = queue.outstanding.saturating_sub(1);
        }
        shared.ready.notify_all();
    }
    if shared.alive.fetch_sub(1, Ordering::AcqRel) == 1 {
        let _ = send(
            &shared,
            &tx,
            WalkEvent::Done {
                entries: shared.count.load(Ordering::Acquire),
                capped: shared.capped.load(Ordering::Acquire),
            },
            &cancel,
        );
    }
}
/// Whether the search goes on inside. Unlike the index it also enters folders whose content the
/// cloud drive has to fetch first: the user is searching right here and would miss them.
fn is_entered(attributes: u32, tag: u32) -> bool {
    attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 && !is_link_to_folder(attributes, tag)
}
struct Find(HANDLE);
impl Drop for Find {
    fn drop(&mut self) {
        // SAFETY: uniquely owned FindFirstFileExW handle.
        let _ = unsafe { FindClose(self.0) };
    }
}
fn scan_directory(
    shared: &Shared,
    cancel: &CancellationToken,
    tx: &SyncSender<WalkEvent>,
    hidden: bool,
    dir: Directory,
) {
    let Ok(mut pattern) = wide_path(&dir.path) else {
        return;
    };
    pattern.pop();
    if pattern.last() != Some(&92) {
        pattern.push(92);
    }
    pattern.extend_from_slice(&[42, 0]);
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: terminated path and correctly sized writable output.
    let Ok(handle) = (unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            (&mut data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    }) else {
        return;
    };
    let handle = Find(handle);
    let mut batch = Vec::with_capacity(BATCH_SIZE);
    let mut children = Vec::new();
    loop {
        if cancel.is_cancelled() || shared.capped.load(Ordering::Acquire) {
            break;
        }
        let length = data
            .cFileName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(data.cFileName.len());
        let name = &data.cFileName[..length];
        if name != [46]
            && name != [46, 46]
            && !should_hide(data.dwFileAttributes, hidden)
            && (data.dwFileAttributes & 0x10 != 0 || !crate::remote::is_part(name))
        {
            let id = shared
                .count
                .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                    (n < shared.limit).then(|| n + 1)
                });
            let Ok(id) = id else {
                shared.capped.store(true, Ordering::Release);
                break;
            };
            if is_entered(data.dwFileAttributes, data.dwReserved0) {
                use std::os::windows::ffi::OsStringExt;
                children.push(Directory {
                    path: dir.path.join(std::ffi::OsString::from_wide(name)),
                    parent: Some(id),
                });
            }
            batch.push(WalkEntry {
                id,
                parent: dir.parent,
                name: PreparedName::new(&String::from_utf16_lossy(name)),
                attributes: data.dwFileAttributes,
                size: (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow),
                modified: local_time(data.ftLastWriteTime),
                modified_ticks: ticks(data.ftLastWriteTime),
            });
            if batch.len() == BATCH_SIZE && !flush(shared, cancel, tx, &mut batch, &mut children) {
                return;
            }
        }
        // SAFETY: live find handle with a writable WIN32_FIND_DATAW.
        if unsafe { FindNextFileW(handle.0, &mut data) }.is_err() {
            break;
        }
    }
    flush(shared, cancel, tx, &mut batch, &mut children);
}
fn flush(
    shared: &Shared,
    cancel: &CancellationToken,
    tx: &SyncSender<WalkEvent>,
    batch: &mut Vec<WalkEntry>,
    children: &mut Vec<Directory>,
) -> bool {
    if !batch.is_empty()
        && !send(
            shared,
            tx,
            WalkEvent::Batch(std::mem::replace(batch, Vec::with_capacity(BATCH_SIZE))),
            cancel,
        )
    {
        return false;
    }
    // The parent's batch is in the FIFO before any child can be scheduled.
    if let Ok(mut queue) = shared.queue.lock() {
        queue.outstanding += children.len();
        queue.dirs.extend(children.drain(..));
    }
    shared.ready.notify_all();
    true
}
fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}
pub fn local_time(time: FILETIME) -> Option<LocalDateTime> {
    let mut local = FILETIME::default();
    let mut value = SYSTEMTIME::default();
    // SAFETY: valid stack outputs; these conversion APIs do not retain pointers.
    unsafe {
        FileTimeToLocalFileTime(&time, &mut local).ok()?;
        FileTimeToSystemTime(&local, &mut value).ok()?;
    }
    LocalDateTime::new(
        value.wYear.into(),
        value.wMonth.try_into().ok()?,
        value.wDay.try_into().ok()?,
        value.wHour.try_into().ok()?,
        value.wMinute.try_into().ok()?,
        value.wSecond.try_into().ok()?,
        u32::from(value.wMilliseconds) * 1_000_000,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_enters_cloud_folders_but_no_links() {
        const FOLDER: u32 = 0x10;
        const REPARSE_POINT: u32 = 0x400;
        let needs_download = oriel_preview::RECALL_ATTRIBUTES;
        assert!(is_entered(FOLDER, 0));
        assert!(is_entered(FOLDER | needs_download, 0));
        assert!(is_entered(
            FOLDER | REPARSE_POINT | needs_download,
            0x9000_301a
        ));
        assert!(!is_entered(FOLDER | REPARSE_POINT, 0xa000_0003));
        assert!(!is_entered(0, 0));
    }
}
