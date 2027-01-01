use crate::{source, Rule, Rules, Source};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io,
    mem::size_of,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows::{
    core::PCWSTR,
    Win32::{Foundation::HANDLE, Storage::FileSystem::*},
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FileId {
    pub volume: u64,
    pub number: [u8; 16],
}

/// Read the identity from the caller's open handle, including an undo's temporary file.
pub fn file_id(file: &File) -> io::Result<FileId> {
    handle_id(file)
}

/// Never delete a replacement, even when it has the same length and name.
pub fn discard_part(path: &Path, expected: FileId) -> io::Result<()> {
    if !path
        .file_name()
        .is_some_and(|s| s.to_string_lossy().ends_with(".oriel.part"))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let handle = OpenOptions::new()
        .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
        .custom_flags(FLAGS)
        .share_mode(FILE_SHARE_READ.0)
        .open(path)?;
    if file_id(&handle)? != expected
        || handle.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    delete_on_close(&handle)
}

pub(crate) fn handle_id(file: &impl AsRawHandle) -> io::Result<FileId> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: borrowed live handle, writable FileIdInfo of exactly the requested size.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )?;
    }
    Ok(FileId {
        volume: info.VolumeSerialNumber,
        number: info.FileId.Identifier,
    })
}

const FLAGS: u32 = FILE_FLAG_OPEN_NO_RECALL.0 | FILE_FLAG_OPEN_REPARSE_POINT.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderError {
    Network,
    Missing,
    NotDirectory,
    Inaccessible,
}

fn check_drive(path: &Path) -> Result<(), FolderError> {
    let text = path.to_str().ok_or(FolderError::Inaccessible)?;
    if !oriel_fs::is_local_drive_path(path) {
        return Err(if text.starts_with(r"\\") || text.starts_with("//") {
            FolderError::Network
        } else {
            FolderError::Inaccessible
        });
    }
    let drive = text.strip_prefix(r"\\?\").unwrap_or(text);
    let root: Vec<_> = drive.encode_utf16().take(3).chain(Some(0)).collect();
    // SAFETY: the absolute drive root has a trailing NUL and lives through the call.
    match unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } {
        2 | 3 | 6 => Ok(()),
        4 => Err(FolderError::Network),
        1 => Err(FolderError::Missing),
        _ => Err(FolderError::Inaccessible),
    }
}

/// Resolve once at selection time. Later writes must still reject new redirections.
pub fn resolve_folder(path: &Path) -> Result<PathBuf, FolderError> {
    let reason = |e: io::Error| match e.kind() {
        io::ErrorKind::NotFound => FolderError::Missing,
        io::ErrorKind::NotADirectory => FolderError::NotDirectory,
        _ => FolderError::Inaccessible,
    };
    check_drive(path)?;
    let resolved = fs::canonicalize(path).map_err(reason)?;
    check_drive(&resolved)?;
    let text = resolved.to_str().ok_or(FolderError::Inaccessible)?;
    let folder = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text));
    if !fs::metadata(&folder).map_err(reason)?.is_dir() {
        return Err(FolderError::NotDirectory);
    }
    directory_id(&folder).map_err(reason)?;
    Ok(folder)
}

fn local_directory(attributes: u32, tag: u32) -> bool {
    attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 && oriel_core::cloud::local_entry(attributes, tag)
}

pub fn directory_id(path: &Path) -> io::Result<FileId> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "local directory required");
    check_drive(path).map_err(|_| invalid())?;
    let dir = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags(FLAGS | FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)?;
    let meta = dir.metadata()?;
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        // SAFETY: query the same no-follow handle used for identity, never reopen by path.
        unsafe {
            GetFileInformationByHandleEx(
                HANDLE(dir.as_raw_handle()),
                FileAttributeTagInfo,
                (&mut info as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
                size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )?;
        }
    }
    if !local_directory(meta.file_attributes(), info.ReparseTag) {
        return Err(invalid());
    }
    file_id(&dir)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Download {
    pub path: PathBuf,
    pub id: FileId,
    pub size: u64,
    /// Windows FILETIME, in 100 ns ticks.
    pub modified: u64,
    pub site: String,
    pub rule: Rule,
    pub marked: bool,
}

pub(crate) fn temporary(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return true;
    };
    let name = name.to_string_lossy().to_ascii_lowercase();
    [".tmp", ".part", ".crdownload", ".download"]
        .iter()
        .any(|ext| name.ends_with(ext))
}

