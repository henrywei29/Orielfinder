//! Volume discovery runs on a worker. Even asking for a bus can wake a sleeping disk.

use super::{journal, key};
use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Storage::FileSystem::{
            BusType1394, BusTypeMmc, BusTypeSd, BusTypeUsb, GetDriveTypeW, GetLogicalDrives,
            GetVolumeInformationW, STORAGE_BUS_TYPE,
        },
        System::{
            Diagnostics::Debug::{
                GetThreadErrorMode, SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE,
            },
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
    kind == DRIVE_REMOVABLE
        || (kind == DRIVE_FIXED
            && bus
                .is_some_and(|bus| [BusType1394, BusTypeUsb, BusTypeSd, BusTypeMmc].contains(&bus)))
}

fn classify(root: PathBuf, kind: u32, bus: Option<STORAGE_BUS_TYPE>) -> Option<Drive> {
    if is_external_drive(kind, bus) {
        return Some(Drive::External(root));
    }
    match kind {
        DRIVE_FIXED => Some(Drive::Internal(root)),
        DRIVE_CDROM | DRIVE_RAMDISK => Some(Drive::SelectedOnly(root)),
        _ => None,
    }
}

fn drive_type_and_bus(root: PathBuf) -> Option<Drive> {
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
    classify(root, kind, bus)
}

/// None means enumeration failed. A successful enumeration can still yield no selected drives.
pub fn connected(selected: Option<&[PathBuf]>) -> Option<Vec<Drive>> {
    let _quiet = Quiet::enter();
    // SAFETY: this query takes no pointers.
    let mask = unsafe { GetLogicalDrives() };
    let roots = logical_roots(mask, selected)?;
    Some(roots.into_iter().filter_map(drive_type_and_bus).collect())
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
        for bus in [4, 7, 12, 13] {
            assert!(is_external_drive(DRIVE_FIXED, Some(STORAGE_BUS_TYPE(bus))));
            assert!(!is_external_drive(DRIVE_CDROM, Some(STORAGE_BUS_TYPE(bus))));
        }
        for bus in [None, Some(11), Some(14), Some(15), Some(17)] {
            assert!(!is_external_drive(DRIVE_FIXED, bus.map(STORAGE_BUS_TYPE)));
        }
    }

    #[test]
    fn optical_and_ram_disks_only_contribute_selected_folders() {
        for kind in [5, 6] {
            let root = PathBuf::from(r"R:\");
            let folder = root.join("chosen");
            let drives = [classify(root, kind, None).unwrap()];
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
        assert_eq!(classify("X".into(), 1, None), None);
        assert_eq!(
            classify("X".into(), DRIVE_FIXED, None),
            Some(Drive::Internal("X".into()))
        );
    }
}
