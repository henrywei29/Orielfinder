use crate::automation::error;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::{
    core::Result,
    Win32::{
        Foundation::{ERROR_NO_MORE_FILES, FILETIME, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::{Diagnostics::ToolHelp::*, Threading::*},
    },
};

pub struct Process(OwnedHandle);

impl Process {
    /// Takes ownership of a valid process handle returned to this caller.
    pub unsafe fn from_handle(handle: HANDLE) -> Self {
        // SAFETY: The caller transfers the unique handle for CloseHandle on drop.
        Self(unsafe { OwnedHandle::from_raw_handle(handle.0) })
    }

    pub fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Result<Self> {
        // SAFETY: OpenProcess returns an owned handle on success.
        unsafe { OpenProcess(access, false, pid).map(|handle| Self::from_handle(handle)) }
    }

    pub fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }

    pub fn exited(&self, wait_ms: u32) -> Option<bool> {
        // SAFETY: The owned process handle remains live for the wait.
        match unsafe { WaitForSingleObject(self.handle(), wait_ms) } {
            WAIT_OBJECT_0 => Some(true),
            WAIT_TIMEOUT => Some(false),
            _ => None,
        }
    }

    pub fn start_time(&self) -> Result<u64> {
        let mut start = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: All output pointers and the owned handle remain live for the call.
        unsafe { GetProcessTimes(self.handle(), &mut start, &mut exit, &mut kernel, &mut user)? };
        Ok((u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime))
    }

    pub fn name(&self) -> Result<String> {
        let mut buf = [0_u16; 32768];
        let mut len = buf.len() as u32;
        // SAFETY: The buffer length and the owned handle remain valid.
        unsafe {
            QueryFullProcessImageNameW(
                self.handle(),
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
            )?;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit('\\')
            .next()
            .map(str::to_owned)
            .ok_or_else(|| error("missing process image"))
    }
}

pub fn snapshot() -> Result<Vec<(u32, String)>> {
    // SAFETY: The snapshot handle is owned for the duration of enumeration.
    unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?;
        let handle = OwnedHandle::from_raw_handle(handle.0);
        let handle = HANDLE(handle.as_raw_handle());
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        Process32FirstW(handle, &mut entry)?;
        let mut entries = Vec::new();
        loop {
            let end = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            entries.push((
                entry.th32ProcessID,
                String::from_utf16_lossy(&entry.szExeFile[..end]),
            ));
            match Process32NextW(handle, &mut entry) {
                Ok(()) => {}
                Err(e) if e.code().0 == (0x80070000 | ERROR_NO_MORE_FILES.0) as i32 => break,
                Err(e) => return Err(e),
            }
        }
        Ok(entries)
    }
}
