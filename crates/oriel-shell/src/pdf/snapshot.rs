//! Snapshot creation and sweeping run on workers. Shutdown may release finished
//! Office snapshots on the calling thread.
use super::section::Section;
use oriel_core::identity;
use oriel_preview::pdf::{cache_child, cache_leaf, stale_snapshot, MAX_PDF_BYTES};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        FileDispositionInfo, FileDispositionInfoEx, FileIdInfo, GetFileInformationByHandleEx,
        SetFileInformationByHandle, DELETE, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO,
        FILE_DISPOSITION_INFO_EX, FILE_DISPOSITION_INFO_EX_FLAGS, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_READ_ATTRIBUTES,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    },
    System::Com::{CoCreateGuid, CoTaskMemFree},
    UI::Shell::{
        FOLDERID_Documents, FOLDERID_LocalAppData, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
        KF_FLAG_DONT_VERIFY,
    },
};

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct DirectoryId(u64, [u8; 16]);

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) struct SourceId(DirectoryId, u64, u64);

static LIVE: Mutex<Option<HashSet<DirectoryId>>> = Mutex::new(None);

pub struct Snapshot {
    staging: Staging,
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
        self.staging.directory()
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
        let mut input = open_source(source)?;
        let metadata = input.metadata()?;
        if metadata.len() > u64::from(MAX_PDF_BYTES) {
            return Err(SnapshotError::TooLarge);
        }
        let source_id = directory_id(&input)
            .ok()
            .map(|id| SourceId(id, metadata.last_write_time(), metadata.len()));

        let (staging, _pins) = Staging::create(root)?;
        let mut output = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(staging.directory().join("source.pdf"))?;
        let len = io::copy(
            &mut Read::by_ref(&mut input).take(u64::from(MAX_PDF_BYTES) + 1),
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
        Ok(Self {
            staging,
            section,
            source_id,
        })
    }
}

pub(crate) struct Staging {
    dir: PathBuf,
    id: DirectoryId,
    abandoned: bool,
}

impl Staging {
    fn create(root: &Path) -> io::Result<(Self, Vec<File>)> {
        if root
            .file_name()
            .is_none_or(|name| name != identity::CURRENT.preview_cache_dir_name)
        {
            return Err(refusal("invalid preview cache root"));
        }
        let mut pins = pin_directory_chain(root, true)?;
        // SAFETY: CoCreateGuid initializes a value and requires no COM apartment.
        let guid = unsafe { CoCreateGuid() }.map_err(io::Error::other)?;
        let dir = root.join(format!("{:032x}", guid.to_u128()));
        fs::create_dir(&dir)?;
        let guard = open_checked(&dir, false, true)?;
        let id = directory_id(&guard)?;
        pins.push(guard);
        crate::lock(&LIVE)
            .get_or_insert_with(HashSet::new)
            .insert(id);
        Ok((
            Self {
                dir,
                id,
                abandoned: false,
            },
            pins,
        ))
    }

    pub(crate) fn directory(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn open_converted_pdf(&self) -> io::Result<File> {
        let pins = pin_directory_chain(&self.dir, false)?;
        let directory = pins
            .last()
            .ok_or_else(|| refusal("missing snapshot directory"))?;
        if directory_id(directory)? != self.id {
            return Err(refusal("snapshot directory was replaced"));
        }
        OpenOptions::new()
            .read(true)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(self.dir.join("preview.pdf"))
    }

    pub(crate) fn unlink_open_converted_pdf(&self) -> io::Result<()> {
        cleanup_checked(&self.dir, self.id, true)
    }

    pub(crate) fn abandon(mut self) {
        // Release the live marker without deleting the directory.
        self.abandoned = true;
    }

    pub(crate) fn copy_office(
        root: &Path,
        source: &Path,
        format: oriel_preview::office::Format,
        cancelled: impl Fn() -> bool,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<(Self, File), SnapshotError> {
        let mut input = open_source(source)?;
        let meta = input.metadata()?;
        let limit = u64::from(MAX_PDF_BYTES);
        let total = meta.len();
        if total > limit {
            return Err(SnapshotError::TooLarge);
        }
        let (staging, _pins) = Self::create(root)?;
        let mut output = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .share_mode(0)
            .open(staging.dir.join(format.leaf()))?;
        let mut buffer = vec![0; 80 * 1024];
        let mut copied = 0;
        let mut last = Instant::now();
        progress(0, total);
        loop {
            if cancelled() {
                return Err(io::Error::from(io::ErrorKind::Interrupted).into());
            }
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            copied += count as u64;
            if copied > limit {
                return Err(SnapshotError::TooLarge);
            }
            output.write_all(&buffer[..count])?;
            if last.elapsed() >= Duration::from_millis(100) {
                progress(copied, total);
                last = Instant::now();
            }
        }
        if copied == 0 {
            return Err(SnapshotError::Empty);
        }
        progress(copied, total);
        Ok((staging, output))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.abandoned {
            cleanup(&self.dir, self.id);
        }
        if let Some(live) = crate::lock(&LIVE).as_mut() {
            live.remove(&self.id);
        }
    }
}

/// Used by both PDF snapshots and Office staging. Recheck the opened handle
/// before reading so a placeholder appearing after the preview stat is refused.
fn open_source(source: &Path) -> io::Result<File> {
    if oriel_core::location::VirtualLocation::from_path(source).is_some() {
        return Err(refusal("virtual document source"));
    }
    let file = OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL).0)
        .open(source)?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || oriel_preview::cloud_only(meta.file_attributes())
    {
        return Err(refusal("document placeholder or reparse point"));
    }
    Ok(file)
}

