//! Blocking worker entry points. Publish verified files by rename so readers never see a partial member.
use super::{code_page, filetime, WindowsDecoder, ENTRY_LIMIT};
use oriel_archive::{extract_entry, safe_relative_path, ArchiveError, ArchiveIndex};
use oriel_core::{
    identity::CURRENT,
    location::{archive_location, VirtualLocation},
};
use oriel_preview::PreviewType;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    ArchiveCorrupt,
    ArchiveEncrypted,
    NotFound,
    Cancelled,
    Io,
}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::NotFound {
            Self::NotFound
        } else {
            Self::Io
        }
    }
}
impl From<ArchiveError> for Error {
    fn from(e: ArchiveError) -> Self {
        match e {
            ArchiveError::Encrypted => Self::ArchiveEncrypted,
            ArchiveError::Cancelled => Self::Cancelled,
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
fn stamp(meta: &fs::Metadata) -> Result<u128, Error> {
    Ok(meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Io)?
        .as_nanos())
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
fn ordinary(meta: &fs::Metadata) -> bool {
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
fn expired_dirs(base: &Path, prefix: &str, digits: usize) {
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
struct Zip {
    file: File,
    index: std::sync::Arc<ArchiveIndex>,
}
impl Zip {
    fn read(
        mut file: File,
        path: &Path,
        page: u32,
        cancel: &impl Fn() -> bool,
    ) -> Result<Self, Error> {
        check(cancel)?;
        let meta = file.metadata()?;
        let key = super::Key {
            path: path.to_string_lossy().to_lowercase(),
            size: meta.file_size(),
            modified: meta.last_write_time(),
            page,
        };
        if let Some(index) = super::cache().get(&key) {
            return Ok(Self { file, index });
        }
        let index = oriel_archive::read_staging_index(
            &mut file,
            page,
            ENTRY_LIMIT,
            &WindowsDecoder,
            cancel,
            filetime,
        )?;
        Ok(Self {
            file,
            index: std::sync::Arc::new(index),
        })
    }
    fn write(
        &mut self,
        id: usize,
        dest: &Path,
        root: &Path,
        cancel: &impl Fn() -> bool,
    ) -> Result<(), Error> {
        let parent = dest.parent().ok_or(Error::Io)?;
        if !parent.canonicalize()?.starts_with(root.canonicalize()?) {
            return Err(Error::Io);
        }
        let node = self.index.node(id);
        if node.is_dir() {
            return Err(Error::NotFound);
        }
        let member = node.member.as_ref().ok_or(Error::NotFound)?;
        let (part, mut file) = loop {
            let path = parent.join(format!(".oriel-{:08x}.part", unique()));
            match File::create_new(&path) {
                Ok(f) => break (path, f),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        };
        let result = extract_entry(&mut self.file, &mut file, member, node.size, cancel)
            .map_err(Error::from);
        drop(file);
        let result = result.and_then(|()| {
            check(cancel)?;
            Ok(fs::rename(&part, dest)?)
        });
        if result.is_err() {
            let _ = fs::remove_file(part);
        }
        result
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
fn staging_dir(temp: &Path) -> Result<PathBuf, Error> {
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
    let mut groups: Vec<(PathBuf, Vec<String>)> = Vec::new();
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
        let group = *by_path
            .entry(loc.uri_prefix().to_lowercase())
            .or_insert_with(|| {
                groups.push((loc.uri_prefix().into(), vec![]));
                groups.len() - 1
            });
        let leaf = loc.inner().rsplit('/').next().unwrap_or("").to_lowercase();
        *by_leaf.entry(leaf).or_insert(0usize) += 1;
        groups[group].1.push(loc.inner().into());
    }
    if groups.is_empty() {
        return Ok(ready);
    }
    expired_dirs(temp, CURRENT.archive_staging_prefix, 8);
    let mut exported: HashSet<String> = ready
        .iter()
        .filter_map(|p| p.file_name())
        .map(|s| s.to_string_lossy().to_lowercase())
        .collect();
    let page = code_page();
    for (archive, selection) in groups {
        check(cancel)?;
        let Ok(file) = File::open(&archive) else {
            continue;
        };
        let mut zip = match Zip::read(file, &archive, page, cancel) {
            Ok(z) => z,
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(_) => continue,
        };
        let mut root = None;
        let selected: HashSet<_> = selection.iter().cloned().collect();
        let mut visited = HashSet::new();
        let mut names = HashMap::new();
        let mut exports = Vec::new();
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
                    match zip.write(child, &dest, base, cancel) {
                        Ok(()) => {}
                        Err(Error::Cancelled) => return Err(Error::Cancelled),
                        Err(_) => continue,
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
    Ok(ready)
}
pub fn stage_open_entry(path: &Path, cancel: impl Fn() -> bool) -> Result<PathBuf, Error> {
    open_in(&temp_root()?, path, &cancel)
}
fn open_in(temp: &Path, path: &Path, cancel: &impl Fn() -> bool) -> Result<PathBuf, Error> {
    check(cancel)?;
    let loc = archive_location(path).ok_or(Error::NotFound)?;
    let file = File::open(loc.uri_prefix())?;
    let version = stamp(&file.metadata()?)?;
    let mut zip = Zip::read(file, Path::new(loc.uri_prefix()), code_page(), cancel)?;
    let id = zip.index.entry(loc.inner()).ok_or(Error::NotFound)?;
    let root = directory(&temp.join(CURRENT.archive_open_dir))?;
    expired_dirs(&root, "", 16);
    let base = directory(&root.join(format!(
        "{:016x}",
        hash(&format!("{}|{version}", loc.uri_prefix().to_lowercase()))
    )))?;
    let dest = destination(&base, loc.inner(), false)?;
    zip.write(id, &dest, &base, cancel)?;
    Ok(dest)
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
    let version = stamp(&fs::metadata(loc.uri_prefix())?)?;
    let page = code_page();
    let root = directory(&temp.join(CURRENT.archive_preview_dir))?;
    let name = loc.inner().rsplit('/').next().ok_or(Error::NotFound)?;
    let key = hash(
        &format!(
            "{}|{}|{size}|{version}|{page}",
            loc.uri_prefix(),
            loc.inner()
        )
        .to_lowercase(),
    );
    let dest = root.join(format!("{key:016x}_{name}"));
    if fs::symlink_metadata(&dest).is_ok_and(|m| ordinary(&m) && m.is_file() && m.len() == size) {
        return Ok(Some(dest));
    }
    let file = File::open(loc.uri_prefix())?;
    if stamp(&file.metadata()?)? != version {
        return Ok(None);
    }
    let mut zip = Zip::read(file, Path::new(loc.uri_prefix()), page, cancel)?;
    if zip.index.encrypted {
        return Err(Error::ArchiveEncrypted);
    }
    let Some(id) = zip.index.entry(loc.inner()) else {
        return Ok(None);
    };
    if zip.index.node(id).size != size {
        return Ok(None);
    }
    zip.write(id, &dest, &root, cancel)?;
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
#[cfg(test)]
#[path = "staging_tests.rs"]
mod tests;

pub struct EntryProperties {
    pub name: String,
    pub size: u64,
    pub compressed: u64,
    pub modified: u64,
    pub crc: u32,
    pub is_dir: bool,
    pub display_path: String,
}
pub fn entry_properties(
    loc: &VirtualLocation,
    cancel: impl Fn() -> bool,
) -> Result<EntryProperties, Error> {
    let zip = Zip::read(
        File::open(loc.uri_prefix())?,
        Path::new(loc.uri_prefix()),
        code_page(),
        &cancel,
    )?;
    let id = zip.index.entry(loc.inner()).ok_or(Error::NotFound)?;
    let n = zip.index.node(id);
    Ok(EntryProperties {
        name: n.name.clone(),
        size: n.size,
        compressed: n.member.as_ref().map_or(0, |m| m.compressed),
        modified: n.modified,
        crc: n.member.as_ref().map_or(0, |m| m.crc),
        is_dir: n.is_dir(),
        display_path: loc.display_text(),
    })
}
