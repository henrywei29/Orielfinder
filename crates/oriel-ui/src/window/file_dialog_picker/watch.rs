//! Cold pickers have no SettingsStore publisher. Arm before the first reread
//! so a replacement during HWND creation cannot be missed.
use super::*;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::Win32::{
    Storage::FileSystem::{
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    },
    System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE},
};

pub(super) struct Watch(Arc<OwnedHandle>);

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: the worker retains its own Arc until the wait has returned.
        let _ = unsafe { SetEvent(HANDLE(self.0.as_raw_handle())) };
    }
}

impl Watch {
    pub fn start(
        paths: AppPaths,
        mut publish: impl FnMut(Settings, bool) + Send + 'static,
    ) -> io::Result<Self> {
        // SAFETY: unnamed manual-reset event. Transfer sole ownership on success.
        let stop = unsafe {
            let event = CreateEventW(None, true, false, None).map_err(io::Error::other)?;
            Arc::new(OwnedHandle::from_raw_handle(event.0))
        };
        let worker = stop.clone();
        std::thread::Builder::new()
            .name("picker-settings".into())
            .spawn(move || {
                let file = paths.settings();
                let Some(dir) = file.parent() else { return };
                // SAFETY: borrowed, terminated local directory name. Only this thread closes the notification.
                let Ok(change) = (unsafe {
                    FindFirstChangeNotificationW(
                        &HSTRING::from(dir.as_os_str()),
                        false,
                        FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME,
                    )
                }) else {
                    return;
                };
                let handles = [HANDLE(worker.as_raw_handle()), change];
                let mut previous = None;
                let mut side = None;
                let stamp = |path: &Path| {
                    std::fs::metadata(path)
                        .ok()
                        .and_then(|m| Some((m.modified().ok()?, m.len())))
                };
                loop {
                    let current = stamp(&file);
                    let extras = (
                        stamp(&paths.folder_tags()),
                        stamp(&paths.favorites_snapshot()),
                    );
                    let sidebar_changed = side.is_some_and(|last| last != extras);
                    if previous != Some(current) || sidebar_changed {
                        if let Ok((settings, None)) = Settings::load(&file) {
                            // ReplaceFile may have completed while load retried a
                            // transient sharing violation. Never pair new data
                            // with the previous file's timestamp.
                            if current != stamp(&file) {
                                continue;
                            }
                            previous = Some(current);
                            side = Some(extras);
                            publish(settings, sidebar_changed);
                        }
                    }
                    // SAFETY: both handles live throughout the wait. Stop wins on simultaneous signals.
                    let result = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
                    if result.0 != WAIT_OBJECT_0.0 + 1 {
                        break;
                    }
                    // SAFETY: rearm before reading so edits during Settings::load remain observable.
                    if unsafe { FindNextChangeNotification(change) }.is_err() {
                        break;
                    }
                }
                // SAFETY: unique successful FindFirst handle, no outstanding wait.
                let _ = unsafe { FindCloseChangeNotification(change) };
            })?;
        Ok(Self(stop))
    }
}
