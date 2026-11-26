use miniz_oxide::{
    deflate::compress_to_vec,
    inflate::stream::{inflate, InflateState},
    DataFormat, MZFlush, MZStatus,
};
use std::{borrow::Cow, collections::HashSet};

const LOCAL: u32 = 0x0403_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;
const END64: u32 = 0x0606_4b50;
const LOCATOR64: u32 = 0x0706_4b50;
const DESCRIPTOR: u32 = 0x0807_4b50;
const MAX_ENTRIES: usize = 10_000;
const MAX_INFLATED: usize = 256 * 1024 * 1024;

pub(super) struct Entry<'a> {
    pub name: &'a str,
    method: u16,
    crc: u32,
    size: usize,
    data: Cow<'a, [u8]>,
}

impl Entry<'_> {
    pub fn inflate(&self) -> Option<Cow<'_, [u8]>> {
        let bytes = if self.method == 0 {
            (self.size == self.data.len()).then_some(Cow::Borrowed(self.data.as_ref()))?
        } else {
            let mut output = vec![0; self.size];
            let result = inflate(
                &mut InflateState::new_boxed(DataFormat::Raw),
                &self.data,
                &mut output,
                MZFlush::Finish,
            );
            if result.status != Ok(MZStatus::StreamEnd)
                || result.bytes_consumed != self.data.len()
                || result.bytes_written != self.size
            {
                return None;
            }
            Cow::Owned(output)
        };
        (crc(&bytes) == self.crc).then_some(bytes)
    }

    pub fn replace(&mut self, bytes: Vec<u8>) {
        self.crc = crc(&bytes);
        self.size = bytes.len();
        let compressed = compress_to_vec(&bytes, 6);
        if compressed.len() < bytes.len() && within_ratio(bytes.len(), compressed.len()) {
            self.method = 8;
            self.data = Cow::Owned(compressed);
        } else {
            self.method = 0;
            self.data = Cow::Owned(bytes);
        }
    }
}

pub(super) fn read(bytes: &[u8]) -> Option<Vec<Entry<'_>>> {
    let (start, end, count) = directory(bytes)?;
    if !(1..=MAX_ENTRIES).contains(&count) {
        return None;
    }

    let mut names = HashSet::new();
    let mut spans = Vec::with_capacity(count);
    let mut entries = Vec::with_capacity(count);
    let mut pos = start;
    let mut inflated = 0_usize;
    for _ in 0..count {
        let header = bytes.get(pos..pos.checked_add(46)?)?;
        if u32_at(header, 0)? != CENTRAL || u16_at(header, 34)? != 0 {
            return None;
        }
        let flags = u16_at(header, 8)?;
        let method = u16_at(header, 10)?;
        let checksum = u32_at(header, 16)?;
        let len = usize::from(u16_at(header, 28)?);
        let extra = usize::from(u16_at(header, 30)?);
        let comment = usize::from(u16_at(header, 32)?);
        let name_start = pos + 46;
        let name = std::str::from_utf8(bytes.get(name_start..name_start + len)?).ok()?;
        let extra_start = name_start + len;
        pos = extra_start + extra + comment;
        let values = [
            u32_at(header, 24)?,
            u32_at(header, 20)?,
            u32_at(header, 42)?,
        ];
        let [size, packed, local] = extended(bytes.get(extra_start..extra_start + extra)?, values)?;
        inflated = inflated.checked_add(size)?;
        // A per-entry ratio bound includes a 1 MiB allowance for small XML parts.
        if pos > end
            || inflated > MAX_INFLATED
            || !within_ratio(size, packed)
            || !matches!(method, 0 | 8)
            || flags & !0x080e != 0
            || !valid_name(name)
            || !names.insert(name.trim_end_matches('/').to_ascii_lowercase())
        {
            return None;
        }

        let h = bytes.get(local..local.checked_add(30)?)?;
        if u32_at(h, 0)? != LOCAL
            || u16_at(h, 6)? != flags
            || u16_at(h, 8)? != method
            || usize::from(u16_at(h, 26)?) != len
            || bytes.get(local + 30..local + 30 + len)? != name.as_bytes()
        {
            return None;
        }
        let extra_start = local + 30 + len;
        let data_start = extra_start + usize::from(u16_at(h, 28)?);
        let local_values = [u32_at(h, 22)?, u32_at(h, 18)?];
        let local_sizes = extended(bytes.get(extra_start..data_start)?, local_values)?;
        let data_end = data_start.checked_add(packed)?;
        if data_end > start {
            return None;
        }
        let sizes = [size, packed];
        let local_crc = u32_at(h, 14)?;
        let record_end = if flags & 8 == 0 {
            if local_sizes != sizes || local_crc != checksum {
                return None;
            }
            data_end
        } else {
            if local_crc != 0 && local_crc != checksum
                || local_sizes != [0, 0] && local_sizes != sizes
            {
                return None;
            }
            let wide = local_values.contains(&u32::MAX) || values[..2].contains(&u32::MAX);
            descriptor(bytes, data_end, checksum, sizes, wide)?
        };
        if record_end > start {
            return None;
        }
        spans.push((local, record_end));
        entries.push(Entry {
            name,
            method,
            crc: checksum,
            size,
            data: Cow::Borrowed(bytes.get(data_start..data_end)?),
        });
    }
    if pos != end {
        return None;
    }
    // Reject overlapping, hidden or unindexed local records.
    spans.sort_unstable();
    let mut cursor = 0;
    for (from, to) in spans {
        if from != cursor {
            return None;
        }
        cursor = to;
    }
    (cursor == start).then_some(entries)
}

