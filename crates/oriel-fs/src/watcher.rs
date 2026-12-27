use crate::watch_policy::Failure;
use crate::{is_local_drive_path, path::wide_path, FsError, WatchAction, WatchPolicy};
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDriveTypeW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChangeKind {
    Added,
    Removed,
    Modified,
    RenamedOldName,
    RenamedNewName,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    pub kind: ChangeKind,
    pub name: PathBuf,
}
#[derive(Debug)]
pub enum WatchEvent {
    /// First overlapped read is armed; tests/callers can now mutate the directory.
    Ready,
    Changes(Vec<Change>),
    /// Overflow or a successful rebuild: invalidate the cache and reread everything.
    Reload,
    Failed {
        error: FsError,
        abandoned: bool,
    },
}

struct OwnedHandle(HANDLE);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: this guard uniquely owns a valid CreateFileW/CreateEventW handle.
        let _ = unsafe { CloseHandle(self.0) }; // Drop cannot report cleanup failures.
    }
}
struct Event(OwnedHandle);
// SAFETY: this concrete wrapper owns a kernel event, not a COM/window object.
// SetEvent/ResetEvent/wait are thread-safe; Arc keeps the handle alive until all users exit.
unsafe impl Send for Event {}
// SAFETY: shared access only calls thread-safe event APIs; the sole close happens in Drop.
unsafe impl Sync for Event {}
impl Event {
    fn new() -> io::Result<Self> {
        // SAFETY: unnamed manual-reset event, no security descriptor or borrowed name.
        unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .map(|h| Self(OwnedHandle(h)))
            .map_err(io::Error::other)
    }
    fn signal(&self) -> io::Result<()> {
        // SAFETY: Arc/Event ownership guarantees a live event handle.
        unsafe { SetEvent(self.0 .0) }.map_err(io::Error::other)
    }
    fn reset(&self) -> Result<(), FsError> {
        // SAFETY: this is a live manual-reset event owned by the wrapper.
        unsafe { ResetEvent(self.0 .0) }.map_err(|e| FsError::windows(e, false))
    }
}

