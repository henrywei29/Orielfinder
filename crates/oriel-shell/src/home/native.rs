use super::*;
use crate::recycle::native::wide;
use std::ffi::OsStr;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Diagnostics::Debug::{
    GetThreadErrorMode, SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE,
};
use windows::Win32::{
    Foundation::NO_ERROR,
    NetworkManagement::WNet::WNetGetConnectionW,
    Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    },
};

pub(super) struct NativeHome;
impl HomeBackend for NativeHome {
    fn drives(&mut self) -> Vec<DriveInfo> {
        // SAFETY: GetLogicalDrives is a read-only bitmask query, no output pointer.
        letters_from_mask(unsafe { GetLogicalDrives() })
            .into_iter()
            .filter_map(|letter| {
                let root = PathBuf::from(format!("{letter}:\\"));
                let path = wide(root.as_os_str()).ok()?;
                // SAFETY: live NUL-terminated drive root; only classifies the root.
                let kind = unsafe { GetDriveTypeW(PCWSTR(path.as_ptr())) };
                (kind != 1).then_some(DriveInfo {
                    root,
                    letter,
                    kind: kind_from_drive_type(kind),
                    label: String::new(),
                    unc: None,
                    total: None,
                    free: None,
                })
            })
            .collect()
    }
    fn detail_task(&mut self, drive: DriveInfo) -> Box<dyn FnOnce() -> DriveInfo + Send> {
        Box::new(move || drive_details(drive))
    }
    fn quick_folders(&mut self) -> Result<Vec<(QuickFolder, Option<bool>)>, i32> {
        crate::quick_access::native::folders().map_err(|e| e.code().0)
    }
    fn known_folders(&mut self) -> Vec<QuickFolder> {
        crate::quick_access::default_folders()
    }
}
fn drive_details(mut drive: DriveInfo) -> DriveInfo {
    let Ok(path) = wide(drive.root.as_os_str()) else {
        return drive;
    };
    let mut label = [0u16; 261];
    let (mut free, mut total) = (0, 0);
    // SAFETY: Win32 volume queries need no COM; all pointers/buffers remain live.
    // This helper owns plain drive data and a channel sender only, so can detach.
    // Preserve the helper's error mode and suppress empty-media dialogs on this
    // thread alone; never change process-wide error handling.
    unsafe {
        let previous = THREAD_ERROR_MODE(GetThreadErrorMode());
        if SetThreadErrorMode(previous | SEM_FAILCRITICALERRORS, None).is_err() {
            return drive; // Do not risk a modal system prompt when suppression fails.
        }
        if GetVolumeInformationW(
            PCWSTR(path.as_ptr()),
            Some(&mut label),
            None,
            None,
            None,
            None,
        )
        .is_ok()
        {
            drive.label = String::from_utf16_lossy(
                &label[..label.iter().position(|c| *c == 0).unwrap_or(label.len())],
            );
        }
        if GetDiskFreeSpaceExW(
            PCWSTR(path.as_ptr()),
            Some(&mut free),
            Some(&mut total),
            None,
        )
        .is_ok()
        {
            drive.total = Some(total);
            drive.free = Some(free);
        }
        if drive.kind == DriveKind::Network {
            let local = wide(OsStr::new(&format!("{}:", drive.letter)));
            if let Ok(local) = local {
                // UNC maximum is bounded by the Windows extended path limit.
                let mut unc = vec![0u16; 32768];
                let mut len = unc.len() as u32;
                if WNetGetConnectionW(PCWSTR(local.as_ptr()), PWSTR(unc.as_mut_ptr()), &mut len)
                    == NO_ERROR
                {
                    let end = unc.iter().position(|c| *c == 0).unwrap_or(unc.len());
                    drive.unc = Some(String::from_utf16_lossy(&unc[..end]));
                }
            }
        }
        // This thread is about to exit; a failed restore cannot affect another
        // thread's error mode. No callback or fallible early return occurs above.
        let _ = SetThreadErrorMode(previous, None);
    }
    drive
}