fn directory(bytes: &[u8]) -> Option<(usize, usize, usize)> {
    let end = (bytes.len().saturating_sub(65_557)..=bytes.len().checked_sub(22)?)
        .rev()
        .find(|&i| {
            u32_at(bytes, i) == Some(END)
                && u16_at(bytes, i + 20).is_some_and(|n| i + 22 + usize::from(n) == bytes.len())
        })?;
    if u32_at(bytes, end + 4)? != 0 {
        return None;
    }
    let [disk_count, count, size, start] = [
        usize::from(u16_at(bytes, end + 8)?),
        usize::from(u16_at(bytes, end + 10)?),
        u32_at(bytes, end + 12)? as usize,
        u32_at(bytes, end + 16)? as usize,
    ];
    if let Some(locator) = end
        .checked_sub(20)
        .filter(|&at| u32_at(bytes, at) == Some(LOCATOR64))
    {
        let at = usize_at(bytes, locator + 8)?;
        if at.checked_add(56)? > locator
            || u32_at(bytes, at)? != END64
            || u32_at(bytes, locator + 4)? != 0
            || u32_at(bytes, locator + 16)? != 1
            || u32_at(bytes, at + 16)? != 0
            || u32_at(bytes, at + 20)? != 0
            || at.checked_add(12)?.checked_add(usize_at(bytes, at + 4)?)? != locator
        {
            return None;
        }
        let total = usize_at(bytes, at + 32)?;
        let length = usize_at(bytes, at + 40)?;
        let offset = usize_at(bytes, at + 48)?;
        let consistent = |old, limit, new| old == limit || old == new;
        if usize_at(bytes, at + 4)? < 44
            || usize_at(bytes, at + 24)? != total
            || !consistent(disk_count, u16::MAX as usize, total)
            || !consistent(count, u16::MAX as usize, total)
            || !consistent(size, u32::MAX as usize, length)
            || !consistent(start, u32::MAX as usize, offset)
            || offset.checked_add(length)? != at
        {
            return None;
        }
        return Some((offset, at, total));
    }
    (disk_count == count && start.checked_add(size)? == end).then_some((start, end, count))
}

fn descriptor(
    bytes: &[u8],
    start: usize,
    checksum: u32,
    sizes: [usize; 2],
    wide: bool,
) -> Option<usize> {
    for at in [start + 4, start] {
        if (at != start && u32_at(bytes, start) != Some(DESCRIPTOR))
            || u32_at(bytes, at) != Some(checksum)
        {
            continue;
        }
        let length = if wide { 8 } else { 4 };
        let read = |at| {
            if wide {
                usize_at(bytes, at)
            } else {
                Some(u32_at(bytes, at)? as usize)
            }
        };
        if read(at + 4) == Some(sizes[1]) && read(at + 4 + length) == Some(sizes[0]) {
            return Some(at + 4 + 2 * length);
        }
    }
    None
}

fn within_ratio(size: usize, packed: usize) -> bool {
    size <= packed.saturating_mul(1_000).max(1 << 20)
}

fn valid_name(name: &str) -> bool {
    // An alternate Unicode path, escaped separator or dot component could
    // otherwise address a different relationship part in the consumer.
    !name.contains(['\\', ':', '%', '?', '#'])
        && !name.chars().any(char::is_control)
        && name
            .strip_suffix('/')
            .unwrap_or(name)
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.ends_with(['.', ' ']))
}

fn extended<const N: usize>(mut extra: &[u8], base: [u32; N]) -> Option<[usize; N]> {
    let mut extended = None;
    while !extra.is_empty() {
        let id = u16_at(extra, 0)?;
        let len = 4 + usize::from(u16_at(extra, 2)?);
        if matches!(id, 0x7075 | 0x9901) {
            return None;
        }
        if id == 1 && extended.replace(extra.get(4..len)?).is_some() {
            return None;
        }
        extra = extra.get(len..)?;
    }
    let mut values = base.map(|n| n as usize);
    let mut at = 0;
    for (value, raw) in values.iter_mut().zip(base) {
        if raw == u32::MAX {
            *value = usize_at(extended?, at)?;
            at += 8;
        }
    }
    (extended.unwrap_or_default().len() == at).then_some(values)
}