fn excluded(attrs: u32) -> bool {
    attrs
        & (FILE_ATTRIBUTE_HIDDEN
            | FILE_ATTRIBUTE_SYSTEM
            | FILE_ATTRIBUTE_DIRECTORY
            | FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
            .0
        != 0
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub created: u64,
    pub size: u64,
    pub modified: u64,
}

fn stamp(meta: Metadata) -> Option<Stamp> {
    if excluded(meta.file_attributes()) {
        return None;
    }
    Some(Stamp {
        created: meta.creation_time(),
        size: meta.len(),
        modified: meta.last_write_time(),
    })
}

pub(crate) fn inspect(path: &Path) -> io::Result<Option<Stamp>> {
    if temporary(path) {
        return Ok(None);
    }
    Ok(stamp(fs::symlink_metadata(path)?))
}

pub(crate) struct OpenFile {
    pub handle: File,
    pub id: FileId,
    pub stamp: Stamp,
}

impl OpenFile {
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::with_access(path, 0)
    }

    pub fn with_access(path: &Path, extra: u32) -> io::Result<Self> {
        // Deny active writers and replacement while inspecting the alternate stream.
        let file = OpenOptions::new()
            .access_mode(windows::Win32::Foundation::GENERIC_READ.0 | extra)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FLAGS)
            .open(path)?;
        let stamp = stamp(file.metadata()?).ok_or(io::ErrorKind::InvalidData)?;
        Ok(Self {
            id: file_id(&file)?,
            stamp,
            handle: file,
        })
    }

    pub fn site(&self, path: &Path) -> io::Result<Option<String>> {
        let source = source::read_stream(path)?;
        Ok(source.site().map(str::to_owned))
    }

    // Keep the exact checked file pinned through rename or disposition. A second
    // path lookup could otherwise move or delete a replacement.
    pub fn rename(&self, path: &Path) -> io::Result<()> {
        use std::os::windows::ffi::OsStrExt;
        let name: Vec<_> = path.as_os_str().encode_wide().collect();
        if name.len() > 32767 || name.contains(&0) || !path.is_absolute() {
            return Err(io::Error::other("invalid destination"));
        }
        let bytes = size_of::<FILE_RENAME_INFO>() + name.len() * 2;
        let mut storage = vec![0u64; bytes.div_ceil(8)];
        let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        // SAFETY: aligned zeroed header (ReplaceIfExists=false), plus enough
        // trailing space for every UTF-16 unit. Both buffers and handle are live.
        unsafe {
            (*info).FileNameLength = (name.len() * 2) as u32;
            std::ptr::copy_nonoverlapping(
                name.as_ptr(),
                std::ptr::addr_of_mut!((*info).FileName).cast(),
                name.len(),
            );
            SetFileInformationByHandle(
                HANDLE(self.handle.as_raw_handle()),
                FileRenameInfo,
                info.cast(),
                bytes as u32,
            )?;
        }
        Ok(())
    }

    pub fn delete_on_close(self) -> io::Result<()> {
        delete_on_close(&self.handle)
    }

    pub fn matched(&self, path: &Path, site: String, rules: &Rules) -> Option<Download> {
        let rule = rules.matching(&site)?;
        Some(Download {
            path: path.to_owned(),
            id: self.id,
            size: self.stamp.size,
            modified: self.stamp.modified,
            site,
            rule: rule.clone(),
            marked: true,
        })
    }
}

fn delete_on_close(handle: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO {
        DeleteFile: true.into(),
    };
    // SAFETY: the open handle pins the verified leaf through the call and close.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(handle.as_raw_handle()),
            FileDispositionInfo,
            std::ptr::from_ref(&info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )?;
    }
    Ok(())
}

pub fn read_source(path: &Path) -> io::Result<Source> {
    if inspect(path)?.is_none() {
        return Err(io::Error::other("excluded file"));
    }
    let _file = OpenFile::open(path)?;
    source::read_stream(path)
}

/// Read-only. Includes pre-activation files and never acknowledges them.
pub fn preview(folder: &Path, rules: &Rules) -> io::Result<Vec<Download>> {
    let folder = resolve_folder(folder).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("download folder: {e:?}"),
        )
    })?;
    let mut found = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if let Ok(Some(_)) = inspect(&path) {
            if let Ok(file) = OpenFile::open(&path) {
                if let Ok(Some(site)) = file.site(&path) {
                    found.extend(file.matched(&path, site, rules));
                }
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirected_desktop_accepts_only_local_cloud_directories() {
        let attrs = (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT).0;
        assert!(local_directory(attrs, 0x9000_301a));
        for tag in [0, 0xa000_0003, 0xa000_000c] {
            assert!(!local_directory(attrs, tag));
        }
        assert!(!local_directory(
            attrs | FILE_ATTRIBUTE_OFFLINE.0,
            0x9000_301a
        ));
        assert!(!local_directory(
            FILE_ATTRIBUTE_REPARSE_POINT.0,
            0x9000_301a
        ));
    }

    #[test]
    fn unsafe_entries_and_partial_names_are_excluded() {
        for attr in [
            FILE_ATTRIBUTE_HIDDEN,
            FILE_ATTRIBUTE_SYSTEM,
            FILE_ATTRIBUTE_DIRECTORY,
            FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_ATTRIBUTE_OFFLINE,
            FILE_ATTRIBUTE_RECALL_ON_OPEN,
            FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        ] {
            assert!(excluded(attr.0 | FILE_ATTRIBUTE_ARCHIVE.0));
        }
        for name in ["a.PART", "a.DOWNLOAD", ".tmp", "x.crdownload"] {
            assert!(temporary(Path::new(name)));
        }
    }
}
