//! Blocking worker entry points. Publish verified files by rename so readers never see a partial member.
use super::{code_page, native, passwords, unpacked, Key, NativeError};
use crate::ErrorKind;
use oriel_archive::{extract_with_password, safe_relative_path, ArchiveError, ArchiveIndex, Node};
use oriel_core::{
    identity::CURRENT,
    location::{archive_location, VirtualLocation},
};
use oriel_preview::PreviewType;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    ArchiveCorrupt,
    ArchiveEncrypted,
    WrongPassword,
    NotFound,
    Cancelled,
    Io,
    System(i32),
    Folder(ErrorKind),
}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::NotFound => Self::NotFound,
            io::ErrorKind::StorageFull => Self::Folder(ErrorKind::ArchiveDiskFull),
            _ => e.raw_os_error().map_or(Self::Io, Self::System),
        }
    }
}
impl From<ArchiveError> for Error {
    fn from(e: ArchiveError) -> Self {
        match e {
            ArchiveError::Unsupported => Self::Folder(ErrorKind::ArchiveUnsupported),
            ArchiveError::Encrypted => Self::ArchiveEncrypted,
            ArchiveError::Cancelled => Self::Cancelled,
            ArchiveError::MultiDisk => Self::Folder(ErrorKind::ArchiveMissingVolume),
            ArchiveError::EntryLimit | ArchiveError::DirectoryTooLarge => {
                Self::Folder(ErrorKind::ArchiveTooLarge)
            }
            ArchiveError::Io(io::ErrorKind::StorageFull, _) => {
                Self::Folder(ErrorKind::ArchiveDiskFull)
            }
            ArchiveError::Io(_, Some(code)) => io::Error::from_raw_os_error(code).into(),
            ArchiveError::Io(..) => Self::Io,
            _ => Self::ArchiveCorrupt,
        }
    }
}
fn check(cancel: &impl Fn() -> bool) -> Result<(), Error> {
    if cancel() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}
fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}
fn unique() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u32)
        .wrapping_add(NEXT.fetch_add(1, Ordering::Relaxed))
        .wrapping_add(std::process::id())
}
pub(super) fn ordinary(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & 0x400 == 0
}
fn directory(path: &Path) -> Result<PathBuf, Error> {
    match fs::create_dir(path) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
        _ => {}
    }
    let meta = fs::symlink_metadata(path)?;
    if !ordinary(&meta) || !meta.is_dir() {
        return Err(Error::Io);
    }
    Ok(path.to_owned())
}
pub(super) fn expired_dirs(base: &Path, prefix: &str, digits: usize) {
    if let Ok(items) = fs::read_dir(base) {
        for item in items.flatten() {
            let name = item.file_name();
            let Some(suffix) = name.to_str().and_then(|s| s.strip_prefix(prefix)) else {
                continue;
            };
            if suffix.len() != digits || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let path = item.path();
            if fs::symlink_metadata(&path).is_ok_and(|m| {
                m.is_dir()
                    && ordinary(&m)
                    && m.modified()
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > Duration::from_secs(3600))
            }) {
                let _ = fs::remove_dir_all(path);
            }
        }
    }
}
impl From<NativeError> for Error {
    fn from(e: NativeError) -> Self {
        e.0.into()
    }
}
impl From<i32> for Error {
    fn from(code: i32) -> Self {
        if code == -24 {
            Self::NotFound
        } else {
            NativeError::from(code).into()
        }
    }
}
/// The engine decodes a directly readable entry in memory, so larger ones go through a file.
pub(super) const DIRECT_LIMIT: u64 = 64 << 20;
/// Each direct read opens the archive again. Beyond this many, one ordered pass is cheaper.
const DIRECT_COUNT: usize = 16;
fn direct(node: &Node) -> bool {
    node.size <= DIRECT_LIMIT && node.native.as_ref().is_some_and(|n| n.direct)
}
/// An opened archive of any browsable format.
pub(super) struct Source {
    path: PathBuf,
    key: Key,
    file: File,
    password: Option<std::sync::Arc<passwords::Cached>>,
    protected: bool,
    pub(super) index: std::sync::Arc<ArchiveIndex>,
    pub(super) metrics: super::ListMetrics,
    /// Files of this batch that an ordered pass has already written.
    batch: Option<unpacked::Unpacked>,
}
impl Source {
    fn read(file: File, path: &Path, page: u32, cancel: &impl Fn() -> bool) -> Result<Self, Error> {
        let key = Key::new(path, &file.metadata()?, page);
        Self::read_layer(file, path, key, None, cancel)
    }
    fn read_layer(
        mut file: File,
        path: &Path,
        key: Key,
        identity: Option<&Key>,
        cancel: &impl Fn() -> bool,
    ) -> Result<Self, Error> {
        check(cancel)?;
        let password = passwords::get(identity.unwrap_or(&key));
        let (index, metrics) = super::load(path, &mut file, &key, password.as_deref(), cancel)?;
        Ok(Self {
            path: path.to_owned(),
            key,
            file,
            password,
            protected: index.encrypted,
            index,
            metrics,
            batch: None,
        })
    }
    fn read_error(&self, error: Error) -> Error {
        if matches!(error, Error::ArchiveCorrupt | Error::ArchiveEncrypted)
            && self.password.as_ref().is_some_and(|p| p.retry())
        {
            Error::ArchiveEncrypted
        } else {
            error
        }
    }
    /// Decode everything a batch needs in one ordered pass, unless single reads are cheaper.
    /// Individual failures are left for the entries themselves to report.
    fn prepare(
        &mut self,
        ids: &[usize],
        temp: &Path,
        cancel: &impl Fn() -> bool,
    ) -> Result<(), Error> {
        let nodes: Vec<_> = ids
            .iter()
            .map(|&id| self.index.node(id))
            .filter(|n| n.size != 0 && n.native.as_ref().is_some_and(|n| n.has_safe_path()))
            .collect();
        if nodes.is_empty()
            || nodes.len() <= DIRECT_COUNT && nodes.iter().all(|n| direct(n))
            || nodes.len() == 1 && self.index.summary().original <= unpacked::WHOLE_LIMIT
            || unpacked::covers(&self.key, &nodes, cancel)
        {
            return check(cancel);
        }
        let wanted = nodes
            .iter()
            .filter_map(|n| Some(&*n.native.as_ref()?.name))
            .collect();
        let (batch, result) = unpacked::unpack(
            &self.path,
            self.password.as_ref().map(|p| &p.secret),
            temp,
            Some(&wanted),
            cancel,
        )?;
        self.batch = Some(batch);
        let result = result.map_err(|e| self.read_error(e));
        match result {
            Err(Error::ArchiveCorrupt) if self.password.is_some() => result,
            Err(
                Error::ArchiveEncrypted
                | Error::Cancelled
                | Error::Folder(ErrorKind::ArchiveMissingVolume),
            ) => result,
            _ => Ok(()),
        }
    }
    fn write_native(
        &self,
        node: &Node,
        file: &mut File,
        temp: &Path,
        cancel: &impl Fn() -> bool,
    ) -> Result<(), Error> {
        let native = node.native.as_deref().ok_or(Error::NotFound)?;
        if !native.has_safe_path() {
            return Err(Error::ArchiveCorrupt);
        }
        if node.size == 0 {
            return Ok(());
        }
        if !direct(node) {
            return unpacked::with_file(
                (&self.path, self.password.as_ref().map(|p| &p.secret)),
                &self.key,
                &self.index,
                node,
                temp,
                cancel,
                |source| copy(&mut File::open(source)?, file, cancel),
            );
        }
        let mut size = 0;
        let mut crc = oriel_archive::Crc32::default();
        native::read(
            &self.path,
            &native.name,
            self.password.as_ref().map(|p| &p.secret),
            |bytes| {
                check(cancel)?;
                size += bytes.len() as u64;
                crc.update(bytes);
                file.write_all(bytes).map_err(Error::from)
            },
        )?;
        if size != node.size || native.crc.is_some_and(|expected| expected != crc.finish()) {
            return Err(Error::ArchiveCorrupt);
        }
        Ok(())
    }
    fn write(
        &mut self,
        id: usize,
        dest: &Path,
        root: &Path,
        temp: &Path,
        cancel: &impl Fn() -> bool,
    ) -> Result<(), Error> {
        let parent = dest.parent().ok_or(Error::Io)?;
        if !parent.canonicalize()?.starts_with(root.canonicalize()?) {
            return Err(Error::Io);
        }
        let index = self.index.clone();
        let node = index.node(id);
        if node.is_dir() {
            return Err(Error::NotFound);
        }
        if self.password.is_none() && node.native.as_ref().is_some_and(|m| m.encrypted) {
            return Err(Error::ArchiveEncrypted);
        }
        if let Some(batch) = &self.batch {
            if let Some(ready) = batch.file(node) {
                return Ok(fs::rename(ready, dest)?);
            }
            if node.size != 0 && !direct(node) {
                // The ordered pass already failed to reach it. Do not decode it all again.
                return Err(Error::ArchiveCorrupt);
            }
        }
        let (part, mut file) = loop {
            let path = parent.join(format!(".oriel-{:08x}.part", unique()));
            match File::create_new(&path) {
                Ok(f) => break (path, f),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        };
        let result = match &node.member {
            Some(member) => extract_with_password(
                &mut self.file,
                &mut file,
                member,
                node.size,
                cancel,
                (&mut vec![0; 65536], &mut vec![0; 65536]),
                self.password.as_ref().map(|p| passwords::borrow(&p.secret)),
            )
            .map_err(Error::from),
            None => self.write_native(node, &mut file, temp, cancel),
        };
        drop(file);
        let result = result.map_err(|e| self.read_error(e)).and_then(|()| {
            check(cancel)?;
            Ok(fs::rename(&part, dest)?)
        });
        if result.is_err() {
            let _ = fs::remove_file(part);
        }
        result
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Folder,
    Entry,
    Preview,
}

impl Target {
    /// The index takes precedence over a suffix, including a real folder called x.zip.
    fn nested_member(self, index: &ArchiveIndex, inner: &str) -> Option<(usize, usize)> {
        let mut boundaries = oriel_archive::archive_boundaries(inner).peekable();
        boundaries.peek()?;
        let direct = match self {
            Self::Folder => index.folder(inner),
            Self::Entry | Self::Preview => index.entry(inner),
        };
        if direct.is_some() {
            return None;
        }
        boundaries.find_map(|end| {
            let prefix = &inner[..end];
            let id = index.entry(prefix)?;
            (!index.node(id).is_dir() && index.folder(prefix).is_none()).then_some((end, id))
        })
    }
}

/// Compare leaf names from one directory. New-style sets count part1, part2, ...;
/// old-style sets continue after .rar with .r00 through .r99, .s00, and so on.
fn rar_companion(selected: &str, sibling: &str) -> bool {
    fn part(stem: &str) -> Option<(&str, &str)> {
        let (base, tail) = stem.rsplit_once('.')?;
        let digits = tail.get(4..)?;
        (tail[..4].eq_ignore_ascii_case("part")
            && !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit()))
        .then_some((base, digits))
    }
    let (Some((stem, ext)), Some((other, suffix))) =
        (selected.rsplit_once('.'), sibling.rsplit_once('.'))
    else {
        return false;
    };
    if !ext.eq_ignore_ascii_case("rar") {
        return false;
    }
    if let Some((base, digits)) = part(stem) {
        return suffix.eq_ignore_ascii_case("rar")
            && part(other).is_some_and(|(name, n)| {
                base.eq_ignore_ascii_case(name)
                    && (digits.len() == n.len()
                        || (!digits.starts_with('0') && !n.starts_with('0')))
            });
    }
    stem.eq_ignore_ascii_case(other)
        && matches!(
            suffix.as_bytes(),
            [b'r'..=b'z' | b'R'..=b'Z', b'0'..=b'9', b'0'..=b'9']
        )
}

/// Keep a single open file and index per physical archive for the whole selection.
pub(super) struct Sources {
    opened: HashMap<String, Source>,
    temp: Option<PathBuf>,
    open_root: Option<PathBuf>,
    // A failed listing (-22) means the directory itself was encrypted.
    locked: Option<(PathBuf, Key, bool)>,
    page: u32,
}

fn complete(path: &Path, size: u64) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| ordinary(&m) && m.is_file() && m.len() == size)
}

