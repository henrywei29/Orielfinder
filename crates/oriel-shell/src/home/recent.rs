//! Read-only Recent links, confined to the Home worker STA.
use super::{kind_from_drive_type, DriveKind, RecentItem, RecentItems};
use std::{
    os::windows::ffi::OsStringExt,
    path::{Component, Path, PathBuf, Prefix},
    time::UNIX_EPOCH,
};
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Storage::FileSystem::GetDriveTypeW,
        System::{Com::CoTaskMemFree, Registry::*},
        UI::Shell::{FOLDERID_Recent, SHGetKnownFolderPath, KF_FLAG_DONT_VERIFY},
    },
};

fn privacy_allows(read: impl Fn(HKEY, &str, &str) -> Option<u32>) -> bool {
    let policy = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
    read(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
        "Start_TrackDocs",
    ) != Some(0)
        && read(
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer",
            "ShowRecent",
        ) != Some(0)
        && [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .iter()
            .all(|&root| read(root, policy, "NoRecentDocsHistory") != Some(1))
}

pub(crate) fn directory() -> Option<PathBuf> {
    if !privacy_allows(|root, key, name| {
        let mut value = 0u32;
        let mut size = 4;
        // SAFETY: read only a DWORD into an initialized four-byte output.
        unsafe {
            RegGetValueW(
                root,
                &HSTRING::from(key),
                &HSTRING::from(name),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut value).cast()),
                Some(&mut size),
            )
            .is_ok()
            .then_some(value)
        }
    }) {
        return None;
    }
    if oriel_core::identity::CURRENT.exe_name == oriel_core::identity::DEV.exe_name {
        if let Some(path) = std::env::var_os("ORIEL_RECENT_DIR") {
            let path = PathBuf::from(path);
            return path.is_absolute().then_some(path);
        }
        if std::env::var_os("ORIEL_INSTANCE_SCOPE").is_some() {
            return None;
        }
    }
    if cfg!(test) {
        return None;
    }
    // SAFETY: Shell allocates the path on success. Copy it before freeing it once.
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Recent, KF_FLAG_DONT_VERIFY, None).ok()?;
        let dir = std::ffi::OsString::from_wide(raw.as_wide());
        CoTaskMemFree(Some(raw.0.cast()));
        Some(dir.into())
    }
}

// None means the target is missing. A second None means we deliberately
// skipped the probe or could not determine the type.
fn check_local(path: &Path) -> Option<Option<bool>> {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return Some(None);
    };
    let root = [u16::from(letter), 58, 92, 0];
    // SAFETY: classify a NUL-terminated local drive letter. Never probe UNC targets.
    let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
    if kind_from_drive_type(kind) != DriveKind::Fixed {
        return Some(None);
    }
    match path.metadata() {
        Ok(meta) => Some(Some(meta.is_dir())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(None),
    }
}

pub(super) fn read(
    mut history: RecentItems,
    sta: bool,
    current: &dyn Fn() -> bool,
) -> Vec<RecentItem> {
    history.retain_local(|item| current() && check_local(&item.path).is_some());
    let Some(dir) = sta
        .then(directory)
        .flatten()
        .and_then(|d| std::fs::read_dir(d).ok())
    else {
        return history.local().to_vec();
    };
    let mut links = Vec::new();
    for entry in dir.flatten() {
        if !current() {
            return Vec::new();
        }
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() || meta.is_symlink() {
            continue;
        }
        let Some(time) = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        else {
            continue;
        };
        links.push((time.as_millis() as u64, path));
    }
    links.sort_unstable_by(|a, b| b.cmp(a));
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (time, link) in links.into_iter().take(100) {
        if !current() {
            return Vec::new();
        }
        let Ok((path, is_dir)) = crate::fileops::stored_link(&link) else {
            continue;
        };
        if history.accepts_link(&path, time) && seen.insert(RecentItem::key(&path)) {
            let Some(local) = check_local(&path) else {
                continue;
            };
            // SetPath may leave WIN32_FIND_DATA empty. Reuse the mandatory fixed-disk
            // existence check in that case, never stat a remote or removable target.
            items.push(RecentItem {
                path,
                time,
                is_dir: is_dir.or(local).unwrap_or(false),
            });
            if items.len() == 20 {
                break;
            }
        }
    }
    history.merged(items)
}

#[test]
fn recent_privacy_switches_are_independent() {
    assert!(privacy_allows(|_, _, _| None));
    for (name, value) in [
        ("ShowRecent", 0),
        ("Start_TrackDocs", 0),
        ("NoRecentDocsHistory", 1),
    ] {
        assert!(!privacy_allows(|_, _, n| (n == name).then_some(value)));
    }
    assert!(!privacy_allows(|root, _, n| (root == HKEY_LOCAL_MACHINE
        && n == "NoRecentDocsHistory")
        .then_some(1)));
}
