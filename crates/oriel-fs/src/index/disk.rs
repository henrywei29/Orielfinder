use super::*;
use crate::CancellationToken;
use std::{
    collections::HashSet,
    fs,
    io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    os::windows::ffi::OsStrExt,
};
use windows::{
    core::PCWSTR,
    Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoadStatus {
    Ok,
    Missing,
    Corrupt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct HeaderStats {
    pub entries: usize,
    pub dirs: usize,
    pub distinct: usize,
}

#[derive(Clone, Debug)]
pub(super) struct HeaderMeta {
    pub roots: Vec<PathBuf>,
    pub excluded: Vec<PathBuf>,
    pub stats: Option<HeaderStats>,
}

const FNV_OFFSET: u64 = 0xcbf29ce484222325;
const VERSION_V1: u32 = 1;
const VERSION_V2: u32 = 2;
const MAX_STRING_BYTES: usize = 64 * 1024;
const MAX_HEADER_ROOTS: usize = 256;
const MAX_HEADER_EXCLUDED: usize = 4096;
const MAX_DIRTY_FILE_BYTES: u64 = 2 * 1024 * 1024;

fn checksum(seed: u64, data: &[u8]) -> u64 {
    data.iter()
        .fold(seed, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100000001b3))
}

// Under the buffer so hashing and cancellation run once per chunk, not per field.
struct Payload<'a> {
    file: &'a mut fs::File,
    stop: &'a CancellationToken,
    hash: u64,
    bytes: usize,
}

impl Write for Payload<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.stop.is_cancelled() {
            return Err(io::Error::other("index save cancelled"));
        }
        let n = self.file.write(buf)?;
        self.hash = checksum(self.hash, &buf[..n]);
        self.bytes += n;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn write_string(out: &mut impl Write, s: &str) -> io::Result<()> {
    out.write_all(&(s.len() as u32).to_le_bytes())?;
    out.write_all(s.as_bytes())
}

fn encode_v2_payload(out: &mut impl Write, s: &IndexSnapshot) -> io::Result<()> {
    let live = s.live_count() as u32;
    out.write_all(&live.to_le_bytes())?;
    out.write_all(&(s.dir_count as u32).to_le_bytes())?;
    out.write_all(&(s.strings.len() as u32).to_le_bytes())?;
    out.write_all(&0u32.to_le_bytes())?;
    encode_body(out, s)
}

fn encode_body(out: &mut impl Write, s: &IndexSnapshot) -> io::Result<()> {
    out.write_all(&(s.roots.len() as u32).to_le_bytes())?;
    for r in &s.roots {
        write_string(out, &r.path.to_string_lossy())?;
        out.write_all(&r.entry.to_le_bytes())?;
        write_string(out, &r.volume.to_string_lossy())?;
        out.write_all(&r.serial.to_le_bytes())?;
        out.write_all(&r.journal.to_le_bytes())?;
        out.write_all(&r.next.to_le_bytes())?;
    }
    out.write_all(&(s.excluded.len() as u32).to_le_bytes())?;
    for p in &s.excluded {
        write_string(out, &p.to_string_lossy())?;
    }
    out.write_all(&(s.strings.len() as u32).to_le_bytes())?;
    for text in s.strings.iter() {
        write_string(out, text)?;
    }
    out.write_all(&(s.flags.len() as u32).to_le_bytes())?;
    for v in &s.parent {
        out.write_all(&v.to_le_bytes())?;
    }
    for v in &s.name {
        out.write_all(&v.to_le_bytes())?;
    }
    out.write_all(&s.flags)?;
    for v in &s.size {
        out.write_all(&v.to_le_bytes())?;
    }
    for v in &s.modified_ticks {
        out.write_all(&v.to_le_bytes())?;
    }
    out.write_all(&(s.ids.len() as u32).to_le_bytes())?;
    for (id, entry) in &s.ids {
        out.write_all(&id.volume.to_le_bytes())?;
        out.write_all(&id.id)?;
        out.write_all(&entry.to_le_bytes())?;
    }
    out.write_all(&(s.extra_attrs.len() as u32).to_le_bytes())?;
    for (id, attrs) in &s.extra_attrs {
        out.write_all(&id.to_le_bytes())?;
        out.write_all(&attrs.to_le_bytes())?;
    }
    Ok(())
}

/// Streaming reader with incremental FNV-1a checksum and chunk-level cancellation.
struct StreamReader<'a, R> {
    inner: R,
    hash: u64,
    hashing: bool,
    pos: u64,
    len: u64,
    stop: &'a CancellationToken,
    reads: usize,
}