enum Command {
    Refresh(u64),
    Stop,
}
/// One watched directory, one dedicated thread. Drop signals cancellation. It joins only the
/// watchers of visible folders, which are local: on a server the last read can take long to end.
/// Callbacks must not block.
pub struct Watcher {
    tx: mpsc::Sender<Command>,
    control: Arc<Event>,
    thread: Option<JoinHandle<()>>,
    origin: Instant,
    subtree: bool,
}
impl Watcher {
    /// Starts without disk I/O on the caller. Open failures are delivered through
    /// Failed; Ready acknowledges that the first read has actually been armed.
    pub fn start(
        path: PathBuf,
        callback: impl Fn(WatchEvent) + Send + 'static,
    ) -> io::Result<Self> {
        Self::start_with_scope(path, callback, false)
    }
    pub(crate) fn start_with_scope(
        path: PathBuf,
        callback: impl Fn(WatchEvent) + Send + 'static,
        subtree: bool,
    ) -> io::Result<Self> {
        if !is_local_drive_path(&path) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "watcher requires an absolute local drive path",
            ));
        }
        Self::spawn(path, callback, subtree, Failure::GiveUp)
    }

    /// With all folders below. It ends at the first failure, because whoever started it has to
    /// find out what has changed since then.
    pub(crate) fn start_network(
        path: PathBuf,
        callback: impl Fn(WatchEvent) + Send + 'static,
    ) -> io::Result<Self> {
        Self::spawn(path, callback, true, Failure::End)
    }

    pub(crate) fn spawn(
        path: PathBuf,
        callback: impl Fn(WatchEvent) + Send + 'static,
        subtree: bool,
        failure: Failure,
    ) -> io::Result<Self> {
        let origin = Instant::now();
        let control = Arc::new(Event::new()?);
        let wake = Arc::clone(&control);
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("fs-watcher".into())
            .spawn(move || run(path, callback, wake, rx, origin, subtree, failure))?;
        Ok(Self {
            tx,
            control,
            thread: Some(thread),
            origin,
            subtree,
        })
    }
    pub fn explicit_refresh(&self) -> io::Result<()> {
        self.tx
            .send(Command::Refresh(millis(self.origin)))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "watcher stopped"))?;
        self.control.signal()
    }
    pub fn shutdown(mut self) -> io::Result<()> {
        self.stop()
    }
    fn stop(&mut self) -> io::Result<()> {
        let Some(thread) = self.thread.take() else {
            return Ok(());
        };
        // Disconnection means the thread already exited; still join it.
        let _ = self.tx.send(Command::Stop);
        let signal = self.control.signal();
        if self.subtree {
            return signal;
        }
        let joined = thread
            .join()
            .map_err(|_| io::Error::other("watcher thread panicked"));
        signal.and(joined)
    }
}
impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.stop();
    } // Explicit shutdown can report errors; Drop must not panic.
}
fn millis(origin: Instant) -> u64 {
    origin.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

/// Owns every pointer retained by ReadDirectoryChangesW. The boxed buffer is
/// DWORD-aligned and exactly 64 KB; neither it nor OVERLAPPED moves while pending.
struct PendingRead {
    directory: OwnedHandle,
    event: Event,
    overlapped: Box<OVERLAPPED>,
    buffer: Box<[u32; 16384]>,
    pending: bool,
}
impl PendingRead {
    fn check_local_drive(path: &std::path::Path) -> Result<(), FsError> {
        let text = path.to_string_lossy();
        let text = text.strip_prefix("\\\\?\\").unwrap_or(&text);
        let root: Vec<u16> = text
            .chars()
            .take(3)
            .flat_map(|c| c.encode_utf16(&mut [0; 2]).to_vec())
            .chain(Some(0))
            .collect();
        // SAFETY: the drive root is a live NUL-terminated absolute local drive name.
        let drive_type = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
        // DRIVE_REMOVABLE, DRIVE_FIXED, DRIVE_CDROM, DRIVE_RAMDISK only.
        if !matches!(drive_type, 2 | 3 | 5 | 6) {
            return Err(FsError::from_win32(50, false));
        }
        Ok(())
    }

    fn open(path: &std::path::Path, is_network: bool) -> Result<Self, FsError> {
        if !is_network {
            Self::check_local_drive(path)?;
        }
        let wide = wide_path(path)?;
        // SAFETY: live path, valid flag combination, no retained security attributes/template.
        let directory = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            )
        }
        .map(OwnedHandle)
        .map_err(|e| FsError::windows(e, false))?;
        let event = Event::new().map_err(|_| FsError::from_win32(8, false))?;
        let overlapped = Box::new(OVERLAPPED {
            hEvent: event.0 .0,
            ..Default::default()
        });
        Ok(Self {
            directory,
            event,
            overlapped,
            buffer: Box::new([0; 16384]),
            pending: false,
        })
    }
    fn arm(&mut self, subtree: bool) -> Result<(), FsError> {
        self.event.reset()?;
        // SAFETY: the aligned buffer and OVERLAPPED remain uniquely owned until completion or drained cancellation.
        unsafe {
            ReadDirectoryChangesW(
                self.directory.0,
                self.buffer.as_mut_ptr().cast(),
                65536,
                subtree,
                if subtree {
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_DIR_NAME
                        | windows::Win32::Storage::FileSystem::FILE_NOTIFY_CHANGE_LAST_WRITE
                        | windows::Win32::Storage::FileSystem::FILE_NOTIFY_CHANGE_ATTRIBUTES
                        | windows::Win32::Storage::FileSystem::FILE_NOTIFY_CHANGE_SIZE
                } else {
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_DIR_NAME
                        | windows::Win32::Storage::FileSystem::FILE_NOTIFY_CHANGE_ATTRIBUTES
                },
                None,
                Some(&mut *self.overlapped),
                None,
            )
        }
        .map_err(|e| FsError::windows(e, false))?;
        self.pending = true;
        Ok(())
    }
    fn complete(&mut self) -> Result<Option<Vec<Change>>, FsError> {
        let mut count = 0;
        // SAFETY: called after the completion event, with the original live OVERLAPPED.
        let result =
            unsafe { GetOverlappedResult(self.directory.0, &*self.overlapped, &mut count, false) };
        // ERROR_IO_INCOMPLETE still owns the buffer/OVERLAPPED. Keep it pending
        // so Drop cancels and drains it instead of freeing retained pointers.
        self.pending = result
            .as_ref()
            .is_err_and(|error| error.code().0 as u32 & 0xffff == 996);
        if let Err(error) = result {
            let error = FsError::windows(error, false);
            if error.raw_code == 1022 {
                return Ok(None);
            } // ERROR_NOTIFY_ENUM_DIR
            return Err(error);
        }
        if count == 0 {
            return Ok(None);
        }
        if count > 65536 {
            return Err(FsError::from_win32(13, false));
        }
        // SAFETY: completion initialized count bytes, checked against the owned allocation.
        let bytes = unsafe {
            std::slice::from_raw_parts(self.buffer.as_ptr().cast::<u8>(), count as usize)
        };
        parse_notifications(bytes).map(Some)
    }
}
impl Drop for PendingRead {
    fn drop(&mut self) {
        if self.pending {
            // SAFETY: this read owns the live file handle and the exact pending OVERLAPPED.
            // ERROR_NOT_FOUND is harmless if completion raced cancellation.
            let _ = unsafe { CancelIoEx(self.directory.0, Some(&*self.overlapped)) };
            let mut count = 0;
            // SAFETY: drain completion BEFORE freeing OVERLAPPED/buffer/handles, including
            // ERROR_OPERATION_ABORTED. A successful/raced completion is drained as well.
            let _ = unsafe {
                GetOverlappedResult(self.directory.0, &*self.overlapped, &mut count, true)
            };
        }
    }
}

