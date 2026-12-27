//! Volume discovery runs on a worker. Even asking for a bus can wake a sleeping disk.

use super::{journal, key};
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Storage::FileSystem::{
            BusType1394, BusTypeUsb, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
            STORAGE_BUS_TYPE,
        },
        System::{
            Diagnostics::Debug::{
                GetThreadErrorMode, SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE,
            },
            SystemInformation::GetSystemWindowsDirectoryW,
            WindowsProgramming::{DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
        },
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Drive {
    Internal(PathBuf),
    SelectedOnly(PathBuf),
    External(PathBuf),
}

fn is_external_drive(kind: u32, bus: Option<STORAGE_BUS_TYPE>) -> bool {
    // Fixed SD and MMC devices can be soldered to the motherboard.
    kind == DRIVE_REMOVABLE
        || (kind == DRIVE_FIXED && bus.is_some_and(|bus| [BusType1394, BusTypeUsb].contains(&bus)))
}

fn classify(
    root: PathBuf,
    windows: &Path,
    kind: u32,
    bus: Option<STORAGE_BUS_TYPE>,
) -> Option<Drive> {
    // Windows can boot from USB. Its files must stay in the watched index.
    if on_drive(windows, &root) {
        return Some(Drive::Internal(root));
    }
    if is_external_drive(kind, bus) {
        return Some(Drive::External(root));
    }
    match kind {
        DRIVE_FIXED => Some(Drive::Internal(root)),
        DRIVE_CDROM | DRIVE_RAMDISK => Some(Drive::SelectedOnly(root)),
        _ => None,
    }
}

fn drive_type_and_bus(root: PathBuf) -> Option<(PathBuf, u32, Option<STORAGE_BUS_TYPE>)> {
    // The questions below would go to the server, which may be gone.
    if oriel_core::settings::is_network_folder(&root) {
        return None;
    }
    let wide: Vec<_> = root.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: the NUL-terminated root lives throughout this call.
    let kind = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
    let bus = if kind == DRIVE_FIXED {
        journal::bus_type(&root).map(|bus| STORAGE_BUS_TYPE(bus as i32))
    } else {
        None
    };
    Some((root, kind, bus))
}

fn windows_directory() -> Option<PathBuf> {
    let mut buffer = [0u16; 260];
    // SAFETY: the writable slice supplies the buffer and its capacity in UTF-16 code units.
    let length = unsafe { GetSystemWindowsDirectoryW(Some(&mut buffer)) } as usize;
    if length == 0 || length >= buffer.len() {
        return None;
    }
    Some(OsString::from_wide(&buffer[..length]).into())
}

/// An unknown Windows drive makes the entire result unsafe to apply, even for an empty list.
pub fn classify_drives(
    windows_directory: Option<&Path>,
    drives: impl IntoIterator<Item = (PathBuf, u32, Option<STORAGE_BUS_TYPE>)>,
) -> Option<Vec<Drive>> {
    let windows = windows_directory.filter(|path| crate::is_local_drive_path(path))?;
    let drives = drives
        .into_iter()
        .filter_map(|(root, kind, bus)| classify(root, windows, kind, bus))
        .collect();
    Some(drives)
}

/// None means enumeration failed. A successful enumeration can still yield no selected drives.
pub fn connected(selected: Option<&[PathBuf]>) -> Option<Vec<Drive>> {
    let _quiet = Quiet::enter();
    // SAFETY: this query takes no pointers.
    let mask = unsafe { GetLogicalDrives() };
    let roots = logical_roots(mask, selected)?;
    classify_drives(
        windows_directory().as_deref(),
        roots.into_iter().filter_map(drive_type_and_bus),
    )
}

fn logical_roots(mask: u32, selected: Option<&[PathBuf]>) -> Option<Vec<PathBuf>> {
    if mask == 0 {
        return None;
    }
    let roots = (0..26)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| PathBuf::from(format!("{}:\\", (b'A' + i) as char)))
        .filter(|root| selected.is_none_or(|paths| paths.iter().any(|p| on_drive(p, root))))
        .collect();
    Some(roots)
}

