//! Process-lifetime identity mutex; bounded forwarding before any OLE initialization.
use oriel_core::{identity::CURRENT, ipc};
use std::{
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    time::{Duration, Instant},
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        System::{DataExchange::COPYDATASTRUCT, Threading::*},
        UI::WindowsAndMessaging::*,
    },
};

pub struct Instance {
    handle: Option<HANDLE>,
    pub existing: bool,
}
impl Instance {
    pub fn acquire(bypass: bool) -> (Self, Option<String>) {
        if bypass {
            return (
                Self {
                    handle: None,
                    existing: false,
                },
                None,
            );
        }
        let name = HSTRING::from(CURRENT.mutex_name);
        // SAFETY: owned handle closed by Drop; immutable name lives through the call.
        let result = unsafe {
            SetLastError(ERROR_SUCCESS);
            CreateMutexW(None, false, &name)
                .map(|handle| (handle, GetLastError() == ERROR_ALREADY_EXISTS))
        };
        Self::from_mutex_result(result)
    }
    fn from_mutex_result(result: Result<(HANDLE, bool)>) -> (Self, Option<String>) {
        match result {
            Ok((handle, existing)) => (
                Self {
                    handle: Some(handle),
                    existing,
                },
                None,
            ),
            Err(error) => {
                let existing = error.code() == HRESULT::from_win32(ERROR_ACCESS_DENIED.0);
                (
                    Self {
                        handle: None,
                        existing,
                    },
                    Some(format!(
                        "mutex unavailable; {}: {error}",
                        if existing {
                            "trying existing instance"
                        } else {
                            "starting without mutex"
                        }
                    )),
                )
            }
        }
    }
    pub fn forward(&self, folder: Option<&OsStr>) -> Result<bool> {
        if !self.existing {
            return Ok(false);
        }
        let path: Vec<_> = folder
            .map(|p| p.encode_wide().collect())
            .unwrap_or_default();
        let bytes = ipc::encode(&path).map_err(|e| Error::new(E_INVALIDARG, e))?;
        let data = COPYDATASTRUCT {
            dwData: ipc::COPYDATA_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        let class = HSTRING::from(CURRENT.window_class);
        let owner_property = HSTRING::from(CURRENT.mutex_name);
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            // SAFETY: class is terminated; WM_COPYDATA owns a live buffer until the
            // bounded synchronous send returns. No COM, OLE or state borrows here.
            unsafe {
                let mut after = HWND::default();
                while let Ok(hwnd) = FindWindowExW(HWND::default(), after, &class, PCWSTR::null()) {
                    after = hwnd;
                    if GetPropW(hwnd, &owner_property).is_invalid() {
                        continue;
                    }
                    let mut pid = 0;
                    GetWindowThreadProcessId(hwnd, Some(&mut pid));
                    // Foreground permission can legitimately be denied by Windows.
                    let _ = AllowSetForegroundWindow(pid);
                    let mut reply = 0;
                    let remaining = deadline
                        .saturating_duration_since(Instant::now())
                        .as_millis()
                        .min(250) as u32;
                    if SendMessageTimeoutW(
                        hwnd,
                        WM_COPYDATA,
                        WPARAM(0),
                        LPARAM(&data as *const _ as isize),
                        SMTO_ABORTIFHUNG | SMTO_BLOCK,
                        remaining.max(1),
                        Some(&mut reply),
                    )
                    .0 != 0
                        && reply == 1
                    {
                        return Ok(true);
                    }
                }
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        if let Some(handle) = self.handle {
            // SAFETY: the guard owns this handle; mutex existence, not thread ownership,
            // is the singleton token. No ReleaseMutex is needed.
            unsafe {
                let _ = CloseHandle(handle);
            }
        }
    }
}

/// Read-only guard for integration tests: never send a path into a user's instance.
pub fn already_exists() -> Result<bool> {
    let name = HSTRING::from(CURRENT.mutex_name);
    // SAFETY: opens only an existing named object; no mutation or ownership claim.
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_ACCESS_RIGHTS(0x00100000), false, &name) {
            Ok(handle) => {
                let _ = CloseHandle(handle);
                Ok(true)
            }
            Err(_) if GetLastError() == ERROR_FILE_NOT_FOUND => Ok(false),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mutex_access_denied_attempts_forwarding_and_other_errors_degrade() {
        let (denied, warning) = Instance::from_mutex_result(Err(Error::from_hresult(
            HRESULT::from_win32(ERROR_ACCESS_DENIED.0),
        )));
        assert!(denied.existing);
        assert!(denied.handle.is_none());
        assert!(warning.is_some());
        let (failed, warning) = Instance::from_mutex_result(Err(Error::from_hresult(E_FAIL)));
        assert!(!failed.existing);
        assert!(failed.handle.is_none());
        assert!(warning.is_some());
    }
}
