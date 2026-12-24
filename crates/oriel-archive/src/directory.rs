use super::ArchiveError;
use std::io::{Read, Seek, SeekFrom};
pub const DIRECTORY_LIMIT: u64 = 32 * 1024 * 1024;

fn u16le(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn u32le(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}
fn u64le(b: &[u8], i: usize) -> u64 {
    u64::from(u32le(b, i)) | (u64::from(u32le(b, i + 4)) << 32)
}

/// The central directory bounds and the following EOCD (or ZIP64 EOCD).
pub struct Directory {
    pub start: u64,
    pub size: u64,
    pub count: usize,
    pub boundary: u64,
}
impl Directory {
    pub fn locate(
        reader: &mut (impl Read + Seek),
        entry_limit: usize,
    ) -> Result<Self, ArchiveError> {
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
                &record[..4] == b"PK\x05\x06"
                    && i + 22 + usize::from(u16le(record, 20)) == tail.len()
            })
            .map(|(i, _)| i)
            .ok_or(ArchiveError::Corrupt)?;
        let eocd = tail_start + end as u64;
        let end = &tail[end..];

        let classic_count = u64::from(u16le(end, 10));
        let classic_size = u64::from(u32le(end, 12));
        let classic_start = u64::from(u32le(end, 16));
        if u16le(end, 4) != 0 || u16le(end, 6) != 0 || u16le(end, 8) != u16le(end, 10) {
            return Err(ArchiveError::MultiDisk);
        }
        let (mut count, mut size, mut start, mut boundary) =
            (classic_count, classic_size, classic_start, eocd);
        if let Some(locator) = eocd.checked_sub(20) {
            let mut record = [0; 20];
            reader.seek(SeekFrom::Start(locator))?;
            reader.read_exact(&mut record)?;
            if &record[..4] == b"PK\x06\x07" {
                if u32le(&record, 4) != 0 || u32le(&record, 16) != 1 {
                    return Err(ArchiveError::MultiDisk);
                }
                boundary = u64le(&record, 8);
                if locator.checked_sub(boundary).is_none_or(|len| len < 56) {
                    return Err(ArchiveError::Corrupt);
                }
                reader.seek(SeekFrom::Start(boundary))?;
                let mut record = [0; 56];
                reader.read_exact(&mut record)?;
                if &record[..4] != b"PK\x06\x06" || u64le(&record, 4) != locator - boundary - 12 {
                    return Err(ArchiveError::Corrupt);
                }
                if u32le(&record, 16) != 0
                    || u32le(&record, 20) != 0
                    || u64le(&record, 24) != u64le(&record, 32)
                {
                    return Err(ArchiveError::MultiDisk);
                }
                // ZIP64 EOCD v2 carries the central directory encryption parameters.
                if u16le(&record, 14) >= 62 && locator - boundary >= 78 {
                    return Err(ArchiveError::Unsupported);
                }
                count = u64le(&record, 32);
                size = u64le(&record, 40);
                start = u64le(&record, 48);
                for (old, sentinel, new) in [
                    (classic_count, 65535, count),
                    (classic_size, u32::MAX.into(), size),
                    (classic_start, u32::MAX.into(), start),
                ] {
                    if old != sentinel && old != new {
                        return Err(ArchiveError::Corrupt);
                    }
                }
            }
        }
        if size > DIRECTORY_LIMIT {
            return Err(ArchiveError::DirectoryTooLarge);
        }
        if count > entry_limit as u64 {
            return Err(ArchiveError::EntryLimit);
        }
        if start.checked_add(size).is_none_or(|end| end > boundary) || count > size / 46 {
            return Err(ArchiveError::Corrupt);
        }
        Ok(Self {
            start,
            size,
            count: count as usize,
            boundary,
        })
    }
}
pub struct Record<'a> {
    pub name: &'a [u8],
    pub extra: &'a [u8],
    pub flags: u16,
    pub(crate) aes: Option<super::encryption::AesField>,
    pub method: u16,
    pub crc: u32,
    pub date: u16,
    pub time: u16,
    pub attributes: u32,
    pub original: u64,
    pub compressed: u64,
    pub local: u64,
    pub zip64_bytes: usize,
    pub wide_sizes: bool,
}
impl<'a> Record<'a> {
    pub fn take(bytes: &mut &'a [u8]) -> Result<Self, ArchiveError> {
        let record = Self::take_member(bytes)?;
        if record.flags & 0x41 != 0 {
            return Err(ArchiveError::Encrypted);
        }
        Ok(record)
    }
    pub(crate) fn take_member(bytes: &mut &'a [u8]) -> Result<Self, ArchiveError> {
        let h = bytes.get(..46).ok_or(ArchiveError::Corrupt)?;
        if &h[..4] != b"PK\x01\x02" {
            return Err(ArchiveError::Corrupt);
        }
        let flags = u16le(h, 8);
        if flags & 0x2040 != 0 {
            return Err(ArchiveError::Unsupported);
        }
        let method = u16le(h, 10);
        let mut aes = None;
        let name_end = 46 + usize::from(u16le(h, 28));
        let extra_end = name_end + usize::from(u16le(h, 30));
        let name = bytes.get(46..name_end).ok_or(ArchiveError::Corrupt)?;
        let extra = bytes
            .get(name_end..extra_end)
            .ok_or(ArchiveError::Corrupt)?;
        *bytes = bytes
            .get(extra_end + usize::from(u16le(h, 32))..)
            .ok_or(ArchiveError::Corrupt)?;
        let mut fields = extra;
        let mut extended = None;
        while !fields.is_empty() {
            let header = fields.get(..4).ok_or(ArchiveError::Corrupt)?;
            let end = 4 + usize::from(u16le(header, 2));
            let data = fields.get(4..end).ok_or(ArchiveError::Corrupt)?;
            if u16le(header, 0) == 1 && extended.replace(data).is_some() {
                return Err(ArchiveError::Corrupt);
            }
            if u16le(header, 0) == 0x9901 && method == 99 {
                if aes.is_some() || flags & 1 == 0 {
                    return Err(ArchiveError::Corrupt);
                }
                aes = Some(super::encryption::AesField::parse(data)?);
            }
            fields = &fields[end..];
        }
        if method == 99 && aes.is_none() {
            return Err(ArchiveError::Corrupt);
        }
        let mut values = extended.unwrap_or_default();
        let mut wide = |v| -> Result<u64, ArchiveError> {
            if v != u32::MAX {
                return Ok(u64::from(v));
            }
            let (head, rest) = values.split_at_checked(8).ok_or(ArchiveError::Corrupt)?;
            values = rest;
            Ok(u64le(head, 0))
        };
        let original = wide(u32le(h, 24))?;
        let compressed = wide(u32le(h, 20))?;
        let local = wide(u32le(h, 42))?;
        let disk = u16le(h, 34);
        let disk = if disk == u16::MAX {
            u32le(values.get(..4).ok_or(ArchiveError::Corrupt)?, 0)
        } else {
            disk.into()
        };
        if disk != 0 {
            return Err(ArchiveError::MultiDisk);
        }
        let zip64_bytes = extended.unwrap_or_default().len() - values.len()
            + usize::from(u16le(h, 34) == u16::MAX) * 4;
        Ok(Self {
            zip64_bytes,
            name,
            extra,
            flags,
            method,
            aes,
            crc: u32le(h, 16),
            date: u16le(h, 14),
            time: u16le(h, 12),
            attributes: u32le(h, 38),
            original,
            compressed,
            local,
            wide_sizes: u32le(h, 20) == u32::MAX || u32le(h, 24) == u32::MAX,
        })
    }
}
pub(crate) fn valid_trailer(bytes: &[u8]) -> bool {
    bytes.is_empty()
        || bytes.len() >= 6
            && &bytes[..4] == b"PK\x05\x05"
            && bytes.len() == 6 + usize::from(u16le(bytes, 4))
}
