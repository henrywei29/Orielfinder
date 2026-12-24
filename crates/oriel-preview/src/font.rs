//! Reads only the SFNT directory and family-name records, also for the first TTC face.
use std::io::{Read, Seek, SeekFrom};

#[derive(Debug, PartialEq, Eq)]
pub struct FontInfo {
    pub family: String,
    pub faces: u32,
}

fn word(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        data.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn dword(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

pub fn parse_font(reader: &mut (impl Read + Seek)) -> Option<FontInfo> {
    let length = reader.seek(SeekFrom::End(0)).ok()?;
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut header = [0; 16];
    reader.read_exact(&mut header[..12]).ok()?;
    let faces = if &header[..4] == b"ttcf" {
        let count = dword(&header, 8)?;
        if !matches!(dword(&header, 4)?, 0x10000 | 0x20000)
            || count == 0
            || 12 + u64::from(count) * 4 > length
        {
            return None;
        }
        reader.read_exact(&mut header[12..16]).ok()?;
        let first = u64::from(dword(&header, 12)?);
        if first < 12 + u64::from(count) * 4 {
            return None;
        }
        reader.seek(SeekFrom::Start(first)).ok()?;
        reader.read_exact(&mut header[..12]).ok()?;
        count
    } else {
        1
    };
    if !matches!(&header[..4], b"\0\x01\0\0" | b"OTTO" | b"true" | b"typ1") {
        return None;
    }
    let mut tables = vec![0; usize::from(word(&header, 4)?) * 16];
    reader.read_exact(&mut tables).ok()?;
    let record = tables
        .as_chunks::<16>()
        .0
        .iter()
        .find(|table| &table[..4] == b"name")?;
    let offset = u64::from(dword(record, 8)?);
    let size = u64::from(dword(record, 12)?);
    if size > 1_048_576 || offset + size > length {
        return None;
    }
    let mut name = vec![0; size as usize];
    reader.seek(SeekFrom::Start(offset)).ok()?;
    reader.read_exact(&mut name).ok()?;
    let count = usize::from(word(&name, 2)?);
    let start = usize::from(word(&name, 4)?);
    if word(&name, 0)? > 1 || start < 6 + count * 12 {
        return None;
    }
    let strings = name.get(start..)?;
    let mut mac = None;
    for r in name.get(6..6 + count * 12)?.as_chunks::<12>().0 {
        if word(r, 6)? != 1 {
            continue;
        }
        let offset = usize::from(word(r, 10)?);
        let len = usize::from(word(r, 8)?);
        let Some(value) = strings.get(offset..offset + len).filter(|v| !v.is_empty()) else {
            continue;
        };
        let platform = word(r, 0)?;
        if platform == 3 && len.is_multiple_of(2) {
            let units: Vec<_> = value
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_be_bytes)
                .collect();
            if let Ok(family) = String::from_utf16(&units) {
                return Some(FontInfo { family, faces });
            }
        }
        if platform == 1 && mac.is_none() {
            mac = Some(
                value
                    .iter()
                    .map(|&b| if b.is_ascii() { char::from(b) } else { '?' })
                    .collect(),
            );
        }
    }
    mac.map(|family| FontInfo { family, faces })
}