impl Sources {
    pub(super) fn new(temp: Option<&Path>) -> Self {
        Self {
            opened: HashMap::new(),
            temp: temp.map(Path::to_owned),
            open_root: None,
            locked: None,
            page: code_page(),
        }
    }

    fn open_member(
        &mut self,
        key: &str,
        inner: &str,
        id: usize,
        reuse: bool,
        cancel: &impl Fn() -> bool,
    ) -> Result<PathBuf, Error> {
        let zip = self.opened.get_mut(key).ok_or(Error::NotFound)?;
        if self.temp.is_none() {
            self.temp = Some(temp_root()?);
        }
        let temp = self.temp.as_deref().ok_or(Error::Io)?;
        // Sweep once, before opening any intermediate files. Later levels still need them.
        if self.open_root.is_none() {
            let root = directory(&temp.join(CURRENT.archive_open_dir))?;
            expired_dirs(&root, "", 16);
            self.open_root = Some(root);
        }
        let root = self.open_root.as_deref().ok_or(Error::Io)?;
        let version = hash(&format!(
            "{}|{}|{}",
            zip.key.path, zip.key.size, zip.key.modified
        ));
        let base = directory(&root.join(format!("{version:016x}")))?;
        let dest = destination(&base, inner, false)?;
        let size = zip.index.node(id).size;
        if !reuse || !complete(&dest, size) {
            match zip.write(id, &dest, &base, temp, cancel) {
                Ok(()) => {}
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                // Another reader may have published the same complete file first.
                Err(Error::System(_)) if reuse && complete(&dest, size) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(dest)
    }

    pub(super) fn resolve<'a>(
        &mut self,
        archive: &Path,
        mut inner: &'a str,
        target: Target,
        cancel: &impl Fn() -> bool,
    ) -> Result<(&mut Source, &'a str), Error> {
        let mut path = archive.to_owned();
        let mut identity: Option<Key> = None;
        let mut protected = false;
        for depth in 0..=8 {
            check(cancel)?;
            let key = path.to_string_lossy().to_lowercase();
            let zip = match self.opened.entry(key.clone()) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let file = File::open(&path)?;
                    let physical = Key::new(&path, &file.metadata()?, self.page);
                    match Source::read_layer(file, &path, physical, identity.as_ref(), cancel) {
                        Ok(src) => e.insert(src),
                        Err(Error::ArchiveEncrypted) => {
                            // An encrypted native directory has no index to inspect.
                            let id = match identity {
                                Some(id) => id,
                                None => Key::new(&path, &fs::metadata(&path)?, 0),
                            };
                            self.locked = Some((path, id, true));
                            return Err(Error::ArchiveEncrypted);
                        }
                        Err(e) => return Err(e),
                    }
                }
            };
            let index = &zip.index;
            let nested = target.nested_member(index, inner);
            protected |= index.encrypted;
            zip.protected = protected;
            if index.encrypted
                && zip.password.is_none()
                && (target != Target::Entry || depth != 0 || nested.is_some())
            {
                self.locked = Some((path, identity.unwrap_or_else(|| zip.key.clone()), false));
                return Err(Error::ArchiveEncrypted);
            }
            let Some((end, id)) = nested else {
                break;
            };
            if depth == 8 {
                return Err(Error::Folder(ErrorKind::ArchiveUnsupported));
            }
            let index = index.clone();
            let member = &inner[..end];
            // Keep the outer version across every re-materialization of a nested file.
            let logical = identity.get_or_insert_with(|| zip.key.clone());
            logical.path.push('|');
            logical.path.push_str(member);
            path = self.open_member(&key, member, id, true, cancel)?;
            let (parent, name) = member.rsplit_once('/').unwrap_or(("", member));
            if name
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("rar"))
            {
                let folder = index.folder(parent).ok_or(Error::NotFound)?;
                for &other in index.children(folder) {
                    check(cancel)?;
                    let node = index.node(other);
                    if other != id && !node.is_dir() && rar_companion(name, &node.name) {
                        self.open_member(&key, &index.inner_path(other), other, true, cancel)?;
                    }
                }
            }
            inner = inner[end..].trim_start_matches('/');
        }
        let key = path.to_string_lossy().to_lowercase();
        Ok((self.opened.get_mut(&key).ok_or(Error::NotFound)?, inner))
    }
}

