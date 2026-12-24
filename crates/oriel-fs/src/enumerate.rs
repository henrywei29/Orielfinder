use crate::{
    path::{is_network, wide_path},
    should_hide,
    sort::prepare_keys,
    sort_entries, Entry, FsError, SortOrder,
};
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{FILETIME, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    GetFileAttributesExW, GetFileExInfoStandard, FIND_FIRST_EX_LARGE_FETCH,
    WIN32_FILE_ATTRIBUTE_DATA, WIN32_FIND_DATAW,
};

#[derive(Clone, Debug, Default)]
pub struct CancellationToken(Arc<AtomicBool>);
impl CancellationToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Timings {
    pub enumerate: Duration,
    pub sort: Duration,
    pub total: Duration,
}
#[derive(Debug)]
pub struct FolderListing {
    pub entries: Vec<Entry>,
    pub directory_mtime: u64,
    pub timings: Timings,
}

struct FindHandle(HANDLE);
impl Drop for FindHandle {
    fn drop(&mut self) {
        // SAFETY: this guard uniquely owns a successful FindFirstFileExW handle.
        let _ = unsafe { FindClose(self.0) }; // Drop cannot report cleanup failures.
    }
}
fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

/// Blocking metadata query, used exclusively on the loader thread for cache freshness.
pub fn directory_mtime(path: &Path) -> Result<u64, FsError> {
    if oriel_core::location::VirtualLocation::from_path(path).is_some() {
        return Err(FsError::from_win32(50, false));
    }
    crate::network::probe_path(path, &CancellationToken::default())?;
    let wide = wide_path(path)?;
    let mut attributes = WIN32_FILE_ATTRIBUTE_DATA::default();
    // SAFETY: the path is NUL-terminated; attributes has the structure selected by info level.
    unsafe {
        GetFileAttributesExW(
            PCWSTR(wide.as_ptr()),
            GetFileExInfoStandard,
            (&mut attributes as *mut WIN32_FILE_ATTRIBUTE_DATA).cast(),
        )
    }
    .map_err(|e| FsError::windows(e, is_network(path)))?;
    if attributes.dwFileAttributes & 0x10 == 0 {
        return Err(FsError::from_win32(267, is_network(path)));
    }
    Ok(ticks(attributes.ftLastWriteTime))
}

/// Enumerates and naturally sorts on the calling worker. `Ok(None)` means cancelled;
/// never publish a partial listing. Cancellation is checked at most every 64 entries.
/// Sort time includes key generation (parallel at >= 4000), as in rust-fastlist.
pub fn read_folder(
    path: &Path,
    show_hidden: bool,
    cancel: &CancellationToken,
) -> Result<Option<FolderListing>, FsError> {
    let start = Instant::now();
    if cancel.is_cancelled() {
        return Ok(None);
    }
    // Capture mtime BEFORE enumeration. A concurrent directory change therefore
    // invalidates the cache next time instead of stamping a partial scan as fresh.
    let directory_mtime = directory_mtime(path)?;
    if cancel.is_cancelled() {
        return Ok(None);
    }
    let mut entries = Vec::with_capacity(1024);
    if !scan(path, show_hidden, cancel, |name, data| {
        entries.push(Entry::unkeyed(
            name,
            data.dwFileAttributes,
            (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow),
            ticks(data.ftLastWriteTime),
        ));
    })? {
        return Ok(None);
    }
    let enumeration = start.elapsed();
    let sort_start = Instant::now();
    prepare_keys(&mut entries, cancel)?;
    if cancel.is_cancelled() {
        return Ok(None);
    }
    sort_entries(&mut entries, SortOrder::default())?;
    let sort = sort_start.elapsed();
    if cancel.is_cancelled() {
        return Ok(None);
    }
    Ok(Some(FolderListing {
        entries,
        directory_mtime,
        timings: Timings {
            enumerate: enumeration,
            sort,
            total: start.elapsed(),
        },
    }))
}

/// Directory-only enumeration for navigation popups. No natural-sort key work
/// for files: the caller applies ordinal ordering on its worker.
pub fn read_subfolders(
    path: &Path,
    cancel: &CancellationToken,
) -> Result<Option<FolderListing>, FsError> {
    if cancel.is_cancelled() {
        return Ok(None);
    }
    let directory_mtime = directory_mtime(path)?;
    let mut entries = Vec::new();
    if !scan(path, true, cancel, |name, data| {
        if data.dwFileAttributes & 0x10 != 0 {
            entries.push(Entry::unkeyed(
                name,
                data.dwFileAttributes,
                0,
                ticks(data.ftLastWriteTime),
            ));
        }
    })? {
        return Ok(None);
    }
    Ok(Some(FolderListing {
        entries,
        directory_mtime,
        timings: Default::default(),
    }))
}

/// Count direct children with the same visibility and cancellation rules as a listing.
pub fn count_children(
    path: &Path,
    show_hidden: bool,
    cancel: &CancellationToken,
) -> Result<Option<usize>, FsError> {
    let mut count = 0;
    Ok(scan(path, show_hidden, cancel, |_, _| count += 1)?.then_some(count))
}

pub(crate) fn scan(
    path: &Path,
    show_hidden: bool,
    cancel: &CancellationToken,
    mut visit: impl FnMut(&[u16], &WIN32_FIND_DATAW),
) -> Result<bool, FsError> {
    scan_all(path, cancel, |name, data| {
        if !should_hide(data.dwFileAttributes, show_hidden)
            && (data.dwFileAttributes & 0x10 != 0 || !crate::remote::is_part(name))
        {
            visit(name, data);
        }
    })
}

/// Unfiltered directory entries, including hidden and in-progress downloads.
pub(crate) fn scan_all(
    path: &Path,
    cancel: &CancellationToken,
    mut visit: impl FnMut(&[u16], &WIN32_FIND_DATAW),
) -> Result<bool, FsError> {
    if cancel.is_cancelled() {
        return Ok(false);
    }
    let mut pattern = wide_path(path)?;
    pattern.pop();
    if pattern.last() != Some(&92) {
        pattern.push(92);
    }
    pattern.extend_from_slice(&[42, 0]);
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: pattern is NUL-terminated and data is a correctly sized writable output.
    let first = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            (&mut data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    match first {
        Ok(handle) => {
            let handle = FindHandle(handle);
            let mut count = 0usize;
            loop {
                if count.is_multiple_of(64) && cancel.is_cancelled() {
                    return Ok(false);
                }
                count += 1;
                let length = data
                    .cFileName
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(data.cFileName.len());
                let name = &data.cFileName[..length];
                if name != [46] && name != [46, 46] {
                    visit(name, &data);
                }
                // SAFETY: live find handle and writable output retained for the entire loop.
                if let Err(error) = unsafe { FindNextFileW(handle.0, &mut data) } {
                    let error = FsError::windows(error, is_network(path));
                    if error.raw_code != 18 {
                        return Err(error);
                    } // ERROR_NO_MORE_FILES only
                    break;
                }
            }
        }
        Err(error) => {
            let error = FsError::windows(error, is_network(path));
            if error.raw_code != 2 {
                return Err(error);
            } // Empty directory after successful metadata read.
        }
    }
    Ok(!cancel.is_cancelled())
}