pub(super) fn write(entries: &[Entry<'_>]) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut central = Vec::new();
    for e in entries {
        let offset = u32::try_from(bytes.len()).ok()?;
        let len = u16::try_from(e.name.len()).ok()?;
        let packed = u32::try_from(e.data.len()).ok()?;
        let size = u32::try_from(e.size).ok()?;
        put32(&mut bytes, &[LOCAL]);
        put16(&mut bytes, &[20, 0x0800, e.method, 0, 0x21]);
        put32(&mut bytes, &[e.crc, packed, size]);
        put16(&mut bytes, &[len, 0]);
        bytes.extend(e.name.as_bytes());
        bytes.extend(e.data.as_ref());
        put32(&mut central, &[CENTRAL]);
        put16(&mut central, &[20, 20, 0x0800, e.method, 0, 0x21]);
        put32(&mut central, &[e.crc, packed, size]);
        put16(&mut central, &[len, 0, 0, 0, 0]);
        put32(&mut central, &[0, offset]);
        central.extend(e.name.as_bytes());
    }
    let offset = u32::try_from(bytes.len()).ok()?;
    let size = u32::try_from(central.len()).ok()?;
    let count = u16::try_from(entries.len()).ok()?;
    bytes.extend(central);
    put32(&mut bytes, &[END]);
    put16(&mut bytes, &[0, 0, count, count]);
    put32(&mut bytes, &[size, offset]);
    put16(&mut bytes, &[0]);
    Some(bytes)
}

fn put16(out: &mut Vec<u8>, values: &[u16]) {
    out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

fn put32(out: &mut Vec<u8>, values: &[u32]) {
    out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn usize_at(bytes: &[u8], offset: usize) -> Option<usize> {
    usize::try_from(u64::from_le_bytes(
        bytes.get(offset..offset + 8)?.try_into().ok()?,
    ))
    .ok()
}

fn crc(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut value = i as u32;
            let mut bit = 0;
            while bit < 8 {
                value = (value >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(value & 1));
                bit += 1;
            }
            table[i] = value;
            i += 1;
        }
        table
    };
    !bytes
        .iter()
        .fold(!0, |crc, b| TABLE[((crc as u8) ^ b) as usize] ^ (crc >> 8))
}

#[cfg(test)]
pub(super) fn fixture(parts: &[(&str, &str)]) -> Vec<u8> {
    let entries = parts
        .iter()
        .map(|(name, text)| Entry {
            name,
            method: 0,
            crc: crc(text.as_bytes()),
            size: text.len(),
            data: Cow::Borrowed(text.as_bytes()),
        })
        .collect::<Vec<_>>();
    write(&entries).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_bounded_zip64_and_refuses_inconsistent_sizes() {
        let bytes = fixture(&[("a.xml", "<a/>")]);
        let end = bytes.len() - 22;
        let start = u32_at(&bytes, end + 16).unwrap() as usize;
        let mut wide = bytes[..35].to_vec(); // local header + a.xml
        wide[18..26].fill(0xff);
        wide[28..30].copy_from_slice(&20_u16.to_le_bytes());
        put16(&mut wide, &[1, 16]);
        wide.extend(4_u64.to_le_bytes());
        wide.extend(4_u64.to_le_bytes());
        wide.extend_from_slice(&bytes[35..end]);
        let end64 = wide.len() as u64;
        put32(&mut wide, &[END64]);
        wide.extend(44_u64.to_le_bytes());
        put16(&mut wide, &[45, 45]);
        put32(&mut wide, &[0, 0]);
        for n in [1, 1, (end - start) as u64, (start + 20) as u64] {
            wide.extend(n.to_le_bytes());
        }
        put32(&mut wide, &[LOCATOR64, 0]);
        wide.extend(end64.to_le_bytes());
        put32(&mut wide, &[1, END, 0]);
        put16(&mut wide, &[u16::MAX, u16::MAX]);
        put32(&mut wide, &[u32::MAX, u32::MAX]);
        put16(&mut wide, &[0]);
        assert_eq!(read(&wide).unwrap()[0].inflate().unwrap().as_ref(), b"<a/>");
        wide[39] = 5; // local ZIP64 uncompressed size
        assert!(read(&wide).is_none());
    }

    #[test]
    fn checks_declared_zip_limits_before_inflating() {
        let names = (0..257).map(|n| format!("{n}.bin")).collect::<Vec<_>>();
        let mut entries = names
            .iter()
            .map(|name| Entry {
                name,
                method: 8,
                crc: 0,
                size: 1 << 20,
                data: Cow::Borrowed(b"x"),
            })
            .collect::<Vec<_>>();
        assert!(read(&write(&entries).unwrap()).is_none());
        entries[0].size += 1;
        assert!(read(&write(&entries[..1]).unwrap()).is_none());
    }
}