/// Resolves the cache root on a worker. A scope or a differing/ambiguous known
/// folder keeps Dev on the supplied LOCALAPPDATA, including smoke environments.
pub fn cache_root() -> io::Result<PathBuf> {
    let (local, scratch, isolated) = data_roots()?;
    Ok(identity::CURRENT.preview_cache_root(&local, scratch.as_deref(), isolated))
}

/// `marked-files` for annotation exports (same isolation rule as the cache; release and
/// non-scratch Dev use the user's Documents). Resolve on a worker.
pub fn marked_files_root() -> io::Result<PathBuf> {
    let (local, scratch, isolated) = data_roots()?;
    let documents = known_folder(&FOLDERID_Documents)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| refusal("missing Documents folder"))?;
    Ok(identity::CURRENT.marked_files_root(&documents, &local, scratch.as_deref(), isolated))
}

fn data_roots() -> io::Result<(PathBuf, Option<PathBuf>, bool)> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| refusal("missing or relative LOCALAPPDATA"))?;
    let dev = identity::CURRENT.exe_name == identity::DEV.exe_name;
    let scratch = Path::new(identity::DEV_SCRATCH);
    let isolated = !dev
        || identity::instance_scope().is_some()
        || std::env::args_os().any(|arg| arg == "--dev-localappdata")
        || known_folder(&FOLDERID_LocalAppData)
            .is_none_or(|known| !known.as_os_str().eq_ignore_ascii_case(local.as_os_str()));
    let scratch = (dev && !isolated && scratch.is_dir()).then(|| scratch.to_path_buf());
    Ok((local, scratch, isolated))
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    // SAFETY: Shell returns a COM-allocated string, released after copying it.
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT | KF_FLAG_DONT_VERIFY, None).ok()?;
        let path = std::ffi::OsString::from_wide(raw.as_wide());
        CoTaskMemFree(Some(raw.0.cast()));
        Some(path.into())
    }
}
use std::os::windows::ffi::OsStringExt;

/// Sweeps direct valid GUID children at least ten minutes old. Live snapshots in
/// this process are skipped. The caller supplies the v2 root, never a parent root.
pub fn sweep_stale(root: &Path) -> io::Result<usize> {
    sweep_stale_at(root, SystemTime::now())
}

pub(crate) fn sweep_stale_at(root: &Path, now: SystemTime) -> io::Result<usize> {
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
            match delete_checked(&path, dir, false) {
                Ok(()) => count += 1,
                Err(error) => warn(&error),
            }
        }
    }
    Ok(count)
}

fn cleanup(dir: &Path, expected: DirectoryId) {
    if let Err(e) = cleanup_checked(dir, expected, false) {
        if e.kind() != io::ErrorKind::NotFound {
            warn(&e);
        }
    }
}

fn cleanup_checked(dir: &Path, expected: DirectoryId, unlink_open_pdf: bool) -> io::Result<()> {
    let root = dir
        .parent()
        .filter(|root| cache_child(root, dir))
        .ok_or_else(|| refusal("not a v2 cache GUID child"))?;
    let _parents = pin_directory_chain(root, false)?;
    let pinned = open_checked(dir, true, true)?;
    if directory_id(&pinned)? != expected {
        return Err(refusal("snapshot directory was replaced"));
    }
    delete_checked(dir, pinned, unlink_open_pdf)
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

fn delete_checked(path: &Path, directory: File, unlink_open_pdf: bool) -> io::Result<()> {
    let mut leaves = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let reparse = entry.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;
        let leaf = entry.file_name();
        if !leaf
            .to_str()
            .is_some_and(|name| cache_leaf(name, kind.is_dir(), reparse))
        {
            return Err(refusal("unexpected preview cache entry"));
        }
        leaves.push((
            open_checked(&entry.path(), true, false)?,
            unlink_open_pdf && leaf == "preview.pdf",
        ));
    }
    for (leaf, unlink) in leaves {
        if unlink {
            unlink_open_file(leaf)?;
        } else {
            mark_deleted(leaf)?;
        }
    }
    mark_deleted(directory)
}

fn unlink_open_file(file: File) -> io::Result<()> {
    let disposition = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
            FILE_DISPOSITION_FLAG_DELETE.0 | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0,
        ),
    };
    // SAFETY: The allowlisted leaf is pinned by this delete handle. Closing it
    // removes the name while readers with an existing handle retain the data.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfoEx,
            (&disposition as *const FILE_DISPOSITION_INFO_EX).cast(),
            size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )?;
    }
    Ok(())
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
