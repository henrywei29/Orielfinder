//! Known folders matched by resolved path, never by display name (03 §7.1).
//! Resolved once on a worker at startup (the Shell lookup costs a few ms cold),
//! so the first listing never waits for it.
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::OnceLock,
};
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

/// Worker → window: the known folders are resolved (re-apply the Downloads rule).
pub(crate) const WM_KNOWN_FOLDERS: u32 = WM_APP + 22;

static DOWNLOADS: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Starts resolving on a worker; `done` runs on that worker afterwards.
pub fn prefetch(done: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("known-folders".into())
        .spawn(move || {
            DOWNLOADS.get_or_init(resolve_downloads);
            done();
        });
    if spawned.is_err() {
        DOWNLOADS.get_or_init(resolve_downloads);
    }
}
/// The user's Downloads folder (redirections included); None while unresolved
/// or when it has no path. Never blocks.
pub fn downloads() -> Option<&'static Path> {
    DOWNLOADS.get()?.as_deref()
}

pub(crate) fn resolve_downloads() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    // SAFETY: the returned buffer is NUL-terminated, copied before it is freed
    // exactly once with the COM allocator that produced it.
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0 as *const _));
        (!path.as_os_str().is_empty()).then_some(path)
    }
}