impl<'a, R: Read> StreamReader<'a, R> {
    fn new(inner: R, len: u64, stop: &'a CancellationToken) -> Self {
        Self {
            inner,
            hash: FNV_OFFSET,
            hashing: false,
            pos: 0,
            len,
            stop,
            reads: 0,
        }
    }

    fn remaining(&self) -> u64 {
        self.len.saturating_sub(self.pos)
    }

    fn read_exact(&mut self, buf: &mut [u8]) -> Option<()> {
        self.reads = self.reads.wrapping_add(1);
        if self.reads.is_multiple_of(4096) && self.stop.is_cancelled() {
            return None;
        }
        if (buf.len() as u64) > self.remaining() {
            return None;
        }
        self.inner.read_exact(buf).ok()?;
        self.pos += buf.len() as u64;
        if self.hashing {
            self.hash = checksum(self.hash, buf);
        }
        Some(())
    }

    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut buf = [0u8; N];
        self.read_exact(&mut buf)?;
        Some(buf)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes()?))
    }

    fn string_into<'b>(&mut self, buf: &'b mut Vec<u8>) -> Option<&'b str> {
        let len = self.u32()? as usize;
        if len > MAX_STRING_BYTES || (len as u64) > self.remaining() {
            return None;
        }
        buf.resize(len, 0);
        self.read_exact(buf)?;
        std::str::from_utf8(buf).ok()
    }

    fn string(&mut self, buf: &mut Vec<u8>) -> Option<String> {
        Some(self.string_into(buf)?.to_owned())
    }
}

fn read_roots_and_excluded<R: Read>(
    r: &mut StreamReader<'_, R>,
    buf: &mut Vec<u8>,
    max_roots: usize,
    max_excluded: usize,
) -> Option<(Vec<Root>, Vec<PathBuf>)> {
    let n_roots = r.u32()? as usize;
    if n_roots > max_roots || (n_roots as u64) * 36 > r.remaining() {
        return None;
    }
    let mut roots = Vec::with_capacity(n_roots);
    for _ in 0..n_roots {
        let path: PathBuf = r.string(buf)?.into();
        let entry = r.u32()?;
        let volume: PathBuf = r.string(buf)?.into();
        let serial = r.u64()?;
        let journal = r.u64()?;
        let next = r.u64()? as i64;
        roots.push(Root {
            path,
            entry,
            volume,
            serial,
            journal,
            next,
        });
    }
    let n_excluded = r.u32()? as usize;
    if n_excluded > max_excluded || (n_excluded as u64) * 4 > r.remaining() {
        return None;
    }
    let mut excluded = Vec::with_capacity(n_excluded);
    for _ in 0..n_excluded {
        excluded.push(r.string(buf)?.into());
    }
    Some((roots, excluded))
}