pub(super) fn locked_layer(
    path: &Path,
    cancel: &impl Fn() -> bool,
) -> Result<Option<(PathBuf, Key, bool)>, Error> {
    check(cancel)?;
    let loc = archive_location(path);
    let (outer, inner) = loc
        .as_ref()
        .map_or((path, ""), |l| (Path::new(l.uri_prefix()), l.inner()));
    let mut sources = Sources::new(None);
    match sources.resolve(outer, inner, Target::Folder, cancel) {
        Err(Error::ArchiveEncrypted) => sources.locked.ok_or(Error::ArchiveEncrypted).map(Some),
        Err(e) => Err(e),
        Ok(_) => Ok(None),
    }
}

fn copy(from: &mut File, to: &mut File, cancel: &impl Fn() -> bool) -> Result<(), Error> {
    let mut buffer = vec![0; 1 << 20];
    loop {
        check(cancel)?;
        let count = from.read(&mut buffer)?;
        if count == 0 {
            return Ok(());
        }
        to.write_all(&buffer[..count])?;
    }
}
fn destination(root: &Path, inner: &str, folder: bool) -> Result<PathBuf, Error> {
    if !safe_relative_path(inner) {
        return Err(Error::ArchiveCorrupt);
    }
    let mut p = root.to_owned();
    let mut parts = inner.split('/').peekable();
    while let Some(part) = parts.next() {
        p.push(part);
        if folder || parts.peek().is_some() {
            directory(&p)?;
        }
    }
    Ok(p)
}
/// Reserve the Windows spelling of each archive path. Distinct ZIP names can
/// compare equal on NTFS (including a file and a directory with the same name).
fn batch_destination(
    root: &Path,
    names: &mut HashMap<(String, bool), PathBuf>,
    relative: &str,
    folder: bool,
) -> Result<PathBuf, Error> {
    if !safe_relative_path(relative) {
        return Err(Error::ArchiveCorrupt);
    }
    let mut parent = root.to_path_buf();
    let mut prefix = String::new();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        if !prefix.is_empty() {
            prefix.push('/')
        }
        prefix.push_str(part);
        let dir = folder || parts.peek().is_some();
        if let Some(existing) = names.get(&(prefix.clone(), dir)) {
            parent = existing.clone();
            continue;
        }
        let mut dest = parent.join(part);
        if dest.try_exists()? {
            let p = Path::new(part);
            dest = available_name(&parent, p, dir, &HashSet::new())?;
        }
        if dir {
            directory(&dest)?;
        }
        names.insert((prefix.clone(), dir), dest.clone());
        parent = dest;
    }
    Ok(parent)
}
fn available_name(
    parent: &Path,
    name: &Path,
    dir: bool,
    exported: &HashSet<String>,
) -> Result<PathBuf, Error> {
    let stem = if dir {
        name.file_name()
    } else {
        name.file_stem()
    }
    .and_then(|n| n.to_str())
    .ok_or(Error::Io)?;
    let extension = if dir {
        None
    } else {
        name.extension().and_then(|s| s.to_str())
    };
    for i in 2u64.. {
        let mut next = format!("{stem} ({i})");
        if let Some(ext) = extension {
            next.push('.');
            next.push_str(ext);
        }
        let path = parent.join(&next);
        if !exported.contains(&next.to_lowercase()) && !path.try_exists()? {
            return Ok(path);
        }
    }
    Err(Error::Io)
}
pub(super) fn staging_dir(temp: &Path) -> Result<PathBuf, Error> {
    loop {
        let p = temp.join(format!(
            "{}{:08x}",
            CURRENT.archive_staging_prefix,
            unique()
        ));
        match fs::create_dir(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
}
#[cfg(test)]
fn temp_root() -> Result<PathBuf, Error> {
    use oriel_core::test_root::TestDir;
    thread_local! {
        static TEMP: TestDir = TestDir::new("m83-staging", "nested");
    }
    Ok(TEMP.with(|dir| dir.path().to_owned()))
}
#[cfg(not(test))]
fn temp_root() -> Result<PathBuf, Error> {
    ["TEMP", "TMP"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .find(|p| p.is_absolute())
        .ok_or(Error::Io)
}
pub fn contains_archive(paths: &[PathBuf]) -> bool {
    paths.iter().any(|p| archive_location(p).is_some())
}

pub fn materialize_entries(
    paths: &[PathBuf],
    cancel: impl Fn() -> bool,
) -> Result<Vec<PathBuf>, Error> {
    if !contains_archive(paths) {
        return Ok(paths.to_vec());
    }
    materialize_in(&temp_root()?, paths, &cancel)
}
fn materialize_in(
    temp: &Path,
    paths: &[PathBuf],
    cancel: &impl Fn() -> bool,
) -> Result<Vec<PathBuf>, Error> {
    let mut ready = Vec::new();
    let mut missing_volume = false;
    let mut encrypted = false;
    let mut sources = Sources::new(Some(temp));
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    let mut by_path = HashMap::new();
    let mut by_leaf = HashMap::new();
    for p in paths {
        let Some(loc) = archive_location(p) else {
            ready.push(p.clone());
            continue;
        };
        if !safe_relative_path(loc.inner()) {
            continue;
        }
        let (zip, inner) = match sources.resolve(
            Path::new(loc.uri_prefix()),
            loc.inner(),
            Target::Entry,
            cancel,
        ) {
            Ok(result) => result,
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(Error::ArchiveEncrypted) => return Err(Error::ArchiveEncrypted),
            Err(e) => {
                missing_volume |= e == Error::Folder(ErrorKind::ArchiveMissingVolume);
                continue;
            }
        };
        let group = *by_path.entry(zip.key.path.clone()).or_insert_with(|| {
            groups.push((zip.key.path.clone(), vec![]));
            groups.len() - 1
        });
        let leaf = inner.rsplit('/').next().unwrap_or("").to_lowercase();
        *by_leaf.entry(leaf).or_insert(0usize) += 1;
        groups[group].1.push(inner.into());
    }
    if !groups.is_empty() {
        expired_dirs(temp, CURRENT.archive_staging_prefix, 8);
    }
    let mut exported: HashSet<String> = ready
        .iter()
        .filter_map(|p| p.file_name())
        .map(|s| s.to_string_lossy().to_lowercase())
        .collect();
    for (archive, selection) in groups {
        check(cancel)?;
        let mut zip = sources.opened.remove(&archive).ok_or(Error::NotFound)?;
        let mut root = None;
        let selected: HashSet<_> = selection.iter().cloned().collect();
        let mut visited = HashSet::new();
        let mut names = HashMap::new();
        let mut exports = Vec::new();
        if zip.index.native {
            let index = &zip.index;
            let mut files: Vec<_> = selection.iter().filter_map(|s| index.entry(s)).collect();
            let mut next = 0;
            while let Some(&id) = files.get(next) {
                files.extend(index.children(id));
                next += 1;
            }
            files.retain(|&id| !index.node(id).is_dir());
            match zip.prepare(&files, temp, cancel) {
                Err(Error::Folder(ErrorKind::ArchiveMissingVolume)) => {
                    missing_volume = true;
                    continue;
                }
                result => result?,
            }
        }
        for inner in selection {
            check(cancel)?;
            if inner.match_indices('/').any(|(i, _)| {
                selected.contains(&inner[..i]) && zip.index.folder(&inner[..i]).is_some()
            }) {
                continue;
            }
            let Some(id) = zip.index.entry(&inner) else {
                continue;
            };
            if root.is_none() {
                root = Some(staging_dir(temp)?);
            }
            let base = root.as_deref().unwrap();
            let mut todo = vec![(id, zip.index.inner_path(id))];
            let mut selected = None;
            while let Some((child, relative)) = todo.pop() {
                check(cancel)?;
                if !visited.insert(child) {
                    continue;
                }
                let folder = zip.index.node(child).is_dir();
                let Ok(dest) = batch_destination(base, &mut names, &relative, folder) else {
                    continue;
                };
                if folder {
                    todo.extend(
                        zip.index
                            .children(child)
                            .iter()
                            .map(|&c| (c, format!("{relative}/{}", zip.index.node(c).name))),
                    );
                } else {
                    if dest.exists() {
                        continue;
                    }
                    match zip.write(child, &dest, base, temp, cancel) {
                        Ok(()) => {}
                        Err(Error::Cancelled) => return Err(Error::Cancelled),
                        Err(e @ (Error::ArchiveEncrypted | Error::ArchiveCorrupt))
                            if zip.password.is_some() =>
                        {
                            return Err(e)
                        }
                        Err(e) => {
                            encrypted |= e == Error::ArchiveEncrypted;
                            missing_volume |= e == Error::Folder(ErrorKind::ArchiveMissingVolume);
                            continue;
                        }
                    }
                }
                if child == id {
                    selected = Some(dest);
                }
            }
            if let Some(path) = selected {
                let leaf = inner.rsplit('/').next().unwrap_or("").to_lowercase();
                exports.push((path, by_leaf.get(&leaf).copied().unwrap_or(0) > 1));
            }
        }
        // HDROP consumers copy each supplied basename. For ambiguous selections hand them
        // the selected branches, e.g. a/ and b/ containing their respective same.txt.
        if let Some(base) = root {
            let mut branches = HashSet::new();
            for (p, ambiguous) in &exports {
                if *ambiguous {
                    if let Ok(relative) = p.strip_prefix(&base) {
                        if let Some(top) = relative.components().next() {
                            branches.insert(base.join(top));
                        }
                    }
                }
            }
            let mut emitted = HashSet::new();
            for (p, _) in exports {
                let top = p
                    .strip_prefix(&base)
                    .ok()
                    .and_then(|r| r.components().next())
                    .map(|c| base.join(c));
                let output = top.filter(|t| branches.contains(t)).unwrap_or(p);
                if !emitted.insert(output.clone()) {
                    continue;
                }
                let leaf = output.file_name().ok_or(Error::Io)?;
                if exported.insert(leaf.to_string_lossy().to_lowercase()) {
                    ready.push(output);
                } else {
                    let alias = available_name(
                        output.parent().ok_or(Error::Io)?,
                        Path::new(leaf),
                        output.is_dir(),
                        &exported,
                    )?;
                    fs::rename(&output, &alias)?;
                    exported.insert(
                        alias
                            .file_name()
                            .ok_or(Error::Io)?
                            .to_string_lossy()
                            .to_lowercase(),
                    );
                    ready.push(alias);
                }
            }
        }
    }
    check(cancel)?;
    // Preserve partial successes in mixed selections.
    if ready.is_empty() && missing_volume {
        return Err(Error::Folder(ErrorKind::ArchiveMissingVolume));
    }
    if ready.is_empty() && encrypted {
        return Err(Error::ArchiveEncrypted);
    }
    Ok(ready)
}
pub fn stage_open_entry(path: &Path, cancel: impl Fn() -> bool) -> Result<PathBuf, Error> {
    open_in(&temp_root()?, path, &cancel)
}
fn open_in(temp: &Path, path: &Path, cancel: &impl Fn() -> bool) -> Result<PathBuf, Error> {
    check(cancel)?;
    let loc = archive_location(path).ok_or(Error::NotFound)?;
    let mut sources = Sources::new(Some(temp));
    let (zip, inner) = sources.resolve(
        Path::new(loc.uri_prefix()),
        loc.inner(),
        Target::Entry,
        cancel,
    )?;
    let id = zip.index.entry(inner).ok_or(Error::NotFound)?;
    let key = zip.key.path.clone();
    sources.open_member(&key, inner, id, false, cancel)
}
pub const PREVIEW_LIMIT: u64 = 16 * 1024 * 1024;
pub fn preview_allowed(kind: PreviewType, size: u64) -> bool {
    (1..=PREVIEW_LIMIT).contains(&size)
        && matches!(
            kind,
            PreviewType::Text
                | PreviewType::Markdown
                | PreviewType::Csv
                | PreviewType::HexBinary
                | PreviewType::Image
                | PreviewType::Pdf
                | PreviewType::Font
        )
}
pub fn stage_preview_entry(
    path: &Path,
    kind: PreviewType,
    size: u64,
    cancel: impl Fn() -> bool,
) -> Result<Option<PathBuf>, Error> {
    if !preview_allowed(kind, size) || archive_location(path).is_none() {
        return Ok(None);
    }
    preview_in(&temp_root()?, path, kind, size, &cancel)
}
fn preview_in(
    temp: &Path,
    path: &Path,
    kind: PreviewType,
    size: u64,
    cancel: &impl Fn() -> bool,
) -> Result<Option<PathBuf>, Error> {
    if !preview_allowed(kind, size) {
        return Ok(None);
    }
    let Some(loc) = archive_location(path) else {
        return Ok(None);
    };
    if !safe_relative_path(loc.inner()) {
        return Ok(None);
    }
    check(cancel)?;
    let outer = Path::new(loc.uri_prefix());
    let mut sources = Sources::new(Some(temp));
    let version = Key::new(outer, &fs::metadata(outer)?, sources.page);
    let root = directory(&temp.join(CURRENT.archive_preview_dir))?;
    let name = loc.inner().rsplit('/').next().ok_or(Error::NotFound)?;
    let key = hash(
        &format!(
            "{}|{}|{size}|{}|{}|{}",
            version.path,
            loc.inner(),
            version.size,
            version.modified,
            version.page
        )
        .to_lowercase(),
    );
    let dest = root.join(format!("{key:016x}_{name}"));
    if complete(&dest, size) {
        return Ok(Some(dest));
    }
    let file = File::open(outer)?;
    if Key::new(outer, &file.metadata()?, sources.page) != version {
        return Ok(None);
    }
    sources.opened.insert(
        version.path,
        Source::read(file, outer, sources.page, cancel)?,
    );
    let (zip, inner) = sources.resolve(outer, loc.inner(), Target::Preview, cancel)?;
    // Never take the pre-resolution cache shortcut for decrypted previews, even
    // when a previous process left the complete file behind.
    let dest = if zip.protected {
        let verified = root.join(format!("{key:016x}_unlocked_{name}"));
        if complete(&verified, size) {
            return Ok(Some(verified));
        }
        verified
    } else {
        dest
    };
    let Some(id) = zip.index.entry(inner) else {
        return Ok(None);
    };
    if zip.index.node(id).size != size {
        return Ok(None);
    }
    zip.write(id, &dest, &root, temp, cancel)?;
    prune(&root, &dest);
    Ok(Some(dest))
}
fn prune(root: &Path, keep: &Path) {
    let Ok(files) = fs::read_dir(root) else {
        return;
    };
    let mut items: Vec<_> = files
        .flatten()
        .filter_map(|f| {
            let path = f.path();
            let name = f.file_name();
            let (prefix, _) = name.to_str()?.split_once('_')?;
            if !matches!(prefix.len(), 8 | 16)
                || !prefix.bytes().all(|b| b.is_ascii_hexdigit())
                || path == keep
            {
                return None;
            }
            let m = fs::symlink_metadata(&path).ok()?;
            (m.is_file() && ordinary(&m)).then_some((m.modified().ok()?, path))
        })
        .collect();
    items.sort_unstable();
    let excess = items.len().saturating_sub(47);
    for (_, p) in items.into_iter().take(excess) {
        let _ = fs::remove_file(p);
    }
}
#[cfg(all(test, target_arch = "x86_64"))]
#[path = "native_tests.rs"]
mod native_tests;
#[cfg(test)]
#[path = "staging_tests.rs"]
mod tests;

pub struct EntryProperties {
    pub name: String,
    pub size: u64,
    /// Unknown when the entry shares a compressed block, and for RAR.
    pub compressed: Option<u64>,
    pub modified: u64,
    pub crc: Option<u32>,
    pub is_dir: bool,
    pub display_path: String,
}
pub fn entry_properties(
    loc: &VirtualLocation,
    cancel: impl Fn() -> bool,
) -> Result<EntryProperties, Error> {
    let mut sources = Sources::new(None);
    let (zip, inner) = sources.resolve(
        Path::new(loc.uri_prefix()),
        loc.inner(),
        Target::Preview,
        &cancel,
    )?;
    let id = zip.index.entry(inner).ok_or(Error::NotFound)?;
    let n = zip.index.node(id);
    Ok(EntryProperties {
        name: n.name.clone(),
        size: n.size,
        compressed: match &n.native {
            Some(native) => native.compressed,
            None => Some(n.member.as_ref().map_or(0, |m| m.compressed)),
        },
        modified: n.modified,
        crc: match &n.native {
            Some(native) => native.crc,
            None => n.member.as_ref().filter(|m| m.has_crc()).map(|m| m.crc),
        },
        is_dir: n.is_dir(),
        display_path: loc.display_text(),
    })
}
