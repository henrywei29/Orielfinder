//! Process-lifetime identity mutex; bounded forwarding to the running
//! instance's hub before any OLE initialization (M5.3), plus the `shell:` name
//! resolver used by the launch-argument rules.
use oriel_core::{
    identity::{instance_scope, scoped, CURRENT},
    ipc,
};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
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

/// The single-instance mutex name (Dev instance scope applied).
pub fn mutex_name() -> String {
    scoped(CURRENT.mutex_name, instance_scope().as_deref())
}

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
        let name = HSTRING::from(mutex_name());
        // SAFETY: owned handle closed by Drop; immutable name lives through the call.
        let result = unsafe {
            SetLastError(ERROR_SUCCESS);
            CreateMutexW(None, false, &name)
                .map(|handle| (handle, GetLastError() == ERROR_ALREADY_EXISTS))
        };
        Self::from_mutex_result(result)
    }
    /// This process holds the mutex (its hub is the forwarding receiver).
    pub fn owner(&self) -> bool {
        self.handle.is_some() && !self.existing
    }
    pub fn existing(&self) -> bool {
        self.existing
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
    /// Sends the request to the running instance's hub (message-only window,
    /// owner property checked). `Ok(false)` = no instance answered within 2 s.
    pub fn forward(&mut self, request: &ipc::Request) -> Result<bool> {
        if !self.existing {
            return Ok(false);
        }
        let bytes = ipc::encode_request(request).map_err(|e| Error::new(E_INVALIDARG, e))?;
        let data = COPYDATASTRUCT {
            dwData: ipc::COPYDATA_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        let (class, owner) = super::hub::hub_names();
        let class = HSTRING::from(class);
        let owner_property = HSTRING::from(owner);
        let deadline = Instant::now() + Duration::from_secs(2);
        // A prospective sender must not keep the dying owner's existence token
        // alive itself. Reacquire below so a concurrent close becomes a normal launch.
        self.close();
        loop {
            let (next, _) = Self::acquire(false);
            if next.owner() {
                *self = next;
                return Ok(false);
            }
            drop(next);
            // SAFETY: class is terminated; WM_COPYDATA owns a live buffer until the
            // bounded synchronous send returns. No COM, OLE or state borrows here.
            unsafe {
                let mut after = HWND::default();
                while let Ok(hwnd) = FindWindowExW(HWND_MESSAGE, after, &class, PCWSTR::null()) {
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

    fn close(&mut self) {
        if let Some(handle) = self.handle.take() {
            // SAFETY: this guard owns the handle. Existence, not thread ownership,
            // is the singleton token; no ReleaseMutex is needed.
            unsafe {
                let _ = CloseHandle(handle);
            }
        }
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        self.close();
    }
}

/// The raw process command line (`GetCommandLineW`), argv0 included.
pub fn command_line() -> Vec<u16> {
    // SAFETY: the returned pointer is process-owned, NUL-terminated and valid for
    // the process lifetime; it is copied immediately.
    unsafe {
        windows::Win32::System::Environment::GetCommandLineW()
            .as_wide()
            .to_vec()
    }
}

/// Read-only guard for integration tests: never send a path into a user's instance.
pub fn already_exists() -> Result<bool> {
    let name = HSTRING::from(mutex_name());
    // SAFETY: opens only an existing named object; no mutation or ownership claim.
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_ACCESS_RIGHTS(0x00100000), false, &name) {
            // non-colour: SYNCHRONIZE access right
            Ok(handle) => {
                let _ = CloseHandle(handle);
                Ok(true)
            }
            Err(_) if GetLastError() == ERROR_FILE_NOT_FOUND => Ok(false),
            Err(e) => Err(e),
        }
    }
}

/// `shell:<name>` → its file-system folder for the common known folders
/// (fixes 01 #4); anything else (virtual folders, unknown names) → `None`,
/// which the launch rules delegate to `explorer.exe`. No COM needed.
pub fn shell_folder(text: &str) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::*;
    let name = text.get(6..)?.trim_end_matches(['\\', '/']);
    let id = match name.to_ascii_lowercase().as_str() {
        "desktop" => FOLDERID_Desktop,
        "downloads" => FOLDERID_Downloads,
        "personal" | "documents" => FOLDERID_Documents,
        "my pictures" | "pictures" => FOLDERID_Pictures,
        "my music" | "music" => FOLDERID_Music,
        "my video" | "videos" => FOLDERID_Videos,
        "profile" => FOLDERID_Profile,
        "appdata" => FOLDERID_RoamingAppData,
        "local appdata" => FOLDERID_LocalAppData,
        "startup" => FOLDERID_Startup,
        "sendto" => FOLDERID_SendTo,
        "recent" => FOLDERID_Recent,
        "favorites" => FOLDERID_Favorites,
        "programs" => FOLDERID_Programs,
        "start menu" => FOLDERID_StartMenu,
        "templates" => FOLDERID_Templates,
        "public" => FOLDERID_Public,
        "windows" => FOLDERID_Windows,
        "system" => FOLDERID_System,
        "programfiles" => FOLDERID_ProgramFiles,
        "onedrive" => FOLDERID_SkyDrive,
        _ => return None,
    };
    // SAFETY: the returned buffer is NUL-terminated, copied before it is freed
    // exactly once with the COM allocator that produced it.
    unsafe {
        let raw = SHGetKnownFolderPath(&id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0 as *const _));
        resolved_folder(path)
    }
}

fn resolved_folder(path: PathBuf) -> Option<PathBuf> {
    // Let the loader validate redirected folders without blocking the UI on UNC I/O.
    (!path.as_os_str().is_empty()).then_some(path)
}

#[test]
fn s2_redirected_folder_defers_validation_to_loader() {
    // Missing local fixture stands in for an offline redirected folder without contacting a server.
    let path = PathBuf::from(r"D:\project\Orielfolder\oriel-tests\s2-absent-redirect");
    assert_eq!(resolved_folder(path.clone()), Some(path));
    assert_eq!(resolved_folder(PathBuf::new()), None);
}

/// Other `::{CLSID}` / unresolvable `shell:` targets go to Explorer; we never
/// activate (01 §参数完整表).
pub fn delegate_to_explorer(arg: &str) -> std::io::Result<()> {
    let windows =
        std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    std::process::Command::new(windows.join("explorer.exe"))
        .arg(arg)
        .spawn()
        .map(|_| ())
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
    #[test]
    fn shell_names_resolve_known_folders_and_reject_virtual_ones() {
        assert!(shell_folder("shell:Windows").is_some_and(|p| p.is_dir()));
        assert!(shell_folder("shell:windows\\").is_some());
        assert_eq!(shell_folder("shell:ControlPanelFolder"), None);
        assert_eq!(shell_folder("shell:"), None);
        assert_eq!(shell_folder("shell"), None);
    }
}