fn decode_stream<R: Read>(r: &mut StreamReader<'_, R>) -> Option<IndexSnapshot> {
    if &r.bytes::<4>()? != b"ORIX" {
        return None;
    }
    let version = r.u32()?;
    if version != VERSION_V1 && version != VERSION_V2 {
        return None;
    }
    let expected_hash = r.u64()?;
    r.hashing = true;
    if version == VERSION_V2 {
        let _live = r.u32()?;
        let _dirs = r.u32()?;
        let _distinct = r.u32()?;
        if r.u32()? != 0 {
            return None;
        }
    }
    let mut buf = Vec::with_capacity(256);
    let (roots, excluded) = read_roots_and_excluded(r, &mut buf, usize::MAX, usize::MAX)?;
    let n_strings = r.u32()? as usize;
    if (n_strings as u64) * 4 > r.remaining() {
        return None;
    }
    let mut s = IndexSnapshot {
        roots,
        excluded,
        strings: StringPool::with_capacity(n_strings, n_strings.saturating_mul(16)),
        ..Default::default()
    };
    let mut intern = StringInterner::with_capacity(n_strings);
    for i in 0..n_strings {
        let text = r.string_into(&mut buf)?;
        let id = s.strings.try_push(text)?;
        debug_assert_eq!(id as usize, i);
        if !intern.insert_existing(&s.strings, id) {
            return None;
        }
    }
    drop(intern);
    let n = r.u32()? as usize;
    if (n as u64).checked_mul(25)? > r.remaining() {
        return None;
    }
    s.parent = Vec::with_capacity(n);
    for i in 0..n {
        let p = r.u32()?;
        if p != ROOT && p as usize >= i {
            return None;
        }
        s.parent.push(p);
    }
    s.name = Vec::with_capacity(n);
    let str_count = s.strings.len();
    for _ in 0..n {
        let id = r.u32()?;
        if id as usize >= str_count {
            return None;
        }
        s.name.push(id);
    }
    s.flags = vec![0; n];
    r.read_exact(&mut s.flags)?;
    s.size = Vec::with_capacity(n);
    for _ in 0..n {
        s.size.push(r.u64()?);
    }
    s.modified_ticks = Vec::with_capacity(n);
    for _ in 0..n {
        s.modified_ticks.push(r.u64()?);
    }
    let root_entries: HashSet<_> = s.roots.iter().map(|r| r.entry).collect();
    if root_entries.len() != s.roots.len()
        || s.roots.iter().any(|root| {
            !root.path.is_absolute() || s.parent.get(root.entry as usize) != Some(&ROOT)
        })
    {
        return None;
    }
    for i in 0..n {
        let p = s.parent[i];
        let flags = s.flags[i];
        if flags & !(DIR | HIDDEN | DEAD | NOT_ENTERED | ARCHIVE | UNREADABLE) != 0 {
            return None;
        }
        if p == ROOT {
            if !root_entries.contains(&(i as u32)) || flags & !UNREADABLE != DIR {
                return None;
            }
        } else {
            let name = s.text(i);
            if s.flags[p as usize] & DIR == 0
                || matches!(name, "" | "." | "..")
                || name.contains(['\\', '/', ':', '\0'])
            {
                return None;
            }
        }
    }
    let n_ids = r.u32()? as usize;
    if (n_ids as u64).checked_mul(28)? > r.remaining() {
        return None;
    }
    s.ids = Vec::with_capacity(n_ids);
    for _ in 0..n_ids {
        let id = FileId {
            volume: r.u64()?,
            id: r.bytes()?,
        };
        let entry = r.u32()?;
        if *s.flags.get(entry as usize)? & DIR == 0 {
            return None;
        }
        s.ids.push((id, entry));
    }
    s.ids.sort_unstable_by_key(|&(k, _)| k);
    if s.ids.windows(2).any(|w| w[0].0 == w[1].0) {
        return None;
    }
    let n_extra = r.u32()? as usize;
    if (n_extra as u64).checked_mul(8)? > r.remaining() {
        return None;
    }
    s.extra_attrs = HashMap::with_capacity(n_extra);
    for _ in 0..n_extra {
        let id = r.u32()?;
        let attrs = r.u32()?;
        if id as usize >= n || s.extra_attrs.insert(id, attrs).is_some() {
            return None;
        }
    }
    if r.remaining() != 0 || r.hash != expected_hash {
        return None;
    }
    s.reindex();
    s.shrink_to_fit();
    Some(s)
}

/// Fast startup header check: reads only the first few KiB (magic, version, v2 stats,
/// roots, and excluded paths) without decoding entries or allocating the snapshot.
pub(super) fn peek_header(path: &Path) -> (LoadStatus, Option<HeaderMeta>, usize) {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (LoadStatus::Missing, None, 0),
        Err(_) => return (LoadStatus::Corrupt, None, 0),
    };
    let Ok(meta) = file.metadata() else {
        return (LoadStatus::Corrupt, None, 0);
    };
    let len = meta.len();
    let stop = CancellationToken::default();
    let mut r = StreamReader::new(BufReader::with_capacity(8 * 1024, file), len, &stop);
    let parsed = (|| {
        if &r.bytes::<4>()? != b"ORIX" {
            return None;
        }
        let version = r.u32()?;
        if version != VERSION_V1 && version != VERSION_V2 {
            return None;
        }
        let _checksum = r.u64()?;
        let stats = if version == VERSION_V2 {
            let entries = r.u32()? as usize;
            let dirs = r.u32()? as usize;
            let distinct = r.u32()? as usize;
            if r.u32()? != 0 {
                return None;
            }
            Some(HeaderStats {
                entries,
                dirs,
                distinct,
            })
        } else {
            None
        };
        let mut buf = Vec::with_capacity(256);
        let (roots, excluded) =
            read_roots_and_excluded(&mut r, &mut buf, MAX_HEADER_ROOTS, MAX_HEADER_EXCLUDED)?;
        if roots.iter().any(|root| !root.path.is_absolute()) {
            return None;
        }
        Some(HeaderMeta {
            roots: roots.into_iter().map(|root| root.path).collect(),
            excluded,
            stats,
        })
    })();
    match parsed {
        Some(header) => (LoadStatus::Ok, Some(header), len as usize),
        None => (LoadStatus::Corrupt, None, len as usize),
    }
}

pub(super) fn load(
    path: &Path,
    stop: &CancellationToken,
) -> (LoadStatus, Option<IndexSnapshot>, usize) {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (LoadStatus::Missing, None, 0),
        Err(_) => return (LoadStatus::Corrupt, None, 0),
    };
    let Ok(meta) = file.metadata() else {
        return (LoadStatus::Corrupt, None, 0);
    };
    let len = meta.len();
    let mut reader = StreamReader::new(BufReader::with_capacity(256 * 1024, file), len, stop);
    match decode_stream(&mut reader) {
        Some(s) => (LoadStatus::Ok, Some(s), len as usize),
        None => (LoadStatus::Corrupt, None, len as usize),
    }
}

