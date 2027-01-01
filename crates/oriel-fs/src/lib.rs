//! UI-independent folder browsing. Blocking filesystem APIs belong on workers.
//! `FolderLoader` delivers generations through a callback; callers discard stale results.
//! No Shell or COM calls are made by this library.

pub mod archive;
mod cache;
pub mod cloud;
mod diff;
pub mod disk_usage;
mod entry;
mod enumerate;
mod error;
mod folder_size;
pub mod index;
mod loader;
pub mod network;
mod path;
pub mod remote;
pub mod route;
pub mod search;
mod sort;
mod watch_policy;
mod watcher;
pub mod wsl;

pub use cache::{FolderCache, RACY_MARGIN};
pub use diff::{diff_listings, DiffPlan, DiffRow};
pub use entry::{should_hide, Entry};
pub use enumerate::{
    count_children, directory_mtime, read_folder, read_subfolders, CancellationToken,
    FolderListing, Timings,
};
pub use error::{ErrorKind, FsError};
pub use folder_size::{folder_size, skips_size, FolderSizes, CONCURRENCY, MAX_DEPTH};
pub use loader::{FolderLoader, LoadOptions, LoadResult, LoadTicket};
pub use path::{
    disk_space, fold_name, is_drive_root, is_local_drive_path, parent, resolve_path,
    resolve_path_with, DiskSpace, PathError,
};
pub use sort::{
    compare_entries, compare_entries_by_type_keys, compare_entries_mixed, natural_sort_key,
    sort_entries, sort_entries_by_type, SortColumn, SortDirection, SortOrder,
};
pub use watch_policy::{WatchAction, WatchPolicy};
pub use watcher::{Change, ChangeKind, WatchEvent, Watcher};
pub mod git;

fn lower_worker_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };

    // SAFETY: the current thread's pseudo-handle is valid for this call.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}