fn on_drive(path: &Path, root: &Path) -> bool {
    key(path).starts_with(key(root))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Scope {
    /// Always passed to the service as Some, even if only external folders were selected.
    pub main: Vec<PathBuf>,
    pub external: Vec<ExternalFolders>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ExternalFolders {
    pub root: PathBuf,
    pub folders: Vec<PathBuf>,
}

impl ExternalFolders {
    pub fn identify(self, read_serial: impl FnOnce(&Path) -> Option<u32>) -> Option<Volume> {
        let serial = read_serial(&self.root).filter(|id| *id != 0)?;
        Some(Volume {
            serial,
            root: self.root,
            folders: self.folders,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    pub serial: u32,
    pub root: PathBuf,
    pub folders: Vec<PathBuf>,
}

pub fn scope(
    drives: &[Drive],
    selected: Option<&[PathBuf]>,
    excluded: &[PathBuf],
    include_external: bool,
) -> Scope {
    let mut result = Scope::default();
    for drive in drives {
        let root = match drive {
            Drive::SelectedOnly(_) if selected.is_none() => continue,
            Drive::External(_) if !include_external => continue,
            Drive::Internal(root) | Drive::SelectedOnly(root) | Drive::External(root) => root,
        };
        let defaults = std::slice::from_ref(root);
        let folders: Vec<_> = selected
            .unwrap_or(defaults)
            .iter()
            .filter(|path| on_drive(path, root))
            .filter(|path| !excluded.iter().any(|skip| on_drive(path, skip)))
            .cloned()
            .collect();
        if folders.is_empty() {
            continue;
        }
        if matches!(drive, Drive::External(_)) {
            result.external.push(ExternalFolders {
                root: root.clone(),
                folders,
            });
        } else {
            result.main.extend(folders);
        }
    }
    result
}

pub fn volume_serial(root: &Path) -> Option<u32> {
    let _quiet = Quiet::enter();
    let wide: Vec<_> = root.as_os_str().encode_wide().chain(Some(0)).collect();
    let path = PCWSTR(wide.as_ptr());
    let mut number = 0;
    // SAFETY: the NUL-terminated root and serial output live throughout the call.
    unsafe { GetVolumeInformationW(path, None, Some(&mut number), None, None, None) }.ok()?;
    Some(number)
}

/// Shared, metadata-only handle for a temporary removal notification.
pub fn open_for_notification(root: &Path, expected: u32) -> Option<std::fs::File> {
    let _quiet = Quiet::enter();
    let file = journal::device(root)?;
    // The letter can have been reassigned since discovery.
    (volume_serial(root)? == expected).then_some(file)
}

/// Suppress empty-media prompts only on the thread asking about the drive.
struct Quiet(THREAD_ERROR_MODE);

impl Quiet {
    fn enter() -> Self {
        // SAFETY: preserve the calling thread's other flags. No output pointer is needed.
        unsafe {
            let previous = THREAD_ERROR_MODE(GetThreadErrorMode());
            let _ = SetThreadErrorMode(previous | SEM_FAILCRITICALERRORS, None);
            Self(previous)
        }
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        // SAFETY: the guard stays on the calling thread.
        let _ = unsafe { SetThreadErrorMode(self.0, None) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Storage::FileSystem::{BusTypeMmc, BusTypeSd};

    fn disks() -> [Drive; 2] {
        [
            Drive::Internal(r"C:\".into()),
            Drive::External(r"E:\".into()),
        ]
    }

    #[test]
    fn default_scope_separates_usb_even_when_automatic_is_off() {
        for enabled in [false, true] {
            let plan = scope(&disks(), None, &[], enabled);
            assert_eq!(plan.main, [Path::new(r"C:\")]);
            assert_eq!(plan.external.len(), usize::from(enabled));
            if enabled {
                assert_eq!(plan.external[0].folders, [Path::new(r"E:\")]);
            }
        }
    }

    #[test]
    fn explicit_subfolders_never_expand_an_empty_main() {
        let local = PathBuf::from(r"C:\data");
        let usb = PathBuf::from(r"e:\photos");
        let both = [local.clone(), usb.clone()];
        for paths in [&both[..], &both[1..], &both[..1], &both[..0]] {
            let plan = scope(&disks(), Some(paths), &[], true);
            let main = paths.contains(&local).then_some(local.clone());
            assert_eq!(plan.main, main.as_slice());
            assert_eq!(plan.external.len(), usize::from(paths.contains(&usb)));
            if let Some(drive) = plan.external.first() {
                assert_eq!(drive.folders, std::slice::from_ref(&usb));
            }
        }
    }

    #[test]
    fn an_excluded_drive_is_never_started() {
        let excluded = [r"e:\".into()];
        let folders = [r"E:\photos".into()];
        for enabled in [false, true] {
            for selected in [None, Some(&folders[..])] {
                assert!(scope(&disks(), selected, &excluded, enabled)
                    .external
                    .is_empty());
            }
        }
    }

    #[test]
    fn external_buses_and_removable_media() {
        assert!(is_external_drive(DRIVE_REMOVABLE, None));
        assert!(is_external_drive(DRIVE_REMOVABLE, Some(BusTypeSd)));
        for bus in [BusType1394, BusTypeUsb] {
            assert!(is_external_drive(DRIVE_FIXED, Some(bus)));
            assert!(!is_external_drive(DRIVE_CDROM, Some(bus)));
        }
        for bus in [None, Some(11), Some(14), Some(15), Some(17)] {
            assert!(!is_external_drive(DRIVE_FIXED, bus.map(STORAGE_BUS_TYPE)));
        }
    }

    #[test]
    fn fixed_sd_and_mmc_stay_internal() {
        for bus in [BusTypeSd, BusTypeMmc] {
            let root = PathBuf::from(r"E:\");
            assert_eq!(
                classify_drives(
                    Some(Path::new(r"C:\Windows")),
                    [(root.clone(), DRIVE_FIXED, Some(bus))]
                ),
                Some(vec![Drive::Internal(root)]),
                "{bus:?}"
            );
        }
    }

    #[test]
    fn windows_drive_is_internal_regardless_of_type_or_bus() {
        let root = PathBuf::from(r"W:\");
        for (kind, bus) in [
            (DRIVE_FIXED, Some(BusTypeUsb)),
            (DRIVE_REMOVABLE, Some(BusTypeSd)),
            (DRIVE_REMOVABLE, None),
            (0, None),
        ] {
            let drives = classify_drives(
                Some(Path::new(r"w:\Windows")),
                [
                    (root.clone(), kind, bus),
                    (r"C:\".into(), DRIVE_FIXED, Some(BusTypeUsb)),
                ],
            )
            .unwrap();
            assert_eq!(
                drives,
                [
                    Drive::Internal(root.clone()),
                    Drive::External(r"C:\".into())
                ]
            );
            let plan = scope(&drives, None, &[], false);
            assert_eq!(plan.main, std::slice::from_ref(&root));
            assert!(plan.external.is_empty());
        }
    }

    #[test]
    fn unknown_windows_directory_is_a_failed_enumeration() {
        assert_eq!(classify_drives(None, []), None);
        for directory in [
            None,
            Some(Path::new("")),
            Some(Path::new(r"W:Windows")),
            Some(Path::new(r"\\server\share")),
        ] {
            assert_eq!(
                classify_drives(directory, [(r"C:\".into(), DRIVE_FIXED, None)]),
                None
            );
        }
    }

    #[test]
    fn system_windows_directory_provides_a_local_drive() {
        assert!(windows_directory().is_some_and(|path| crate::is_local_drive_path(&path)));
    }

    #[test]
    fn optical_and_ram_disks_only_contribute_selected_folders() {
        for kind in [5, 6] {
            let root = PathBuf::from(r"R:\");
            let folder = root.join("chosen");
            let drives = [classify(root, Path::new(r"C:\Windows"), kind, None).unwrap()];
            for enabled in [false, true] {
                assert_eq!(scope(&drives, None, &[], enabled), Scope::default());
                let paths = std::slice::from_ref(&folder);
                let selected = scope(&drives, Some(paths), &[], enabled);
                assert_eq!(selected.main, paths);
                assert!(selected.external.is_empty());
            }
        }
    }

    #[test]
    fn quiet_probes_preserve_and_restore_other_thread_flags() {
        use windows::Win32::System::Diagnostics::Debug::SEM_NOOPENFILEERRORBOX;

        // SAFETY: change only this test thread and restore its original mode on unwind.
        let _original = Quiet(THREAD_ERROR_MODE(unsafe { GetThreadErrorMode() }));
        unsafe { SetThreadErrorMode(SEM_NOOPENFILEERRORBOX, None) }.unwrap();
        {
            let _quiet = Quiet::enter();
            // SAFETY: reads only the current thread's flags.
            let mode = unsafe { GetThreadErrorMode() };
            assert_eq!(mode, (SEM_NOOPENFILEERRORBOX | SEM_FAILCRITICALERRORS).0);
        }
        // SAFETY: reads only the current thread's flags.
        assert_eq!(unsafe { GetThreadErrorMode() }, SEM_NOOPENFILEERRORBOX.0);
    }

    #[test]
    fn failed_drive_enumeration_is_distinct_from_an_empty_selection() {
        assert_eq!(logical_roots(0, None), None);
        assert_eq!(logical_roots(1, Some(&[])), Some(Vec::new()));
        assert_eq!(logical_roots(4, None), Some(vec![r"C:\".into()]));
    }

    #[test]
    fn empty_locked_and_unidentified_media_are_absent() {
        for serial in [None, Some(0)] {
            let plan = scope(&disks(), None, &[], true);
            let drive = plan.external.into_iter().next().unwrap();
            assert_eq!(drive.identify(|_| serial), None);
        }
        let windows = Path::new(r"C:\Windows");
        assert_eq!(classify("X".into(), windows, 1, None), None);
        assert_eq!(
            classify("X".into(), windows, DRIVE_FIXED, None),
            Some(Drive::Internal("X".into()))
        );
    }
}