fn parse_notifications(bytes: &[u8]) -> Result<Vec<Change>, FsError> {
    let mut changes = Vec::new();
    let mut offset = 0usize;
    loop {
        let header = bytes
            .get(offset..offset.saturating_add(12))
            .ok_or_else(|| FsError::from_win32(13, false))?;
        let field =
            |i| u32::from_le_bytes([header[i], header[i + 1], header[i + 2], header[i + 3]]);
        let next = field(0) as usize;
        let length = field(8) as usize;
        if !length.is_multiple_of(2) {
            return Err(FsError::from_win32(13, false));
        }
        let name = bytes
            .get(offset + 12..offset.saturating_add(12).saturating_add(length))
            .ok_or_else(|| FsError::from_win32(13, false))?;
        let name: Vec<u16> = name
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        let kind = match field(4) {
            1 => ChangeKind::Added,
            2 => ChangeKind::Removed,
            3 => ChangeKind::Modified,
            4 => ChangeKind::RenamedOldName,
            5 => ChangeKind::RenamedNewName,
            _ => return Err(FsError::from_win32(13, false)),
        };
        changes.push(Change {
            kind,
            name: PathBuf::from(OsString::from_wide(&name)),
        });
        if next == 0 {
            return Ok(changes);
        }
        if next < 12 + length || !next.is_multiple_of(4) {
            return Err(FsError::from_win32(13, false));
        }
        offset = offset
            .checked_add(next)
            .ok_or_else(|| FsError::from_win32(13, false))?;
    }
}

const CHANGE_LIMIT: usize = 65_536;

fn accumulate(
    changes: &mut Vec<Change>,
    batch: Vec<Change>,
    subtree: bool,
    policy: &mut WatchPolicy,
    now: u64,
    callback: &impl Fn(WatchEvent),
) {
    if !subtree {
        if changes.len() + batch.len() > CHANGE_LIMIT {
            changes.clear();
            policy.overflow(now);
        } else {
            changes.extend(batch);
            policy.notify(now);
        }
        return;
    }
    for change in batch {
        changes.push(change);
        if changes.len() == CHANGE_LIMIT {
            callback(WatchEvent::Changes(std::mem::take(changes)));
        }
    }
    if !changes.is_empty() {
        policy.notify(now);
    }
}

