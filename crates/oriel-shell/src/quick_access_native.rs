use super::*;
use crate::recycle::native::{children, display, next, owned_text, parse};
use std::ffi::{CStr, OsStr, OsString};
use windows::{
    core::{Interface, PCSTR, PCWSTR},
    Win32::{
        Storage::EnhancedStorage::PKEY_Home_IsPinned,
        System::SystemServices::{SFGAO_FILESYSTEM, SFGAO_FOLDER, SFGAO_STREAM},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};
fn enumerate() -> windows::core::Result<IEnumShellItems> {
    // Quick Access (Windows 10 / 11, pinned + frequent folders); the older
    // frequent-folders namespace fails with ERROR_NOT_FOUND on current Windows 11.
    [
        "shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}",
        "shell:::{3936E9E4-D92C-4EEE-A85A-BC16D5EA0D3B}",
    ]
    .into_iter()
    .find_map(|ns| parse(OsStr::new(ns)).and_then(|root| children(&root)).ok())
    .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
}
pub(crate) fn folders() -> windows::core::Result<Vec<(QuickFolder, Option<bool>)>> {
    let enumerator = enumerate()?;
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
                if path.as_os_str().is_empty() || !path.is_dir() {
                    return Ok(None);
                }
                let name = display(&item, SIGDN_NORMALDISPLAY)
                    .unwrap_or_else(|_| {
                        OsString::from(path.file_name().unwrap_or(path.as_os_str()))
                    })
                    .to_string_lossy()
                    .into_owned();
                // A registered key can still be absent on an individual item.
                // Check VT_EMPTY before GetBool so missing never becomes false.
                let is_pinned = item.cast::<IShellItem2>().ok().and_then(|item2| {
                    item2
                        .GetProperty(&PKEY_Home_IsPinned)
                        .ok()
                        .filter(|value| !value.is_empty())
                        .and_then(|_| item2.GetBool(&PKEY_Home_IsPinned).ok())
                        .map(|value| value.as_bool())
                });
                Ok(Some((QuickFolder { path, name }, is_pinned)))
            })()
        };
        if let Ok(Some(folder)) = candidate {
            folders.push(folder);
        }
    }
    Ok(folders)
}

pub(super) fn known_paths() -> Vec<(KnownFolder, PathBuf)> {
    [
        (KnownFolder::Desktop, FOLDERID_Desktop),
        (KnownFolder::Downloads, FOLDERID_Downloads),
        (KnownFolder::Documents, FOLDERID_Documents),
        (KnownFolder::Pictures, FOLDERID_Pictures),
        (KnownFolder::Music, FOLDERID_Music),
        (KnownFolder::Videos, FOLDERID_Videos),
    ]
    .into_iter()
    .filter_map(|(kind, id)| {
        // SAFETY: owned_text frees the COM allocation on this thread.
        let text =
            owned_text(unsafe { SHGetKnownFolderPath(&id, KF_FLAG_DONT_VERIFY, None) }.ok()?);
        Some((kind, PathBuf::from(text)))
    })
    .collect()
}
struct Popup(HMENU);
impl Drop for Popup {
    fn drop(&mut self) {
        // SAFETY: this wrapper exclusively owns the popup.
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}
pub(super) fn invoke(path: &Path, pin: bool, verb: &CStr) -> windows::core::Result<()> {
    let item: IShellItem = if pin {
        parse(path.as_os_str())?.cast()?
    } else {
        let items = enumerate()?;
        let key = path_key(path);
        loop {
            let item = next(&items)?.ok_or_else(|| {
                windows::core::Error::from(windows::Win32::Foundation::ERROR_NOT_FOUND)
            })?;
            if display(&item, SIGDN_FILESYSPATH).is_ok_and(|p| path_key(Path::new(&p)) == key) {
                break item;
            }
        }
    };
    // SAFETY: the shell item and menu live on the same STA throughout.
    // The popup guard releases the handle on success and on every error path.
    unsafe {
        let menu: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject)?;
        let popup = Popup(CreatePopupMenu()?);
        menu.QueryContextMenu(popup.0, 0, 1, 0x7fff, CMF_NORMAL)?;
        let wide: Vec<_> = verb
            .to_bytes_with_nul()
            .iter()
            .copied()
            .map(u16::from)
            .collect();
        // The SDK defines these CMIC flags as aliases of the corresponding SEE flags.
        let command = CMINVOKECOMMANDINFOEX {
            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_UNICODE,
            lpVerb: PCSTR(verb.as_ptr().cast()),
            lpVerbW: PCWSTR(wide.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        menu.InvokeCommand(std::ptr::from_ref(&command).cast())
    }
}

pub(super) fn custom_icon(
    native: &mut crate::native::Native,
    path: &Path,
) -> Option<crate::IconBitmap> {
    use windows::core::PWSTR;
    let wide = crate::recycle::native::wide(path.as_os_str()).ok()?;
    let mut source = vec![0u16; 32768];
    let mut fields = SHFOLDERCUSTOMSETTINGS {
        dwSize: std::mem::size_of::<SHFOLDERCUSTOMSETTINGS>() as u32,
        dwMask: FCSM_ICONFILE,
        pszIconFile: PWSTR(source.as_mut_ptr()),
        cchIconFile: source.len() as u32,
        ..Default::default()
    };
    // SAFETY: read-only desktop.ini query. Both buffers live through the synchronous call.
    unsafe { SHGetSetFolderCustomSettings(&mut fields, PCWSTR(wide.as_ptr()), FCS_READ) }.ok()?;
    if source[0] == 0 {
        return None;
    }
    let index = crate::native::file_index(path).ok()?;
    native.render(index, 32).ok()
}
