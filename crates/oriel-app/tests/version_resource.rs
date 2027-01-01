#![cfg(not(feature = "release"))]

use oriel_core::identity::CURRENT;
use std::{path::Path, ptr, slice};
use windows::{
    core::HSTRING,
    Win32::{
        Storage::FileSystem::{
            GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
        },
        UI::Shell::ExtractIconExW,
    },
};

#[test]
fn dev_executables_match_the_workspace_and_identity() {
    let app = Path::new(env!("CARGO_BIN_EXE_OrielFolderDev"));
    let descriptions = [
        "",
        " Thumbnail Host",
        " PDF Host",
        " Office Host",
        " Browser Host",
    ];
    for ((bin, original), suffix) in CURRENT.exe_mapping().into_iter().zip(descriptions) {
        let path = app.with_file_name(bin);
        if suffix.is_empty() {
            assert_eq!(path, app);
        } else if !path.try_exists().unwrap() {
            eprintln!(
                "Skipping {bin}: Cargo artifact missing next to {}",
                app.display()
            );
            continue;
        }
        check_resource(&path, original, suffix);
    }
}

fn check_resource(path: &Path, original: &str, suffix: &str) {
    eprintln!("Checking {}", path.display());
    let file = HSTRING::from(path.as_os_str());
    // SAFETY: the filename is terminated and the buffer has the reported size.
    let size = unsafe { GetFileVersionInfoSizeW(&file, None) };
    assert_ne!(size, 0, "missing VERSIONINFO for {original}");
    let mut data = vec![0u32; size.div_ceil(4) as usize];
    // SAFETY: data is DWORD-aligned and holds at least size bytes.
    unsafe { GetFileVersionInfoW(&file, 0, size, data.as_mut_ptr().cast()) }.unwrap();
    let query = |key: &str| {
        let mut value = ptr::null_mut();
        let mut len = 0;
        // SAFETY: the version block outlives all reads of the returned pointers.
        let ok = unsafe {
            VerQueryValueW(
                data.as_ptr().cast(),
                &HSTRING::from(key),
                &mut value,
                &mut len,
            )
        };
        assert!(ok.as_bool() && !value.is_null(), "{original}: {key}");
        (value, len as usize)
    };
    let (root, bytes) = query(r"\");
    assert_eq!(bytes, size_of::<VS_FIXEDFILEINFO>());
    // SAFETY: the root query returns a VS_FIXEDFILEINFO, with length checked above.
    let fixed = unsafe { root.cast::<VS_FIXEDFILEINFO>().read_unaligned() };
    let version = env!("CARGO_PKG_VERSION");
    for (ms, ls) in [
        (fixed.dwFileVersionMS, fixed.dwFileVersionLS),
        (fixed.dwProductVersionMS, fixed.dwProductVersionLS),
    ] {
        assert_eq!(
            format!("{}.{}.{}.{}", ms >> 16, ms & 0xffff, ls >> 16, ls & 0xffff),
            format!("{version}.0")
        );
    }
    let (translation, bytes) = query(r"\VarFileInfo\Translation");
    assert_eq!(bytes, 4);
    // SAFETY: one language/codepage pair, in the live version block.
    assert_eq!(
        unsafe { translation.cast::<[u16; 2]>().read_unaligned() },
        [0x409, 1200]
    );
    let field = |name: &str| {
        let (value, count) = query(&format!(r"\StringFileInfo\040904B0\{name}"));
        // SAFETY: string queries return count UTF-16 units including the terminator.
        let units = unsafe { slice::from_raw_parts(value.cast::<u16>(), count) };
        String::from_utf16(units.strip_suffix(&[0]).unwrap()).unwrap()
    };
    assert_eq!(field("FileVersion"), format!("{version}.0"));
    assert_eq!(field("ProductVersion"), version);
    assert_eq!(field("ProductName"), CURRENT.display_name);
    assert_eq!(
        field("FileDescription"),
        format!("{}{suffix}", CURRENT.display_name)
    );
    assert_eq!(field("InternalName"), original);
    assert_eq!(field("OriginalFilename"), original);
    assert_eq!(field("CompanyName"), "OrielFolder");
    assert_eq!(field("LegalCopyright"), "© 2026 OrielFolder");
    // SAFETY: -1 and null outputs only count icon groups, without creating handles.
    let icons = unsafe { ExtractIconExW(&file, -1, None, None, 0) };
    assert_ne!(icons, u32::MAX);
    assert_eq!(icons > 0, suffix.is_empty(), "{original}");
}
