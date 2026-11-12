//! Thread-confined Shell/WIC boundary, ported from rust-fastlist's icon path.
use crate::IconBitmap;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::marker::PhantomData;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path};
use std::rc::Rc;
use std::sync::OnceLock;
use windows::core::{w, Error, Interface, Result, PCWSTR};
use windows::Win32::Foundation::{GetLastError, E_FAIL, E_INVALIDARG};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
use windows::Win32::UI::Shell::{
    SHGetFileInfoW, SHGetImageList, ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
    SHELLEXECUTEINFOW, SHFILEINFOW, SHGFI_FLAGS, SHGFI_SYSICONINDEX, SHGFI_TYPENAME,
    SHGFI_USEFILEATTRIBUTES, SHIL_EXTRALARGE, SHIL_JUMBO, SHIL_LARGE, SHIL_SMALL,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, SW_SHOWNORMAL};

pub(crate) struct Apartment(PhantomData<Rc<()>>);

impl Apartment {
    pub(crate) fn initialize() -> Result<Self> {
        // SAFETY: called once on a newly spawned worker; no COM object exists yet.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        Ok(Self(PhantomData))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: guard is thread-confined, only created on successful init, and
        // worker_loop drops all COM interfaces before dropping this guard.
        unsafe {
            CoUninitialize();
        }
    }
}

struct OwnedIcon(HICON);

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        // SAFETY: GetIcon transfers one owned HICON, never shared or destroyed elsewhere.
        // Cleanup failure cannot be recovered during Drop.
        let _ = unsafe { DestroyIcon(self.0) };
    }
}

fn wide(text: &OsStr) -> Result<Vec<u16>> {
    let mut value: Vec<_> = text.encode_wide().collect();
    if value.is_empty() || value.contains(&0) {
        return Err(Error::from_hresult(E_INVALIDARG));
    }
    value.push(0);
    Ok(value)
}

pub(crate) fn path_key(path: &Path) -> Vec<u16> {
    // Preserve unpaired surrogates (legal in Windows paths), avoiding lossy-key collisions.
    let mut key = Vec::new();
    for character in char::decode_utf16(path.as_os_str().encode_wide()) {
        match character {
            Ok('/') => key.push(b'\\' as u16),
            Ok(ch) => {
                for lower in ch.to_lowercase() {
                    key.extend(lower.encode_utf16(&mut [0; 2]).iter().copied());
                }
            }
            Err(error) => key.push(error.unpaired_surrogate()),
        }
    }
    key
}

