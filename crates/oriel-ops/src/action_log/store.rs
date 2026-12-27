//! Atomic publication and the per-full-path cross-process mutation lock.
use super::{LogEntry, Timestamp};
use crate::rename::wide_path;
use serde_json::Value;
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::Path,
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{
            CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION,
            ERROR_SHARING_VIOLATION, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MOVE_FILE_FLAGS,
        },
        System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
};

enum Loaded {
    Entries(Vec<LogEntry>),
    Corrupt,
}
fn load(path: &Path) -> io::Result<Loaded> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Loaded::Entries(Vec::new())),
        Err(e) => return Err(e),
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Array(values)) => Ok(Loaded::Entries(
            values.iter().filter_map(LogEntry::from_json).collect(),
        )),
        _ => Ok(Loaded::Corrupt),
    }
}

/// Newest first. Normal reads are lock-free; corrupt recovery rechecks and preserves
/// the unreadable array under the same mutation lock before publishing an empty one.
pub fn read_newest(path: &Path, n: usize) -> io::Result<Vec<LogEntry>> {
    let entries = match load(path)? {
        Loaded::Entries(entries) => entries,
        Loaded::Corrupt => {
            let _guard = MutationLock::acquire(path)?;
            let entries = load_for_write(path)?;
            save(path, &entries)?;
            entries
        }
    };
    Ok(entries.into_iter().rev().take(n).collect())
}

fn move_file(source: &Path, target: &Path, flags: MOVE_FILE_FLAGS) -> io::Result<()> {
    let source = wide_path(source)?;
    let target = wide_path(target)?;
    // SAFETY: both NUL-terminated path buffers remain live for the synchronous move.
    unsafe { MoveFileExW(PCWSTR(source.as_ptr()), PCWSTR(target.as_ptr()), flags) }
        .map_err(|e| io::Error::from_raw_os_error((e.code().0 as u32 & 0xffff) as i32))
}
fn load_for_write(path: &Path) -> io::Result<Vec<LogEntry>> {
    match load(path)? {
        Loaded::Entries(entries) => Ok(entries),
        Loaded::Corrupt => {
            let stamp = Timestamp::now().backup_stamp();
            let name = path
                .file_name()
                .ok_or_else(|| io::Error::from_raw_os_error(87))?
                .to_string_lossy();
            for n in 0u32.. {
                let suffix = if n == 0 {
                    String::new()
                } else {
                    format!("-{n}")
                };
                let backup = path.with_file_name(format!("{name}.corrupt-{stamp}{suffix}"));
                match move_file(path, &backup, MOVE_FILE_FLAGS(0)) {
                    Ok(()) => return Ok(Vec::new()),
                    Err(e) if matches!(e.raw_os_error(), Some(80 | 183)) => continue,
                    Err(e) => return Err(e),
                }
            }
            Err(io::Error::other(
                "action log corrupt backup names exhausted",
            ))
        }
    }
}
pub(super) fn mutate(path: &Path, append: Option<Vec<LogEntry>>) -> io::Result<()> {
    let _guard = MutationLock::acquire(path)?;
    // Even clear preserves a corrupt predecessor, and never trusts an in-memory snapshot.
    let mut entries = load_for_write(path)?;
    match append {
        Some(batch) => entries.extend(batch),
        None => entries.clear(),
    }
    if entries.len() > 1000 {
        entries.drain(..entries.len() - 1000);
    }
    save(path, &entries)
}
fn save(path: &Path, entries: &[LogEntry]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from_raw_os_error(87))?
        .to_string_lossy();
    let temp = path.with_file_name(format!("{name}.tmp"));
    let json: Vec<_> = entries.iter().map(LogEntry::to_json).collect();
    let bytes = serde_json::to_vec_pretty(&json)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .share_mode(0)
        .open(&temp)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    publish_log(&temp, path, std::thread::sleep)
}