pub(super) fn save(path: &Path, s: &IndexSnapshot, stop: &CancellationToken) -> io::Result<usize> {
    let tmp = path.with_extension("tmp");
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut f = fs::File::create(&tmp)?;
    f.write_all(b"ORIX\x02\0\0\0\0\0\0\0\0\0\0\0")?;
    let mut payload = Payload {
        file: &mut f,
        stop,
        hash: FNV_OFFSET,
        bytes: 0,
    };
    {
        let mut out = BufWriter::with_capacity(256 * 1024, &mut payload);
        encode_v2_payload(&mut out, s)?;
        out.flush()?;
    }
    let bytes = 16 + payload.bytes;
    let hash = payload.hash;
    f.seek(SeekFrom::Start(8))?;
    f.write_all(&hash.to_le_bytes())?;
    f.flush()?;
    f.sync_all()?;
    if stop.is_cancelled() {
        return Err(io::Error::other("index save cancelled"));
    }
    drop(f);
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let (from, to) = (wide(&tmp), wide(path));
    // SAFETY: both paths are live NUL-terminated sibling filenames for this synchronous call.
    unsafe {
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }?;
    Ok(bytes)
}

pub(super) fn dirty_path(index_file: &Path) -> PathBuf {
    index_file.with_extension("dirty")
}

pub(super) fn load_dirty(index_file: &Path, cap: usize) -> (HashSet<PathBuf>, bool) {
    let path = dirty_path(index_file);
    let Ok(file) = fs::File::open(path) else {
        return (HashSet::new(), false);
    };
    let Ok(meta) = file.metadata() else {
        return (HashSet::new(), false);
    };
    if meta.len() > MAX_DIRTY_FILE_BYTES {
        return (HashSet::new(), true);
    }
    read_dirty(BufReader::new(file), cap)
}

fn read_dirty(reader: impl BufRead, cap: usize) -> (HashSet<PathBuf>, bool) {
    let mut dirs = HashSet::new();
    for line in reader.lines() {
        let Ok(line) = line else {
            return (HashSet::new(), false);
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed == "*" || dirs.len() >= cap {
            return (HashSet::new(), true);
        }
        dirs.insert(key(Path::new(trimmed)));
    }
    (dirs, false)
}

#[test]
fn overflow_marker_supersedes_saved_directories() {
    assert_eq!(
        read_dirty(&b"first\r\n*\r\nlast\n"[..], 3),
        (HashSet::new(), true)
    );
    assert_eq!(read_dirty(&b"*\n"[..], 3), (HashSet::new(), true));
    assert_eq!(
        read_dirty(&b"first\n"[..], 3),
        (HashSet::from([PathBuf::from("first")]), false)
    );
}

pub(super) fn save_overflow(index_file: &Path) -> io::Result<()> {
    let path = dirty_path(index_file);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::File::create(path)?;
    file.write_all(b"*\n")?;
    file.sync_all()
}

pub(super) fn save_dirty(index_file: &Path, dirs: &HashSet<PathBuf>) {
    let path = dirty_path(index_file);
    if dirs.is_empty() {
        let _ = fs::remove_file(path);
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let Ok(file) = fs::File::create(&path) else {
        return;
    };
    let mut out = BufWriter::new(file);
    for dir in dirs {
        let _ = writeln!(out, "{}", dir.to_string_lossy());
    }
    let _ = out.flush();
}

pub(super) fn remove_dirty(index_file: &Path) {
    let _ = fs::remove_file(dirty_path(index_file));
}

#[cfg(test)]
pub(super) fn save_v1_for_test(path: &Path, s: &IndexSnapshot) -> io::Result<usize> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let stop = CancellationToken::default();
    let mut f = fs::File::create(path)?;
    f.write_all(b"ORIX\x01\0\0\0\0\0\0\0\0\0\0\0")?;
    let mut payload = Payload {
        file: &mut f,
        stop: &stop,
        hash: FNV_OFFSET,
        bytes: 0,
    };
    {
        let mut out = BufWriter::with_capacity(64 * 1024, &mut payload);
        encode_body(&mut out, s)?;
        out.flush()?;
    }
    let bytes = 16 + payload.bytes;
    let hash = payload.hash;
    f.seek(SeekFrom::Start(8))?;
    f.write_all(&hash.to_le_bytes())?;
    f.flush()?;
    Ok(bytes)
}
