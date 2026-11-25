//! Snapshot creation, release and sweep are synchronous worker-thread operations.
use super::section::Section;
use oriel_core::identity;
use oriel_preview::pdf::{cache_child, cache_leaf, stale_snapshot, MAX_PDF_BYTES};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        FileDispositionInfo, FileIdInfo, GetFileInformationByHandleEx, SetFileInformationByHandle,
        DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    },
    System::Com::{CoCreateGuid, CoTaskMemFree},
    UI::Shell::{
        FOLDERID_LocalAppData, SHGetKnownFolderPath, KF_FLAG_DEFAULT, KF_FLAG_DONT_VERIFY,
    },
};

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct DirectoryId(u64, [u8; 16]);

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) struct SourceId(DirectoryId, u64, u64);

static LIVE: Mutex<Option<HashSet<DirectoryId>>> = Mutex::new(None);

pub struct Snapshot {
    dir: PathBuf,
    id: DirectoryId,
    section: Section,
    source_id: Option<SourceId>,
}

#[derive(Debug)]
pub enum SnapshotError {
    TooLarge,
    Empty,
    Io(io::Error),
}

impl From<io::Error> for SnapshotError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl Snapshot {
    pub fn directory(&self) -> &Path {
        &self.dir
    }
    pub fn len(&self) -> u32 {
        self.section.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub(super) fn section(&self) -> &Section {
        &self.section
    }
    pub(super) fn source_id(&self) -> Option<SourceId> {
        self.source_id
    }

    pub fn create(root: &Path, source: &Path) -> Result<Self, SnapshotError> {
        if root
            .file_name()
            .is_none_or(|name| name != identity::CURRENT.preview_cache_dir_name)
        {
            return Err(refusal("invalid preview cache root").into());
        }
        let mut input = OpenOptions::new()
            .read(true)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
            .open(source)?;
        let metadata = input.metadata()?;
        if metadata.len() > u64::from(MAX_PDF_BYTES) {
            return Err(SnapshotError::TooLarge);
        }
        let source_id = directory_id(&input)
            .ok()
            .map(|id| SourceId(id, metadata.last_write_time(), metadata.len()));

        let _parents = pin_directory_chain(root, true)?;
        // SAFETY: CoCreateGuid initializes a value and requires no COM apartment.
        let guid = unsafe { CoCreateGuid() }.map_err(io::Error::other)?;
        let dir = root.join(format!("{:032x}", guid.to_u128()));
        fs::create_dir(&dir)?;
        let mut cleanup = PendingDirectory(None);
        let dir_guard = open_checked(&dir, false, true)?;
        let id = directory_id(&dir_guard)?;
        cleanup.0 = Some((dir.clone(), id));
        let mut output = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(dir.join("source.pdf"))?;
        let len = io::copy(
            &mut input.by_ref().take(u64::from(MAX_PDF_BYTES) + 1),
            &mut output,
        )?;
        drop(input);
        if len > u64::from(MAX_PDF_BYTES) {
            return Err(SnapshotError::TooLarge);
        }
        if len == 0 {
            return Err(SnapshotError::Empty);
        }

        output.rewind()?;
        let section = Section::from_reader(output, len as u32)?;
        crate::lock(&LIVE)
            .get_or_insert_with(HashSet::new)
            .insert(id);
        // Disarm the failure cleanup. Snapshot now owns the directory.
        cleanup.0 = None;
        Ok(Self {
            dir,
            id,
            section,
            source_id,
        })
    }
}

struct PendingDirectory(Option<(PathBuf, DirectoryId)>);

impl Drop for PendingDirectory {
    fn drop(&mut self) {
        if let Some((dir, id)) = self.0.as_ref() {
            cleanup(dir, *id);
        }
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        cleanup(&self.dir, self.id);
        if let Some(live) = crate::lock(&LIVE).as_mut() {
            live.remove(&self.id);
        }
    }
}

/// Resolves the cache root on a worker. A scope or a differing/ambiguous known
/// folder keeps Dev on the supplied LOCALAPPDATA, including smoke environments.
pub fn cache_root() -> io::Result<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| refusal("missing or relative LOCALAPPDATA"))?;
    let dev = identity::CURRENT.exe_name == identity::DEV.exe_name;
    let scratch = Path::new(r"D:\codex");
    let isolated = !dev
        || identity::instance_scope().is_some()
        || std::env::args_os().any(|arg| arg == "--dev-localappdata")
        || known_local_app_data()
            .is_none_or(|known| !known.as_os_str().eq_ignore_ascii_case(local.as_os_str()));
    Ok(identity::CURRENT.preview_cache_root(
        &local,
        (dev && !isolated && scratch.is_dir()).then_some(scratch),
        isolated,
    ))
}