fn publish_log(
    temp: &Path,
    path: &Path,
    mut wait: impl FnMut(std::time::Duration),
) -> io::Result<()> {
    // A reader without FILE_SHARE_DELETE can briefly block replacement (including
    // ERROR_ACCESS_DENIED). Retry only publication, never replay an append or clear.
    let publish = || {
        move_file(
            temp,
            path,
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    for delay_ms in [5, 10, 20, 40] {
        let Err(error) = publish() else {
            return Ok(());
        };
        let transient = [
            ERROR_ACCESS_DENIED,
            ERROR_SHARING_VIOLATION,
            ERROR_LOCK_VIOLATION,
        ]
        .iter()
        .any(|code| error.raw_os_error() == Some(code.0 as i32));
        if !transient {
            return Err(error);
        }
        wait(std::time::Duration::from_millis(delay_ms));
    }
    publish()
}

fn mutex_name(path: &Path) -> io::Result<Vec<u16>> {
    let full = std::path::absolute(path)?;
    let normalized = full.to_string_lossy().replace('/', "\\");
    // Extended and ordinary spellings must identify the same log file.
    let normalized = if let Some(unc) = normalized.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        normalized
            .strip_prefix(r"\\?\")
            .unwrap_or(&normalized)
            .to_owned()
    }
    .to_uppercase();
    let hash = normalized
        .as_bytes()
        .iter()
        .fold(0xcbf29ce484222325u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
        });
    Ok(format!(r"Local\OrielFolder.ActionLog.{hash:016x}")
        .encode_utf16()
        .chain(Some(0))
        .collect())
}
struct MutationLock {
    handle: HANDLE,
    acquired: bool,
}
impl MutationLock {
    fn acquire(path: &Path) -> io::Result<Self> {
        let name = mutex_name(path)?;
        // SAFETY: a NUL-terminated name, default security, no initial ownership.
        let handle = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }
            .map_err(io::Error::other)?;
        let mut guard = Self {
            handle,
            acquired: false,
        };
        // SAFETY: this live mutex handle is owned by guard; the wait is bounded to 2 seconds.
        let wait = unsafe { WaitForSingleObject(handle, 2000) };
        match wait {
            WAIT_OBJECT_0 | WAIT_ABANDONED => {
                guard.acquired = true;
                Ok(guard)
            }
            WAIT_TIMEOUT => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "action log mutex wait exceeded 2 seconds",
            )),
            _ => {
                // SAFETY: reads the calling thread's last wait error immediately.
                Err(io::Error::from_raw_os_error(
                    unsafe { GetLastError() }.0 as i32,
                ))
            }
        }
    }
}
impl Drop for MutationLock {
    fn drop(&mut self) {
        // SAFETY: ownership, when acquired, belongs to this thread. Both calls use
        // our live handle; closing it once also handles wait-failure cleanup.
        unsafe {
            if self.acquired {
                // Nothing can recover a ReleaseMutex failure during cleanup.
                let _ = ReleaseMutex(self.handle);
            }
            let _ = CloseHandle(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Temp;
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    #[test]
    fn mutex_key_is_uppercase_full_path_scoped_and_fnv1a() {
        let a = mutex_name(Path::new(r"D:\codex\test-log\action_log.json")).unwrap();
        assert_eq!(
            a,
            mutex_name(Path::new(r"d:\CODEX\TEST-LOG\ACTION_LOG.JSON")).unwrap()
        );
        assert_eq!(
            a,
            mutex_name(Path::new(r"\\?\D:\codex\test-log\action_log.json")).unwrap()
        );
        assert_ne!(
            a,
            mutex_name(Path::new(r"D:\codex\test-log2\action_log.json")).unwrap()
        );
        let name = String::from_utf16_lossy(&a[..a.len() - 1]);
        assert_eq!(name.len(), r"Local\OrielFolder.ActionLog.".len() + 16);
        assert!(name.starts_with(r"Local\OrielFolder.ActionLog."));
    }

    #[test]
    fn mutex_timeout_is_bounded_and_does_not_release_the_owner() {
        let tmp = Temp::new();
        let path = tmp.0.join("action_log.json");
        let guard = MutationLock::acquire(&path).unwrap();
        let other_path = path.clone();
        let (tx, rx) = mpsc::channel();
        let waiter = thread::spawn(move || {
            let start = Instant::now();
            let error = MutationLock::acquire(&other_path).err().unwrap();
            tx.send((error.kind(), start.elapsed())).unwrap();
        });
        let (kind, elapsed) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(kind, io::ErrorKind::TimedOut);
        assert!(elapsed >= Duration::from_millis(1900));
        assert!(elapsed < Duration::from_secs(5));
        drop(guard);
        waiter.join().unwrap();
        assert!(MutationLock::acquire(&path).is_ok());
    }

    #[test]
    fn abandoned_mutex_is_acquired_and_can_publish() {
        let tmp = Temp::new();
        let path = tmp.0.join("action_log.json");
        let name = mutex_name(&path).unwrap();
        // Keep the kernel object alive after the owning thread exits.
        // SAFETY: default attributes and a live, NUL-terminated name.
        let keepalive = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }.unwrap();
        let thread_path = path.clone();
        thread::spawn(move || {
            let guard = MutationLock::acquire(&thread_path).unwrap();
            // Deliberately abandon ownership for this test; retain the handle bits
            // so the test can close the leaked duplicate after thread termination.
            let raw = guard.handle.0 as usize;
            std::mem::forget(guard);
            raw
        })
        .join()
        .map(|raw| {
            mutate(&path, None).unwrap();
            // SAFETY: two distinct live handles, neither is owned by a remaining guard.
            unsafe {
                CloseHandle(HANDLE(raw as *mut _)).unwrap();
                CloseHandle(keepalive).unwrap();
            }
        })
        .unwrap();
        assert!(read_newest(&path, 100).unwrap().is_empty());
        assert!(path.exists());
    }

    #[test]
    fn corrupt_read_recovers_and_same_second_backups_never_overwrite() {
        let tmp = Temp::new();
        let path = tmp.0.join("action_log.json");
        fs::write(&path, b"broken-one").unwrap();
        assert!(read_newest(&path, 1).unwrap().is_empty());
        fs::write(&path, b"broken-two").unwrap();
        mutate(&path, None).unwrap();
        let mut backups: Vec<_> = fs::read_dir(&tmp.0)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .map(|e| fs::read(e.path()).unwrap())
            .collect();
        backups.sort();
        assert_eq!(
            backups,
            vec![b"broken-one".to_vec(), b"broken-two".to_vec()]
        );
    }

    #[test]
    fn clear_survives_a_reader_briefly_blocking_replacement() {
        let tmp = Temp::new();
        let path = tmp.0.join("action_log.json");
        fs::write(&path, b"[{}]").unwrap();
        let pending = path.with_file_name("action_log.json.tmp");
        fs::write(&pending, b"[]").unwrap();
        let mut reader = Some(
            OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&path)
                .unwrap(),
        );
        // Release after a real failed replacement, without racing a timer.
        publish_log(&pending, &path, |_| drop(reader.take())).unwrap();
        assert!(reader.is_none());
        assert_eq!(fs::read(&path).unwrap(), b"[]");
    }

    #[test]
    fn failed_publish_keeps_the_previous_json_intact() {
        let tmp = Temp::new();
        let path = tmp.0.join("action_log.json");
        mutate(&path, None).unwrap();
        let previous = fs::read(&path).unwrap();
        // Deny replacement of the destination while the attempted atomic save runs.
        let held = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        assert!(mutate(&path, None).is_err());
        assert_eq!(fs::read(&path).unwrap(), previous);
        drop(held);
        mutate(&path, None).unwrap();
    }
}