pub(crate) fn is_drive_root(path: &Path) -> bool {
    path.has_root()
        && matches!(path.components().next(), Some(Component::Prefix(_)))
        && path
            .components()
            .all(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
}

fn info(
    name: &OsStr,
    attributes: FILE_FLAGS_AND_ATTRIBUTES,
    flags: SHGFI_FLAGS,
) -> Result<SHFILEINFOW> {
    let name = wide(name)?;
    let mut info = SHFILEINFOW::default();
    // SAFETY: nul-terminated name and initialized output live for the synchronous call;
    // invoked only inside an initialized STA. SYSICONINDEX/TYPENAME do not return HICONs.
    let result = unsafe {
        SHGetFileInfoW(
            PCWSTR(name.as_ptr()),
            attributes,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    if result == 0 {
        // SAFETY: capture the thread-local error immediately after the failed API.
        let error = unsafe { GetLastError() };
        return Err(Error::new(
            if error.0 == 0 {
                E_FAIL
            } else {
                error.to_hresult()
            },
            "SHGetFileInfoW failed",
        ));
    }
    Ok(info)
}

pub(crate) fn type_info(ext: Option<&str>, type_name: bool) -> Result<SHFILEINFOW> {
    let (name, attributes) = match ext {
        Some(ext) => {
            if ext.contains(['\\', '/', ':', '\0']) {
                return Err(Error::from_hresult(E_INVALIDARG));
            }
            (
                if ext.is_empty() {
                    "file".to_string()
                } else {
                    format!("file.{ext}")
                },
                FILE_ATTRIBUTE_NORMAL,
            )
        }
        None => ("folder".to_string(), FILE_ATTRIBUTE_DIRECTORY),
    };
    info(
        OsStr::new(&name),
        attributes,
        SHGFI_USEFILEATTRIBUTES
            | if type_name {
                SHGFI_TYPENAME
            } else {
                SHGFI_SYSICONINDEX
            },
    )
}

pub(crate) fn file_index(path: &Path) -> Result<i32> {
    info(
        path.as_os_str(),
        FILE_FLAGS_AND_ATTRIBUTES(0),
        SHGFI_SYSICONINDEX,
    )
    .map(|i| i.iIcon)
}

pub(crate) fn open(path: &Path) -> Result<()> {
    let name = wide(path.as_os_str())?;
    let mut execute = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("open"),
        lpFile: PCWSTR(name.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: STA initialized; all strings/output remain live throughout NOASYNC call.
    // No process handle is requested; no ownership needs releasing afterwards.
    unsafe { ShellExecuteExW(&mut execute) }
}

pub(crate) fn image_list_for(px: u32) -> i32 {
    match px {
        0..=16 => SHIL_SMALL as i32,
        17..=32 => SHIL_LARGE as i32,
        33..=48 => SHIL_EXTRALARGE as i32,
        _ => SHIL_JUMBO as i32,
    }
}

pub(crate) struct Native {
    lists: HashMap<i32, IImageList>,
    wic: IWICImagingFactory,
}

// Shell lazily creates process-wide system lists. Simultaneous first lookups on
// two STAs reproduced a null list handle with a populated index (and E_HANDLE /
// E_OUTOFMEMORY from list APIs). Serialize only that bootstrap, outside every
// cache/queue mutex. Store no apartment-bound COM reference in the static.
static SYSTEM_LISTS: OnceLock<Result<()>> = OnceLock::new();

fn initialize_system_lists() -> Result<()> {
    SYSTEM_LISTS
        .get_or_init(|| {
            type_info(Some(""), false)?;
            for list in [SHIL_SMALL, SHIL_LARGE, SHIL_EXTRALARGE, SHIL_JUMBO] {
                // SAFETY: called by one initialized STA; temporary reference is dropped
                // on this same thread. Later workers obtain their own references.
                let _list = unsafe { SHGetImageList::<IImageList>(list as i32)? };
            }
            Ok(())
        })
        .clone()
}

impl Native {
    pub(crate) fn new() -> Result<Self> {
        initialize_system_lists()?;
        // SAFETY: worker's apartment was successfully initialized; factory remains
        // on that thread and is dropped before CoUninitialize.
        let wic = unsafe {
            CoCreateInstance(
                &CLSID_WICImagingFactory,
                None::<&windows::core::IUnknown>,
                CLSCTX_INPROC_SERVER,
            )?
        };
        Ok(Self {
            lists: HashMap::new(),
            wic,
        })
    }

    fn list(&mut self, size: i32) -> Result<IImageList> {
        if let Some(list) = self.lists.get(&size) {
            return Ok(list.clone());
        }
        // SAFETY: known SHIL identifier; returned COM reference stays in this STA.
        let list = unsafe { SHGetImageList::<IImageList>(size) }
            .map_err(|e| Error::new(e.code(), "SHGetImageList failed"))?;
        self.lists.insert(size, list.clone());
        Ok(list)
    }

    pub(crate) fn render(&mut self, index: i32, px: u32) -> Result<IconBitmap> {
        if index < 0 || !(1..=256).contains(&px) {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        let mut choice = image_list_for(px);
        let list = loop {
            let list = self.list(choice)?;
            let (mut width, mut height) = (0, 0);
            // SAFETY: valid per-thread image list and live output pointers.
            unsafe {
                list.GetIconSize(&mut width, &mut height)?;
            }
            if width >= px as i32 && height >= px as i32 {
                break list;
            }
            choice = match choice {
                x if x == SHIL_SMALL as i32 => SHIL_LARGE as i32,
                x if x == SHIL_LARGE as i32 => SHIL_EXTRALARGE as i32,
                x if x == SHIL_EXTRALARGE as i32 => SHIL_JUMBO as i32,
                _ => {
                    return Err(Error::new(
                        E_FAIL,
                        format!("image list too small: {width}x{height} for {px}"),
                    ))
                }
            };
        };
        // SAFETY: index came from the system image list; GetIcon returns an owned
        // HICON immediately wrapped in a guard, including all following error paths.
        let icon = OwnedIcon(
            unsafe { list.GetIcon(index, ILD_TRANSPARENT.0) }
                .map_err(|e| Error::new(e.code(), "IImageList::GetIcon failed"))?,
        );
        // SAFETY: icon lives through conversion; WIC object stays on the worker STA.
        let bitmap = unsafe { self.wic.CreateBitmapFromHICON(icon.0) }
            .map_err(|e| Error::new(e.code(), "CreateBitmapFromHICON failed"))?;
        let source: IWICBitmapSource = bitmap.cast()?;
        // SAFETY: live factory on its creating STA.
        let converter = unsafe { self.wic.CreateFormatConverter()? };
        // SAFETY: valid source, standard destination format, no palette required.
        unsafe {
            converter.Initialize(
                &source,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None::<&IWICPalette>,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )?;
        }
        let mut output: IWICBitmapSource = converter.cast()?;
        let (mut width, mut height) = (0, 0);
        // SAFETY: valid WIC source and live output pointers.
        unsafe {
            output.GetSize(&mut width, &mut height)?;
        }
        if width < px || height < px {
            return Err(Error::new(
                E_FAIL,
                format!("WIC icon too small: {width}x{height} for {px}"),
            ));
        }
        if width != px || height != px {
            // SAFETY: live factory in its STA; scaler remains local.
            let scaler = unsafe { self.wic.CreateBitmapScaler()? };
            // SAFETY: valid premultiplied source and positive, bounded dimensions.
            // Fant only downsamples here; never enlarge a small-list icon.
            unsafe {
                scaler.Initialize(&output, px, px, WICBitmapInterpolationModeFant)?;
            }
            output = scaler.cast()?;
        }
        let stride = px * 4;
        let mut pixels = vec![0; (stride * px) as usize];
        // SAFETY: whole image fits the exact allocated stride*height buffer; px<=256.
        unsafe {
            output.CopyPixels(std::ptr::null(), stride, &mut pixels)?;
        }
        Ok(IconBitmap {
            width: px,
            height: px,
            stride,
            pixels: pixels.into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStringExt;

    #[test]
    fn list_choice_never_uses_small_for_20_or_24() {
        for (px, list) in [
            (16, SHIL_SMALL),
            (20, SHIL_LARGE),
            (24, SHIL_LARGE),
            (32, SHIL_LARGE),
            (48, SHIL_EXTRALARGE),
            (49, SHIL_JUMBO),
        ] {
            assert_eq!(image_list_for(px), list as i32);
        }
    }

    #[test]
    fn case_insensitive_path_keys_preserve_surrogates() {
        assert_eq!(
            path_key(Path::new(r"C:\Windows\Ä.EXE")),
            path_key(Path::new("c:/windows/ä.exe"))
        );
        let a = std::ffi::OsString::from_wide(&[0xd800]);
        let b = std::ffi::OsString::from_wide(&[0xd801]);
        assert_ne!(path_key(Path::new(&a)), path_key(Path::new(&b)));
    }

    #[test]
    fn drive_and_share_roots_only() {
        for path in [r"C:\", r"C:/", r"\\?\C:\", r"\\server\share\"] {
            assert!(is_drive_root(Path::new(path)), "{path}");
        }
        for path in [r"C:\Windows", r"C:relative", r"\\server\share\folder"] {
            assert!(!is_drive_root(Path::new(path)), "{path}");
        }
    }
}