fn known_local_app_data() -> Option<PathBuf> {
    // SAFETY: Shell returns a COM-allocated string, released after copying it.
    unsafe {
        let raw = SHGetKnownFolderPath(
            &FOLDERID_LocalAppData,
            KF_FLAG_DEFAULT | KF_FLAG_DONT_VERIFY,
            None,
        )
        .ok()?;
        let path = std::ffi::OsString::from_wide(raw.as_wide());
        CoTaskMemFree(Some(raw.0.cast()));
        Some(path.into())
    }
}
use std::os::windows::ffi::OsStringExt;

/// Sweeps direct valid GUID children at least ten minutes old. Live snapshots in
/// this process are skipped. The caller supplies the v2 root, never a parent root.
pub fn sweep_stale(root: &Path) -> io::Result<usize> {
    if root
        .file_name()
        .is_none_or(|name| name != identity::CURRENT.preview_cache_dir_name)
    {
        return Err(refusal("invalid preview cache root"));
    }
    let _parents = match pin_directory_chain(root, false) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        other => other?,
    };
    let now = SystemTime::now();
    let mut count = 0;
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        if !cache_child(root, &path) {
            continue;
        }
        let dir = match open_checked(&path, true, true) {
            Ok(dir) => dir,
            Err(error) => {
                warn(&error);
                continue;
            }
        };
        let age = dir
            .metadata()?
            .created()
            .ok()
            .and_then(|created| now.duration_since(created).ok());
        let id = match directory_id(&dir) {
            Ok(id) => id,
            Err(error) => {
                warn(&error);
                continue;
            }
        };
        let live = crate::lock(&LIVE)
            .as_ref()
            .is_some_and(|set| set.contains(&id));
        if stale_snapshot(live, age) {
            match delete_checked(&path, dir) {
                Ok(()) => count += 1,
                Err(error) => warn(&error),
            }
        }
    }
    Ok(count)
}

fn cleanup(dir: &Path, expected: DirectoryId) {
    let result = (|| {
        let root = dir
            .parent()
            .filter(|root| cache_child(root, dir))
            .ok_or_else(|| refusal("not a v2 cache GUID child"))?;
        let _parents = pin_directory_chain(root, false)?;
        let pinned = open_checked(dir, true, true)?;
        if directory_id(&pinned)? != expected {
            return Err(refusal("snapshot directory was replaced"));
        }
        delete_checked(dir, pinned)
    })();
    if let Err(e) = result {
        if e.kind() != io::ErrorKind::NotFound {
            warn(&e);
        }
    }
}

fn directory_id(file: &File) -> io::Result<DirectoryId> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: live handle and correctly sized writable output for FileIdInfo.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )?;
    }
    Ok(DirectoryId(info.VolumeSerialNumber, info.FileId.Identifier))
}

fn warn(error: &io::Error) {
    oriel_core::log::warn(&format!("pdf_snapshot_cleanup_refused {error}"));
}

fn refusal(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}

fn pin_directory_chain(path: &Path, create: bool) -> io::Result<Vec<File>> {
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(refusal("invalid cache path"));
    }
    let mut paths: Vec<_> = path.ancestors().collect();
    paths.reverse();
    let mut guards = Vec::with_capacity(paths.len());
    for part in paths {
        let guard = match open_checked(part, false, true) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && create && part.parent().is_some() => {
                match fs::create_dir(part) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                }
                open_checked(part, false, true)?
            }
            other => other?,
        };
        guards.push(guard);
    }
    Ok(guards)
}

fn open_checked(path: &Path, delete: bool, directory: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0 | if delete { DELETE.0 } else { 0 })
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(path)?;
    let attributes = file.metadata()?;
    if attributes.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || attributes.is_dir() != directory
    {
        return Err(refusal("unexpected type or reparse point in preview cache"));
    }
    Ok(file)
}

fn delete_checked(path: &Path, directory: File) -> io::Result<()> {
    let mut leaves = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let reparse = entry.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|name| cache_leaf(name, kind.is_dir(), reparse))
        {
            return Err(refusal("unexpected preview cache entry"));
        }
        leaves.push(open_checked(&entry.path(), true, false)?);
    }
    for leaf in leaves {
        mark_deleted(leaf)?;
    }
    mark_deleted(directory)
}

fn mark_deleted(file: File) -> io::Result<()> {
    let disposition = FILE_DISPOSITION_INFO {
        DeleteFile: true.into(),
    };
    // SAFETY: this is the same pinned file whose attributes were checked. The kernel
    // deletes it on close and refuses a nonempty directory. No recursive walk occurs.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )?;
    }
    Ok(())
}
