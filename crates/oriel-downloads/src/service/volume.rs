use super::*;
use oriel_fs::index::drives::volume_serial;
use std::{collections::BTreeMap, fs, os::windows::ffi::OsStrExt};
use windows::{
    core::PCWSTR,
    Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives},
};

pub(super) trait Volumes: Send {
    fn roots(&self) -> BTreeMap<PathBuf, Option<u32>>;
    fn serial(&self, root: &Path) -> Option<u32>;
    fn available(&self, folder: &Path) -> Result<u64, Issue> {
        oriel_fs::disk_space(folder)
            .map(|s| s.available)
            .map_err(|_| Issue::Folder)
    }
}

pub(super) struct Local;

impl Local {
    fn is_local(root: &Path) -> bool {
        let wide: Vec<_> = root.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: terminated absolute drive root, valid through the call.
        matches!(unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) }, 2 | 3 | 6)
    }
}

impl Volumes for Local {
    fn serial(&self, root: &Path) -> Option<u32> {
        if !Self::is_local(root) {
            return None;
        }
        volume_serial(root).filter(|v| *v != 0)
    }

    fn roots(&self) -> BTreeMap<PathBuf, Option<u32>> {
        // SAFETY: no arguments. Only probe local data volumes, never mapped shares.
        let drives = unsafe { GetLogicalDrives() };
        let mut roots = BTreeMap::new();
        for letter in b'A'..=b'Z' {
            if drives & (1 << (letter - b'A')) == 0 {
                continue;
            }
            let root = PathBuf::from(format!("{}:\\", char::from(letter)));
            if Self::is_local(&root) {
                roots.insert(root.clone(), volume_serial(&root).filter(|v| *v != 0));
            }
        }
        roots
    }
}

pub(super) type Roots = BTreeMap<PathBuf, Option<u32>>;

pub(super) fn on_drive(path: &Path, root: &Path) -> bool {
    relative(path, root).is_some()
}

fn relative(folder: &Path, root: &Path) -> Option<PathBuf> {
    let path = folder
        .to_str()?
        .strip_prefix(r"\\?\")
        .unwrap_or(folder.to_str()?);
    let prefix = root.to_str()?;
    if !path.get(..prefix.len())?.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let rest = path.get(prefix.len()..)?;
    if !prefix.ends_with('\\') && !rest.is_empty() && !rest.starts_with('\\') {
        return None;
    }
    let rel = PathBuf::from(rest.trim_start_matches('\\'));
    if rel
        .components()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    Some(rel)
}

impl Book {
    pub fn resolve(&mut self, folder: &Path, roots: &Roots) -> Result<PathBuf, Issue> {
        if !oriel_fs::is_local_drive_path(folder) {
            return Err(Issue::UnknownVolume);
        }
        let mounted = roots
            .iter()
            .find_map(|(root, id)| relative(folder, root).map(|rel| (root, *id, rel)));
        let Some((serial, rel)) = self.bindings.get(folder) else {
            let (root, id, rel) = mounted.ok_or(Issue::Disconnected)?;
            let serial = id.ok_or(Issue::UnknownVolume)?;
            self.bindings
                .insert(folder.to_owned(), (serial, rel.clone()));
            return Ok(root.join(rel));
        };
        if let Some((root, Some(id), _)) = mounted {
            if id == *serial {
                return Ok(root.join(rel));
            }
        }
        let mut matches = roots.iter().filter(|(_, n)| **n == Some(*serial));
        let Some((root, _)) = matches.next() else {
            return Err(match mounted {
                Some((_, Some(_), _)) => Issue::WrongVolume,
                Some((_, None, _)) => Issue::UnknownVolume,
                None => Issue::Disconnected,
            });
        };
        if matches.next().is_some() {
            return Err(Issue::AmbiguousVolume);
        }
        Ok(root.join(rel))
    }
}

impl Engine {
    pub(super) fn checked_folder(&mut self, folder: &Path) -> Result<PathBuf, Issue> {
        let path = self.book.resolve(folder, &self.roots)?;
        let serial = self.book.bindings[folder].0;
        let root = self
            .roots
            .keys()
            .find(|root| relative(&path, root).is_some());
        if root.and_then(|root| self.volumes.serial(root)) == Some(serial) {
            return Ok(path);
        }
        self.roots = self.volumes.roots();
        self.book.resolve(folder, &self.roots)
    }
}

// Reject redirecting components as well as a redirected leaf. Never create parents.
pub(super) fn directory(folder: &Path, create: bool) -> Result<FileId, Issue> {
    let mut parts: Vec<_> = folder.ancestors().collect();
    parts.reverse();
    let mut id = None;
    for part in parts {
        if create && part == folder && !part.try_exists().map_err(|_| Issue::Folder)? {
            fs::create_dir(part).map_err(|_| Issue::Folder)?;
        }
        id = Some(files::directory_id(part).map_err(|_| Issue::Folder)?);
    }
    id.ok_or(Issue::Folder)
}
