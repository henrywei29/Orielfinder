//! A bounded ZIP central-directory reader. Local headers and file data are never opened.
use std::{
    collections::BTreeMap,
    io::{self, Read, Seek, SeekFrom},
};

pub const ENTRY_LIMIT: usize = 10_000;
const ROW_LIMIT: usize = 50;
const DIRECTORY_LIMIT: u64 = 32 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum ZipError {
    Corrupt,
    Encrypted,
    EntryLimit,
    Io,
}

impl From<io::Error> for ZipError {
    fn from(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            Self::Corrupt
        } else {
            Self::Io
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ArchiveRow {
    pub name: String,
    pub depth: usize,
    pub children: Option<usize>,
    pub size: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Archive {
    pub files: usize,
    pub folders: usize,
    pub compressed: u64,
    pub original: u64,
    pub rows: Vec<ArchiveRow>,
}

fn u16le(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn u32le(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}
fn u64le(b: &[u8], i: usize) -> u64 {
    u64::from(u32le(b, i)) | (u64::from(u32le(b, i + 4)) << 32)
}

fn directory(reader: &mut (impl Read + Seek)) -> Result<(u64, u64, u64), ZipError> {
    let length = reader.seek(SeekFrom::End(0))?;
    let tail_len = length.min(65_535 + 22);
    let tail_start = length - tail_len;
    reader.seek(SeekFrom::Start(tail_start))?;
    let mut tail = vec![0; tail_len as usize];
    reader.read_exact(&mut tail)?;
    let end = tail
        .windows(22)
        .enumerate()
        .rev()
        .find(|(i, record)| {
            &record[..4] == b"PK\x05\x06" && i + 22 + usize::from(u16le(record, 20)) == tail.len()
        })
        .map(|(i, _)| i)
        .ok_or(ZipError::Corrupt)?;
    let eocd = tail_start + end as u64;
    let end = &tail[end..];
    let mut count = u64::from(u16le(end, 10));
    let mut size = u64::from(u32le(end, 12));
    let mut start = u64::from(u32le(end, 16));
    if u16le(end, 4) != 0 || u16le(end, 6) != 0 || u16le(end, 8) != u16le(end, 10) {
        return Err(ZipError::Corrupt);
    }
    let mut boundary = eocd;
    if count == 0xffff || size == 0xffff_ffff || start == 0xffff_ffff {
        let locator = eocd.checked_sub(20).ok_or(ZipError::Corrupt)?;
        reader.seek(SeekFrom::Start(locator))?;
        let mut record = [0; 20];
        reader.read_exact(&mut record)?;
        if &record[..4] != b"PK\x06\x07" || u32le(&record, 4) != 0 || u32le(&record, 16) != 1 {
            return Err(ZipError::Corrupt);
        }
        boundary = u64le(&record, 8);
        if boundary > locator || locator - boundary < 56 {
            return Err(ZipError::Corrupt);
        }
        reader.seek(SeekFrom::Start(boundary))?;
        let mut record = [0; 56];
        reader.read_exact(&mut record)?;
        if &record[..4] != b"PK\x06\x06"
            || !(44..=locator - boundary - 12).contains(&u64le(&record, 4))
            || u32le(&record, 16) != 0
            || u32le(&record, 20) != 0
            || u64le(&record, 24) != u64le(&record, 32)
        {
            return Err(ZipError::Corrupt);
        }
        count = u64le(&record, 32);
        size = u64le(&record, 40);
        start = u64le(&record, 48);
    }
    if start > boundary || size > boundary - start {
        return Err(ZipError::Corrupt);
    }
    Ok((start, size, count))
}

#[derive(Default)]
struct Folder {
    folders: BTreeMap<String, usize>,
    files: Vec<(String, u64)>,
}

fn zip64_sizes(mut extra: &[u8], compressed: u32, original: u32) -> Result<(u64, u64), ZipError> {
    if compressed != u32::MAX && original != u32::MAX {
        return Ok((compressed.into(), original.into()));
    }
    while extra.len() >= 4 {
        let len = usize::from(u16le(extra, 2));
        let field = extra.get(4..4 + len).ok_or(ZipError::Corrupt)?;
        if u16le(extra, 0) == 1 {
            let mut values = field.as_chunks::<8>().0.iter();
            let mut next = |value: u32| {
                if value == u32::MAX {
                    values.next().map(|b| u64le(b, 0)).ok_or(ZipError::Corrupt)
                } else {
                    Ok(value.into())
                }
            };
            let original = next(original)?;
            return Ok((next(compressed)?, original));
        }
        extra = &extra[len + 4..];
    }
    Err(ZipError::Corrupt)
}

pub fn read_zip(
    reader: &mut (impl Read + Seek),
    page: u32,
    entry_limit: usize,
    ansi: impl Fn(u32, &[u8], bool) -> Option<String>,
    cancelled: impl Fn() -> bool,
) -> Result<Archive, ZipError> {
    let (start, size, count) = directory(reader)?;
    if count > entry_limit as u64 || size > DIRECTORY_LIMIT {
        return Err(ZipError::EntryLimit);
    }
    reader.seek(SeekFrom::Start(start))?;
    // One bounded read (≤ DIRECTORY_LIMIT) instead of three small reads per entry: a
    // 6000-entry archive took ~90 ms in ReadFile calls alone.
    let mut buffer = vec![0; size as usize];
    reader.read_exact(&mut buffer)?;
    let mut directory = io::Cursor::new(buffer).take(size);
    let mut tree = vec![Folder::default()];
    let mut archive = Archive {
        files: 0,
        folders: 0,
        compressed: 0,
        original: 0,
        rows: Vec::new(),
    };
    let (mut bytes, mut extra) = (Vec::new(), Vec::new());
    for _ in 0..count {
        if cancelled() {
            return Err(ZipError::Io);
        }
        let mut header = [0; 46];
        directory.read_exact(&mut header)?;
        if &header[..4] != b"PK\x01\x02" || u16le(&header, 34) != 0 {
            return Err(ZipError::Corrupt);
        }
        let flags = u16le(&header, 8);
        if flags & (1 | 0x40) != 0 {
            return Err(ZipError::Encrypted);
        }
        bytes.resize(usize::from(u16le(&header, 28)), 0);
        extra.resize(usize::from(u16le(&header, 30)), 0);
        directory.read_exact(&mut bytes)?;
        directory.read_exact(&mut extra)?;
        let comment = u64::from(u16le(&header, 32));
        if comment > directory.limit() {
            return Err(ZipError::Corrupt);
        }
        directory
            .get_mut()
            .seek(SeekFrom::Current(comment as i64))?;
        directory.set_limit(directory.limit() - comment);
        let (compressed, original) = zip64_sizes(&extra, u32le(&header, 20), u32le(&header, 24))?;
        let name = if flags & (1 << 11) == 0 && page != 65001 && !bytes.is_ascii() {
            ansi(page, &bytes, true).unwrap_or_else(|| String::from_utf8_lossy(&bytes).into_owned())
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        };
        let folder = name.ends_with(['/', '\\']) || u32le(&header, 38) & 0x10 != 0;
        let mut components = name
            .split(['/', '\\'])
            .filter(|part| !part.is_empty())
            .peekable();
        if components.peek().is_none() {
            return Err(ZipError::Corrupt);
        }
        let mut parent = 0;
        while let Some(part) = components.next() {
            if !folder && components.peek().is_none() {
                tree[parent].files.push((part.into(), original));
                archive.files += 1;
                archive.compressed = archive
                    .compressed
                    .checked_add(compressed)
                    .ok_or(ZipError::Corrupt)?;
                archive.original = archive
                    .original
                    .checked_add(original)
                    .ok_or(ZipError::Corrupt)?;
            } else if let Some(&index) = tree[parent].folders.get(part) {
                parent = index;
            } else {
                if tree.len() > ENTRY_LIMIT * 4 {
                    return Err(ZipError::EntryLimit);
                }
                let index = tree.len();
                tree[parent].folders.insert(part.into(), index);
                tree.push(Folder::default());
                parent = index;
            }
        }
    }
    if directory.limit() != 0 {
        let mut signature = [0; 6];
        directory.read_exact(&mut signature)?;
        if &signature[..4] != b"PK\x05\x05" || u64::from(u16le(&signature, 4)) != directory.limit()
        {
            return Err(ZipError::Corrupt);
        }
    }
    archive.folders = tree.len() - 1;
    // Top level plus one child level, matching the shallow panel tree.
    for (name, &index) in &tree[0].folders {
        if archive.rows.len() >= ROW_LIMIT {
            break;
        }
        let folder = &tree[index];
        archive.rows.push(folder_row(name, 0, folder));
        for (name, &index) in folder.folders.iter().take(ROW_LIMIT - archive.rows.len()) {
            archive.rows.push(folder_row(name, 1, &tree[index]));
        }
        push_files(&mut archive.rows, &folder.files, 1);
    }
    push_files(&mut archive.rows, &tree[0].files, 0);
    Ok(archive)
}

fn folder_row(name: &str, depth: usize, folder: &Folder) -> ArchiveRow {
    ArchiveRow {
        name: name.into(),
        depth,
        children: Some(folder.folders.len() + folder.files.len()),
        size: 0,
    }
}

fn push_files(rows: &mut Vec<ArchiveRow>, files: &[(String, u64)], depth: usize) {
    rows.extend(
        files
            .iter()
            .take(ROW_LIMIT - rows.len())
            .map(|(name, size)| ArchiveRow {
                name: name.clone(),
                depth,
                children: None,
                size: *size,
            }),
    );
}