fn run(
    path: PathBuf,
    callback: impl Fn(WatchEvent),
    control: Arc<Event>,
    rx: mpsc::Receiver<Command>,
    origin: Instant,
    subtree: bool,
    failure: Failure,
) {
    let mut policy = if subtree {
        WatchPolicy::quiet_only()
    } else {
        WatchPolicy::default()
    };
    let mut read: Option<PendingRead> = None;
    let mut changes = Vec::new();
    let mut ready = false;
    // Only start_network uses End. Shares skip the local drive check and their
    // owner schedules the next watch. This loop schedules all local retries.
    let is_network = failure == Failure::End;
    let mut retry_at = 0;
    let retry = |policy: &mut WatchPolicy, error, delay| {
        let next = policy.retry(failure, millis(origin), delay);
        let abandoned = next.is_none();
        callback(WatchEvent::Failed { error, abandoned });
        next
    };
    loop {
        // Reset BEFORE draining the queue: a concurrently arriving command either
        // gets drained here or leaves the event signalled for the next wait.
        if let Err(error) = control.reset() {
            callback(WatchEvent::Failed {
                error,
                abandoned: true,
            });
            break;
        }
        while let Ok(command) = rx.try_recv() {
            match command {
                Command::Stop => return,
                Command::Refresh(now) => {
                    policy.explicit_refresh(now);
                    changes.clear();
                }
            }
        }
        let now = millis(origin);
        if read.is_none() && now >= retry_at {
            let opened = PendingRead::open(&path, is_network).and_then(|mut r| {
                r.arm(subtree)?;
                Ok(r)
            });
            match opened {
                Ok(r) => {
                    read = Some(r);
                    if ready || (matches!(failure, Failure::Retry { .. }) && retry_at != 0) {
                        policy.rebuilt(now);
                    }
                    if !ready {
                        ready = true;
                        callback(WatchEvent::Ready);
                    }
                }
                Err(error) => {
                    let Some(next) = retry(&mut policy, error, 1000) else {
                        return;
                    };
                    retry_at = next;
                }
            }
        }
        if let Some(action) = policy.poll(now) {
            match action {
                WatchAction::Changes if !subtree || !changes.is_empty() => {
                    callback(WatchEvent::Changes(std::mem::take(&mut changes)))
                }
                WatchAction::Reload => {
                    changes.clear();
                    callback(WatchEvent::Reload);
                }
                _ => {}
            }
        }
        let mut handles = vec![control.0 .0];
        if let Some(read) = &read {
            handles.push(read.event.0 .0);
        }
        let deadline = if read.is_none() {
            Some(retry_at)
        } else {
            policy.deadline()
        };
        let timeout = deadline.map_or(u32::MAX, |time| {
            time.saturating_sub(millis(origin))
                .min(u64::from(u32::MAX - 1)) as u32
        });
        // SAFETY: both event owners remain live through the wait; at most two valid handles.
        let wait = unsafe { WaitForMultipleObjects(&handles, false, timeout) };
        if wait == WAIT_OBJECT_0 || wait == WAIT_TIMEOUT {
            continue;
        }
        if wait.0 != WAIT_OBJECT_0.0 + 1 {
            // SAFETY: thread-local error read immediately after the failed wait.
            let error = FsError::from_win32(
                unsafe { windows::Win32::Foundation::GetLastError() }.0,
                false,
            );
            callback(WatchEvent::Failed {
                error,
                abandoned: true,
            });
            return;
        }
        if let Some(active) = &mut read {
            let result = active.complete();
            // Rearm before dispatching callbacks so no filesystem mutations are missed.
            let now = millis(origin);
            match result.and_then(|result| active.arm(subtree).map(|_| result)) {
                Ok(Some(batch)) if !policy.is_suppressed(now) => {
                    accumulate(&mut changes, batch, subtree, &mut policy, now, &callback);
                }
                Ok(Some(_)) => {}
                Ok(None) => {
                    changes.clear();
                    policy.overflow(now);
                }
                Err(error) => {
                    read = None; // Drop cancels/drains any rearmed read before rebuilding.
                    changes.clear();
                    let Some(next) = retry(&mut policy, error, 0) else {
                        return;
                    };
                    retry_at = next;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_recovers_a_missing_directory_and_reports_reload() {
        let dir = oriel_core::test_root::TestDir::new("imp019-indexes", "retry-watch");
        let root = dir.path().join("missing");
        let (send, events) = mpsc::channel();
        let _watcher = Watcher::spawn(
            root.clone(),
            move |event| {
                let _ = send.send(event);
            },
            true,
            Failure::Retry { interval_ms: 200 },
        )
        .unwrap();
        let next = || {
            events
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap()
        };
        for _ in 0..3 {
            assert!(matches!(
                next(),
                WatchEvent::Failed {
                    abandoned: false,
                    ..
                }
            ));
        }
        std::fs::create_dir(root).unwrap();
        assert!(matches!(next(), WatchEvent::Ready));
        assert!(matches!(next(), WatchEvent::Reload));
    }

    #[test]
    fn a_network_watch_reports_one_failure_and_exits_without_retrying() {
        let dir = oriel_core::test_root::TestDir::new("imp019-indexes", "failed-watch");
        let (send, events) = mpsc::channel();
        let _watcher = Watcher::start_network(dir.path().join("missing"), move |event| {
            send.send(event).unwrap();
        })
        .unwrap();
        let limit = std::time::Duration::from_secs(120);
        assert!(matches!(
            events.recv_timeout(limit),
            Ok(WatchEvent::Failed {
                abandoned: true,
                ..
            })
        ));
        assert!(matches!(
            events.recv_timeout(limit),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }

    #[test]
    fn subtree_flushes_at_limit_and_preserves_the_next_batch() {
        let change = Change {
            name: "same".into(),
            kind: ChangeKind::Modified,
        };
        let mut changes = vec![change.clone(); CHANGE_LIMIT - 1];
        let mut policy = WatchPolicy::default();
        let (tx, rx) = mpsc::channel();
        let callback = |event| tx.send(event).unwrap();
        let next = Change {
            name: "next".into(),
            ..change.clone()
        };
        accumulate(
            &mut changes,
            vec![change.clone(), next.clone()],
            true,
            &mut policy,
            0,
            &callback,
        );
        let WatchEvent::Changes(full) = rx.try_recv().unwrap() else {
            panic!("unexpected reload")
        };
        assert_eq!(full.len(), CHANGE_LIMIT);
        assert_eq!(full.last(), Some(&change));
        assert_eq!(changes, [next]);
        assert_eq!(policy.poll(300), Some(WatchAction::Changes));

        changes.resize(CHANGE_LIMIT - 1, change.clone());
        accumulate(
            &mut changes,
            vec![change.clone()],
            true,
            &mut policy,
            400,
            &callback,
        );
        assert!(matches!(rx.try_recv(), Ok(WatchEvent::Changes(v)) if v.len() == CHANGE_LIMIT));
        assert!(changes.is_empty());
        assert_eq!(policy.poll(700), None);

        changes.resize(CHANGE_LIMIT, change.clone());
        accumulate(
            &mut changes,
            vec![change],
            false,
            &mut policy,
            800,
            &callback,
        );
        assert!(changes.is_empty() && rx.try_recv().is_err());
        assert_eq!(policy.poll(1800), Some(WatchAction::Reload));
    }

    #[test]
    fn notification_parser_rejects_truncation_bad_offsets_and_odd_utf16() {
        assert!(parse_notifications(&[]).is_err());
        let mut record = vec![0u8; 16];
        record[4] = 1;
        record[8] = 2;
        record[12] = b'a';
        assert_eq!(
            parse_notifications(&record).unwrap()[0].name,
            PathBuf::from("a")
        );
        record[8] = 3;
        assert!(parse_notifications(&record).is_err());
        record[8] = 2;
        record[0] = 4;
        assert!(parse_notifications(&record).is_err());
        record[0] = 16;
        assert!(parse_notifications(&record).is_err());
    }
}
