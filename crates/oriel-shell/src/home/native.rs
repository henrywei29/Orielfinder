use super::*;
use crate::recycle::native::{children, display, next, owned_text, parse, wide};
use std::ffi::{OsStr, OsString};
use windows::core::{Interface, PCWSTR, PWSTR};
use windows::Win32::Storage::EnhancedStorage::PKEY_Home_IsPinned;
use windows::Win32::System::Diagnostics::Debug::{
    GetThreadErrorMode, SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE,
};
use windows::Win32::{
    Foundation::NO_ERROR,
    NetworkManagement::WNet::WNetGetConnectionW,
    Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
        FILE_FLAGS_AND_ATTRIBUTES,
    },
    System::SystemServices::{SFGAO_FILESYSTEM, SFGAO_FOLDER, SFGAO_STREAM},
    UI::Shell::*,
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
        quick_folders().map_err(|e| e.code().0)
    }
    fn known_folders(&mut self) -> Vec<QuickFolder> {
        [
            FOLDERID_Desktop,
            FOLDERID_Documents,
            FOLDERID_Downloads,
            FOLDERID_Pictures,
        ]
        .iter()
        .filter_map(|id| {
            // SAFETY: known-folder GUID and COM-allocated output, immediately freed.
            let path = PathBuf::from(owned_text(
                unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?,
            ));
            let name = known_name(&path);
            Some(QuickFolder { path, name })
        })
        .collect()
    }
}
fn known_name(path: &std::path::Path) -> String {
    if let Ok(path_wide) = wide(path.as_os_str()) {
        let mut info = SHFILEINFOW::default();
        // SAFETY: live NUL-terminated path and size-tagged output. DISPLAYNAME
        // requests no owned icon handle; this query runs on the Home worker.
        if unsafe {
            SHGetFileInfoW(
                PCWSTR(path_wide.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_DISPLAYNAME,
            )
        } != 0
        {
            let end = info
                .szDisplayName
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(info.szDisplayName.len());
            if end > 0 {
                return String::from_utf16_lossy(&info.szDisplayName[..end]);
            }
        }
    }
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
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
fn quick_folders() -> windows::core::Result<Vec<(QuickFolder, Option<bool>)>> {
    // Quick Access (Windows 10 / 11, pinned + frequent folders); the older
    // frequent-folders namespace fails with ERROR_NOT_FOUND on current Windows 11.
    let enumerator = [
        "shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}",
        "shell:::{3936E9E4-D92C-4EEE-A85A-BC16D5EA0D3B}",
    ]
    .into_iter()
    .find_map(|ns| parse(OsStr::new(ns)).and_then(|root| children(&root)).ok())
    .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
    // Canonical SDK property: {30C8EEF4-A832-41E2-AB32-E3C3CA28FD29}, pid 4.
    let mut folders = Vec::new();
    while let Some(item) = next(&enumerator)? {
        // SAFETY: every item is used on the enumerating STA, typed getter only;
        // optional IsPinned is absent on older Shell providers, not false.
        let candidate = unsafe {
            (|| -> windows::core::Result<Option<(QuickFolder, Option<bool>)>> {
                let attrs = item.GetAttributes(SFGAO_FILESYSTEM | SFGAO_FOLDER | SFGAO_STREAM)?;
                if !attrs.contains(SFGAO_FILESYSTEM | SFGAO_FOLDER) || attrs.contains(SFGAO_STREAM)
                {
                    return Ok(None);
                }
                let path = PathBuf::from(display(&item, SIGDN_FILESYSPATH)?);
                if path.as_os_str().is_empty() {
                    return Ok(None);
                }
                let name = display(&item, SIGDN_NORMALDISPLAY)
                    .unwrap_or_else(|_| {
                        OsString::from(path.file_name().unwrap_or(path.as_os_str()))
                    })
                    .to_string_lossy()
                    .into_owned();
                let item2: IShellItem2 = item.cast()?;
                // A registered key can still be absent on an individual item.
                // Check VT_EMPTY before GetBool so missing never becomes false.
                let is_pinned = item2
                    .GetProperty(&PKEY_Home_IsPinned)
                    .ok()
                    .filter(|value| !value.is_empty())
                    .and_then(|_| item2.GetBool(&PKEY_Home_IsPinned).ok())
                    .map(|value| value.as_bool());
                Ok(Some((QuickFolder { path, name }, is_pinned)))
            })()
        };
        if let Ok(Some(folder)) = candidate {
            folders.push(folder);
        }
    }
    Ok(folders)
}
