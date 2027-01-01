//! Read-only discovery helpers for installed external downloaders.
//! Reads only Uninstall display metadata, `App Paths` and PE version resources;
//! never reads application settings, download history or credentials, and never writes.

use crate::registry::read_text;
use std::{
    fs,
    path::{Path, PathBuf},
    ptr, slice,
};
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::ERROR_SUCCESS,
        Storage::FileSystem::{
            GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
        },
        System::Registry::{
            RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
            KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY, REG_SAM_FLAGS,
        },
    },
};

const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const APP_PATHS_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UninstallEntry {
    pub key_name: String,
    pub display_name: String,
    pub display_version: Option<String>,
    pub install_location: Option<PathBuf>,
    pub display_icon: Option<String>,
}

struct OwnedKey(HKEY);

impl Drop for OwnedKey {
    fn drop(&mut self) {
        // SAFETY: `self.0` was opened by `RegOpenKeyExW` and is closed once here.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn open_read_key(root: HKEY, subkey: &str, view: REG_SAM_FLAGS) -> Option<OwnedKey> {
    let subkey = HSTRING::from(subkey);
    let mut handle = HKEY::default();
    // SAFETY: `root` is a predefined or live owned registry key, `subkey` is NUL-terminated.
    let status = unsafe { RegOpenKeyExW(root, &subkey, 0, KEY_READ | view, &mut handle) };
    (status == ERROR_SUCCESS).then_some(OwnedKey(handle))
}

/// Enumerates standard Windows Uninstall entries read-only, extracting only name,
/// version and install location/icon fields.
pub fn read_uninstall_entries() -> Vec<UninstallEntry> {
    let mut entries = Vec::new();
    let branches = [
        (HKEY_CURRENT_USER, REG_SAM_FLAGS(0)),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
    ];
    for (root, view) in branches {
        let Some(parent) = open_read_key(root, UNINSTALL_KEY, view) else {
            continue;
        };
        let mut index = 0u32;
        let mut name_buf = [0u16; 260];
        loop {
            let mut len = name_buf.len() as u32;
            // SAFETY: `parent.0` is live, and `name_buf` holds `len` UTF-16 code units.
            let status = unsafe {
                RegEnumKeyExW(
                    parent.0,
                    index,
                    PWSTR(name_buf.as_mut_ptr()),
                    &mut len,
                    None,
                    PWSTR::null(),
                    None,
                    None,
                )
            };
            if status != ERROR_SUCCESS {
                break;
            }
            index += 1;
            let key_name = String::from_utf16_lossy(&name_buf[..len as usize]);
            let Some(item) = open_read_key(parent.0, &key_name, view) else {
                continue;
            };
            let Some(display_name) = read_text(item.0, "", Some("DisplayName")) else {
                continue;
            };
            entries.push(UninstallEntry {
                key_name,
                display_name,
                display_version: read_text(item.0, "", Some("DisplayVersion")),
                install_location: read_text(item.0, "", Some("InstallLocation"))
                    .map(|s| PathBuf::from(s.trim_matches('"'))),
                display_icon: read_text(item.0, "", Some("DisplayIcon")),
            });
        }
    }
    entries
}

/// Resolves an executable name from `App Paths` read-only without searching `PATH` or drives.
pub fn read_app_path(exe_name: &str) -> Option<PathBuf> {
    if exe_name.is_empty() || exe_name.contains(['\\', '/', '\0']) {
        return None;
    }
    let subkey = format!(r"{APP_PATHS_KEY}\{exe_name}");
    let branches = [
        (HKEY_CURRENT_USER, REG_SAM_FLAGS(0)),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
    ];
    for (root, view) in branches {
        let Some(key) = open_read_key(root, &subkey, view) else {
            continue;
        };
        let Some(raw) = read_text(key.0, "", None) else {
            continue;
        };
        let cleaned = raw.trim().trim_matches('"');
        if cleaned.is_empty() {
            continue;
        }
        let candidate = PathBuf::from(cleaned);
        let resolved = if candidate.is_absolute() {
            candidate
        } else if let Some(dir) = read_text(key.0, "", Some("Path")) {
            let first_dir = dir
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .trim_matches('"');
            if first_dir.is_empty() {
                continue;
            }
            PathBuf::from(first_dir).join(candidate)
        } else {
            continue;
        };
        if resolved.is_absolute() && fs::symlink_metadata(&resolved).is_ok_and(|m| m.is_file()) {
            return Some(resolved);
        }
    }
    None
}

/// Reads the PE `VERSIONINFO` resource of a local executable without loading or running it.
pub fn read_exe_version(path: &Path) -> Option<String> {
    let file = HSTRING::from(path.as_os_str());
    // SAFETY: `file` is NUL-terminated and outlives the call.
    let size = unsafe { GetFileVersionInfoSizeW(&file, None) };
    if size == 0 || size > 1024 * 1024 {
        return None;
    }
    let mut data = vec![0u32; size.div_ceil(4) as usize];
    // SAFETY: `data` is DWORD-aligned and holds at least `size` bytes.
    unsafe { GetFileVersionInfoW(&file, 0, size, data.as_mut_ptr().cast()) }.ok()?;

    let mut pairs = vec![(0x0409u16, 0x04b0u16), (0x0409u16, 0x04e4u16)];
    if let Some((ptr, bytes)) = query_block(&data, r"\VarFileInfo\Translation") {
        if bytes >= 4 {
            // SAFETY: `bytes >= 4` guarantees at least one `[u16; 2]` pair in `data`.
            let [lang, cp] = unsafe { ptr.cast::<[u16; 2]>().read_unaligned() };
            pairs.insert(0, (lang, cp));
        }
    }
    for (lang, cp) in pairs {
        for field in ["ProductVersion", "FileVersion"] {
            let subblock = format!(r"\StringFileInfo\{lang:04x}{cp:04x}\{field}");
            if let Some(text) = query_string(&data, &subblock) {
                return Some(text);
            }
        }
    }

    let (root, bytes) = query_block(&data, r"\")?;
    if bytes < size_of::<VS_FIXEDFILEINFO>() {
        return None;
    }
    // SAFETY: root block holds a `VS_FIXEDFILEINFO` of at least `size_of::<VS_FIXEDFILEINFO>()` bytes.
    let fixed = unsafe { root.cast::<VS_FIXEDFILEINFO>().read_unaligned() };
    for (ms, ls) in [
        (fixed.dwProductVersionMS, fixed.dwProductVersionLS),
        (fixed.dwFileVersionMS, fixed.dwFileVersionLS),
    ] {
        if ms != 0 || ls != 0 {
            let (a, b, c, d) = (ms >> 16, ms & 0xffff, ls >> 16, ls & 0xffff);
            return Some(if d == 0 {
                format!("{a}.{b}.{c}")
            } else {
                format!("{a}.{b}.{c}.{d}")
            });
        }
    }
    None
}

fn query_block(data: &[u32], subblock: &str) -> Option<(*mut std::ffi::c_void, usize)> {
    let mut ptr = ptr::null_mut();
    let mut len = 0u32;
    let key = HSTRING::from(subblock);
    // SAFETY: `data` outlives the returned pointer and `key` is NUL-terminated.
    let ok = unsafe { VerQueryValueW(data.as_ptr().cast(), &key, &mut ptr, &mut len) };
    (ok.as_bool() && !ptr.is_null() && len > 0).then_some((ptr, len as usize))
}

fn query_string(data: &[u32], subblock: &str) -> Option<String> {
    let (ptr, count) = query_block(data, subblock)?;
    if count > 256 {
        return None;
    }
    // SAFETY: string queries in UTF-16 `VERSIONINFO` blocks return `count` u16 code units.
    let units = unsafe { slice::from_raw_parts(ptr.cast::<u16>(), count) };
    let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    let text = String::from_utf16(&units[..end]).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty() && !trimmed.chars().any(char::is_control)).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::test_root::TestDir;
    use std::process::Command;
    use windows::{
        core::PCWSTR,
        Win32::System::LibraryLoader::{BeginUpdateResourceW, EndUpdateResourceW, UpdateResourceW},
    };

    fn fixed_version_blob(major: u16, minor: u16, patch: u16, build: u16) -> Vec<u8> {
        let mut blob = Vec::with_capacity(92);
        blob.extend_from_slice(&92u16.to_le_bytes());
        blob.extend_from_slice(&52u16.to_le_bytes());
        blob.extend_from_slice(&0u16.to_le_bytes());
        for unit in "VS_VERSION_INFO\0".encode_utf16() {
            blob.extend_from_slice(&unit.to_le_bytes());
        }
        blob.extend_from_slice(&0u16.to_le_bytes());
        let ms = (u32::from(major) << 16) | u32::from(minor);
        let ls = (u32::from(patch) << 16) | u32::from(build);
        for word in [
            0xfeef_04bdu32,
            0x0001_0000,
            ms,
            ls,
            ms,
            ls,
            0x3f,
            0,
            0x0004_0004,
            1,
            0,
            0,
            0,
        ] {
            blob.extend_from_slice(&word.to_le_bytes());
        }
        assert_eq!(blob.len(), 92);
        blob
    }

    #[test]
    fn reads_pe_fixed_version_without_running_the_binary() {
        let dir = TestDir::new("external-downloaders", "pe-version");
        let src = dir.path().join("dummy.rs");
        let exe = dir.path().join("dummy-probe.exe");
        fs::write(&src, "fn main() { panic!(\"must never run\"); }\n").unwrap();
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        assert!(Command::new(rustc)
            .arg(&src)
            .arg("-o")
            .arg(&exe)
            .status()
            .unwrap()
            .success());
        let blob = fixed_version_blob(0, 6, 1, 0);
        let wide = HSTRING::from(exe.as_os_str());
        // SAFETY: updates only the freshly compiled PE inside `TestDir` and commits atomically.
        unsafe {
            let update = BeginUpdateResourceW(&wide, false).unwrap();
            UpdateResourceW(
                update,
                PCWSTR(std::ptr::without_provenance(16)),
                PCWSTR(std::ptr::without_provenance(1)),
                0x0409,
                Some(blob.as_ptr().cast()),
                blob.len() as u32,
            )
            .unwrap();
            EndUpdateResourceW(update, false).unwrap();
        }
        assert_eq!(read_exe_version(&exe).as_deref(), Some("0.6.1"));
    }
}
