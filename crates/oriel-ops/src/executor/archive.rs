//! All archive filesystem and codec work runs inside an M4 worker.
use super::*;
use oriel_archive::{extract_with_password, ArchiveError, ZipWriter};
use oriel_core::catalogue::{current, format_current, Key};
use std::{
    io::{self, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    sync::Mutex,
};
use windows::Win32::{Foundation::FILETIME, Storage::FileSystem::FILE_FLAG_SEQUENTIAL_SCAN};

pub(crate) fn own_zip(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}
fn available(parent: &Path, base: &str, suffix: &str) -> io::Result<PathBuf> {
    if !parent.is_dir() {
        return Err(io::Error::other("missing parent folder"));
    }
    for i in 0u64.. {
        let name = if i == 0 {
            format!("{base}{suffix}")
        } else {
            format!("{base} ({i}){suffix}")
        };
        let path = parent.join(name);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(path),
            Err(e) => return Err(e),
            Ok(_) => (),
        }
    }
    unreachable!()
}
/// An independent job may claim a candidate after the collision scan.
fn reserve<T>(
    mut candidate: impl FnMut() -> io::Result<PathBuf>,
    mut create: impl FnMut(&Path) -> io::Result<T>,
) -> io::Result<(PathBuf, T)> {
    loop {
        let path = candidate()?;
        match create(&path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            other => return other.map(|value| (path, value)),
        }
    }
}
fn compress_target(first: &Path) -> io::Result<PathBuf> {
    let name = if first.is_dir() {
        first.file_name()
    } else {
        first.file_stem()
    };
    available(
        first
            .parent()
            .ok_or_else(|| io::Error::other("missing parent"))?,
        name.and_then(|n| n.to_str())
            .ok_or_else(|| io::Error::other("invalid filename"))?,
        ".zip",
    )
}
fn extract_target(source: &Path, parent: Option<&Path>) -> io::Result<PathBuf> {
    let name = source
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| io::Error::other("invalid archive name"))?;
    let lower = name.to_ascii_lowercase();
    let suffix = oriel_archive::ARCHIVE_EXTENSIONS
        .iter()
        .find(|ext| lower.ends_with(**ext))
        .ok_or_else(|| io::Error::other(current(Key::Op_ArchiveUnsupported)))?;
    let base = &name[..name.len() - suffix.len()];
    available(
        parent
            .or_else(|| source.parent())
            .ok_or_else(|| io::Error::other("missing parent"))?,
        if base.is_empty() { "Extracted" } else { base },
        "",
    )
}
fn timestamp(time: std::time::SystemTime) -> (u16, u16) {
    // DOS times are local; use the same historical conversion as the folder view.
    let ticks = time
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |t| (t.as_nanos() / 100) as u64)
        + 116444736000000000;
    let Some(t) = oriel_fs::search::local_time(FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    }) else {
        return (33, 0);
    };
    let (y, m, d) = t.date();
    let (h, min, s, _) = t.time();
    (
        ((y.clamp(1980, 2107) - 1980) as u16) << 9 | (m as u16) << 5 | d as u16,
        (h as u16) << 11 | (min as u16) << 5 | ((s as u16) / 2),
    )
}
fn ordinary(path: &Path) -> io::Result<fs::Metadata> {
    let m = fs::symlink_metadata(path)?;
    if m.file_attributes() & 0x400 != 0 {
        return Err(io::Error::other("reparse point refused"));
    }
    Ok(m)
}
fn safe_parents(path: &Path) -> io::Result<()> {
    for p in path.ancestors().skip(1) {
        if !ordinary(p)?.is_dir() {
            return Err(io::Error::other("invalid parent"));
        }
    }
    Ok(())
}
pub(super) fn remove_created(path: &Path, stamp: Option<&Stamp>) -> io::Result<()> {
    safe_parents(path)?;
    let m = ordinary(path)?;
    let Some(stamp) = stamp else {
        if !m.is_dir() {
            return Err(io::Error::other(current(Key::Text_archive_1)));
        }
        return match fs::remove_dir(path) {
            Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
            other => other,
        };
    };
    if m.is_dir() != stamp.is_dir || m.len() != stamp.size || m.modified()? != stamp.modified {
        return Err(io::Error::other(current(Key::Text_archive_2)));
    }
    fs::remove_file(path)
}
fn check(control: &Control) -> io::Result<()> {
    if control.checkpoint() {
        Ok(())
    } else {
        Err(io::Error::other(current(Key::OperationCancelled)))
    }
}
impl Work<'_> {
    pub(super) fn compress(&mut self, sources: &[PathBuf], plan: &Plan) {
        let Some(first) = sources.first() else {
            self.errors
                .push(OpError::new(87, "", current(Key::Text_archive_3)));
            return;
        };
        let (output, file) = match reserve(|| compress_target(first), |p| fs::File::create_new(p)) {
            Ok(output) => output,
            Err(e) => {
                self.errors.push(OpError::io(e, first));
                return;
            }
        };
        let result = (|| {
            let mut zip = ZipWriter::new(file);

            let mut entries = 0;
            for item in &plan.items {
                check(self.control)?;
                self.current = item.source.clone();
                let prefix = plan.items[item.root]
                    .source
                    .parent()
                    .ok_or_else(|| io::Error::other("invalid source root"))?;
                let name = item
                    .source
                    .strip_prefix(prefix)
                    .ok()
                    .and_then(Path::to_str)
                    .ok_or_else(|| io::Error::other("invalid archive name"))?;
                let time = timestamp(item.stamp.modified);
                if item.stamp.is_dir {
                    zip.directory(name, time)?;
                } else {
                    self.index += 1;
                    let mut input = match fs::OpenOptions::new()
                        .read(true)
                        .custom_flags(FILE_FLAG_SEQUENTIAL_SCAN.0)
                        .open(&item.source)
                    {
                        Ok(f) => f,
                        Err(e) => {
                            self.errors.push(OpError::io(e, &item.source));
                            continue;
                        }
                    };
                    zip.file(name, time, &mut input, |n| {
                        self.bytes += n as u64;
                        self.emit(None, false);
                        check(self.control)
                    })?;
                }
                entries += 1;
            }
            if entries == 0 {
                return Ok(false);
            }
            zip.finish()?;
            check(self.control)?;
            self.created(&output, false)
                .map_err(|e| io::Error::other(e.message))?;
            Ok(true)
        })();
        if !matches!(result, Ok(true)) {
            if let Err(e) = result {
                self.errors.push(OpError::io(
                    e,
                    if self.current.as_os_str().is_empty() {
                        first
                    } else {
                        &self.current
                    },
                ));
            } else if self.errors.is_empty() {
                self.errors
                    .push(OpError::new(2, first, current(Key::Text_archive_4)));
            }
            if let Err(e) = fs::remove_file(&output) {
                self.errors.push(OpError::io(e, &output));
            }
        }
    }
    pub(super) fn extract(&mut self, source: &Path, parent: Option<&Path>, page: u32) {
        let result = (|| {
            if !own_zip(source) {
                let dest = extract_target(source, parent)?;
                return self.extract_native(source, &dest);
            }
            let mut file = fs::File::open(source)?;
            let control = self.control;
            let entries =
                oriel_fs::archive::extraction_entries(&mut file, page, || !control.checkpoint())
                    .map_err(|e| {
                        if e == oriel_archive::ArchiveError::Unsupported {
                            return io::Error::other(current(Key::Op_ArchiveUnsupported));
                        }
                        if e == oriel_archive::ArchiveError::MultiDisk {
                            return io::Error::other(current(Key::Op_ArchiveMissingVolume));
                        }
                        io::Error::other(format_current(
                            Key::Text_archive_5,
                            &[&(format_args!("{:?}", e))],
                        ))
                    })?;
            let password = if entries.iter().any(|e| e.member.encrypted) {
                Some(
                    oriel_fs::archive::zip_password(source, &file)?
                        .ok_or_else(|| io::Error::other(crate::jobs::ArchivePasswordRequired))?,
                )
            } else {
                None
            };
            let (dest, ()) = reserve(|| extract_target(source, parent), |p| fs::create_dir(p))?;
            let mut created = vec![(PathBuf::new(), None)];
            let mut successes = 0;
            self.meter = ProgressMeter::new(
                entries
                    .iter()
                    .filter(|e| !e.directory)
                    .fold(0u64, |sum, e| sum.saturating_add(e.size)),
                entries.len(),
            );
            let mut input = vec![0; 1 << 20];
            let mut output = vec![0; 1 << 20];
            let mut password_required = false;
            for entry in entries {
                if !control.checkpoint() {
                    break;
                }
                let member = &entry.member;
                let name = entry.name;
                let path = dest.join(&name);
                self.index += 1;
                self.current = path.clone();
                let mut extraction_error = |error: ArchiveError| {
                    let error = password.as_ref().map_or(error, |p| p.read_error(error));
                    if error == ArchiveError::Encrypted {
                        password_required = true;
                        io::Error::other(crate::jobs::ArchivePasswordRequired)
                    } else if password.is_some() && error == ArchiveError::Corrupt {
                        io::Error::other(current(Key::Op_ArchiveCorrupted))
                    } else {
                        io::Error::other(format_current(
                            Key::Text_archive_7,
                            &[&format_args!("{error:?}")],
                        ))
                    }
                };
                let result = (|| {
                    if !member.has_safe_path() || !path.starts_with(&dest) {
                        return Err(io::Error::other(current(Key::Op_ArchiveUnsafePath)));
                    }
                    if entry.directory {
                        if entry.size != 0 {
                            return Err(io::Error::other(current(Key::Text_archive_6)));
                        }
                        extract_with_password(
                            &mut file,
                            &mut io::sink(),
                            member,
                            0,
                            || !control.checkpoint(),
                            (&mut input, &mut output),
                            password.as_ref().map(|p| p.as_password()),
                        )
                        .map_err(&mut extraction_error)?;
                    }
                    let parent = if entry.directory {
                        path.as_path()
                    } else {
                        path.parent()
                            .ok_or_else(|| io::Error::other("invalid member"))?
                    };
                    ensure_dirs(&dest, parent, &mut created)?;
                    if !entry.directory {
                        let mut out = fs::File::create_new(&path)?;
                        let result = extract_with_password(
                            &mut file,
                            &mut CountWrite {
                                out: &mut out,
                                work: self,
                            },
                            member,
                            entry.size,
                            || !control.checkpoint(),
                            (&mut input, &mut output),
                            password.as_ref().map(|p| p.as_password()),
                        )
                        .map_err(extraction_error)
                        .and_then(|()| out.flush());
                        drop(out);
                        if let Err(e) = result {
                            fs::remove_file(&path)?;
                            return Err(e);
                        }
                        match Stamp::read(&path) {
                            Ok(stamp) => created.push((PathBuf::from(&name), Some(stamp))),
                            Err(e) => {
                                fs::remove_file(&path)?;
                                return Err(io::Error::other(e.message));
                            }
                        }
                    }
                    Ok(())
                })();
                match result {
                    Ok(()) => successes += 1,
                    Err(e) => self.errors.push(OpError::io(e, &path)),
                }
                if password_required {
                    break;
                }
            }
            if password_required || successes == 0 || control.cancelled() {
                self.cleanup(&dest, &created);
                if successes == 0 && self.errors.is_empty() {
                    return Err(io::Error::other(current(Key::Text_archive_8)));
                }
            } else {
                self.extracted(&dest, created);
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.errors.push(OpError::io(e, source))
        }
    }
    fn extracted(&mut self, root: &Path, entries: Vec<(PathBuf, Option<Stamp>)>) {
        self.affected.push(root.to_owned());
        self.changes.push(Change::Extracted {
            root: root.to_owned(),
            entries: entries.into(),
        });
    }
    pub(super) fn cleanup(&mut self, root: &Path, created: &[(PathBuf, Option<Stamp>)]) {
        for (rel, stamp) in created.iter().rev() {
            let path = root.join(rel);
            if let Err(e) = remove_created(&path, stamp.as_ref()) {
                self.errors.push(OpError::io(e, &path));
            }
        }
    }
    pub(super) fn undo_extracted(
        &mut self,
        root: &Path,
        entries: &[(PathBuf, Option<Stamp>)],
    ) -> Option<Change> {
        let mut remaining = Vec::new();
        for (rel, stamp) in entries.iter().rev() {
            let path = root.join(rel);
            if !self.control.checkpoint() {
                remaining.push((rel.clone(), stamp.clone()));
                continue;
            }
            if stamp.is_none() && remaining.iter().any(|(child, _)| child.starts_with(rel)) {
                remaining.push((rel.clone(), None));
                continue;
            }
            match remove_created(&path, stamp.as_ref()) {
                Ok(()) => (),
                Err(e) => {
                    self.errors.push(OpError::io(e, &path));
                    remaining.push((rel.clone(), stamp.clone()));
                }
            }
        }
        if remaining.len() < entries.len() {
            self.affected.push(root.to_owned())
        }
        remaining.reverse();
        (!remaining.is_empty()).then(|| Change::Extracted {
            root: root.to_owned(),
            entries: remaining.into(),
        })
    }
    fn extract_native(&mut self, source: &Path, dest: &Path) -> io::Result<()> {
        use oriel_fs::archive::native;
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let stage = loop {
            let name = format!(
                ".oriel-extract-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let stage = dest.with_file_name(name);
            match fs::create_dir(&stage) {
                Ok(()) => break stage,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        // Keep native output private until the inventory is complete; later additions to the published folder are never ours.
        let control = self.control;
        self.current = source.into();
        let result = {
            // The native engine may report from different threads. The M4 worker owns this
            // progress sink until extract returns; a busy callback simply drops its sample.
            let sink = Mutex::new(&mut *self);
            native::extract(source, &stage, &|done, total| {
                if let Ok(mut work) = sink.try_lock() {
                    work.bytes = done;
                    work.emit(
                        (total != 0).then(|| 100.0 * done as f64 / total as f64),
                        false,
                    );
                }
                control.cancelled()
            })
        };
        let mut entries = vec![(PathBuf::new(), None::<Stamp>)];
        let result = result
            .map_err(native_extraction_error)
            .and_then(|_| check(control))
            .and_then(|()| {
                let mut next = 0;
                while next < entries.len() {
                    if entries[next].1.is_none() {
                        check(control)?;
                        for entry in fs::read_dir(stage.join(&entries[next].0))? {
                            check(control)?;
                            let path = entry?.path();
                            let m = ordinary(&path)?;
                            let stamp = if m.is_dir() {
                                None
                            } else {
                                Some(
                                    Stamp::from_metadata(&m, &path)
                                        .map_err(|e| io::Error::other(e.message))?,
                                )
                            };
                            entries.push((
                                path.strip_prefix(&stage)
                                    .map_err(io::Error::other)?
                                    .to_owned(),
                                stamp,
                            ));
                        }
                    }
                    next += 1;
                }
                check(control)?;
                crate::native::move_item(&stage, dest).map_err(|e| io::Error::other(e.message))
            });
        if let Err(e) = result {
            // Exclusive unpublished staging tree. Windows remove_dir_all does not follow reparse points.
            if let Err(cleanup) = fs::remove_dir_all(&stage) {
                self.errors.push(OpError::io(cleanup, &stage))
            }
            return Err(e);
        }
        self.extracted(dest, entries);
        Ok(())
    }
}

struct CountWrite<'a, 'b> {
    out: &'a mut fs::File,
    work: &'a mut Work<'b>,
}
impl Write for CountWrite<'_, '_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = self.out.write(b)?;
        self.work.bytes += n as u64;
        self.work.emit(None, false);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}
fn ensure_dirs(
    root: &Path,
    parent: &Path,
    created: &mut Vec<(PathBuf, Option<Stamp>)>,
) -> io::Result<()> {
    let mut p = root.to_owned();
    ordinary(root)?;
    for part in parent
        .strip_prefix(root)
        .map_err(io::Error::other)?
        .components()
    {
        p.push(part);
        match fs::create_dir(&p) {
            Ok(()) => created.push((
                p.strip_prefix(root).map_err(io::Error::other)?.to_owned(),
                None,
            )),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && ordinary(&p)?.is_dir() => (),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn native_extraction_error(code: i32) -> io::Error {
    if code == -22 {
        io::Error::other(crate::jobs::ArchivePasswordRequired)
    } else {
        io::Error::other(oriel_fs::archive::native::message(code))
    }
}

#[test]
fn archive_native_password_marker_is_independent_of_localized_text() {
    use crate::jobs::ErrorKind;
    let kind = |e| OpError::io(e, Path::new("item.7z")).kind;
    assert_eq!(
        kind(native_extraction_error(-22)),
        ErrorKind::ArchivePasswordRequired
    );
    assert_ne!(
        kind(native_extraction_error(-21)),
        ErrorKind::ArchivePasswordRequired
    );
    assert_ne!(
        kind(io::Error::other(current(Key::Op_ArchivePasswordRequired))),
        ErrorKind::ArchivePasswordRequired
    );
}
