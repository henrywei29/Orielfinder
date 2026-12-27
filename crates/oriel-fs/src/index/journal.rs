use super::*;
use crate::CancellationToken;
use std::{
    collections::HashSet,
    fs::{File, OpenOptions},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        FileIdInfo, GetFileInformationByHandleEx, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_READ_ATTRIBUTES,
    },
    System::{Ioctl::*, IO::DeviceIoControl},
};
fn handle(f: &File) -> HANDLE {
    HANDLE(f.as_raw_handle())
}
pub(super) fn file_id(p: &Path) -> Option<FileId> {
    let f = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(7)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(p)
        .ok()?;
    let mut id = FILE_ID_INFO::default();
    // SAFETY: the open directory handle and correctly typed output are live through the call.
    unsafe {
        GetFileInformationByHandleEx(
            handle(&f),
            FileIdInfo,
            (&mut id as *mut FILE_ID_INFO).cast(),
            size_of_val(&id) as u32,
        )
    }
    .ok()?;
    Some(FileId {
        volume: id.VolumeSerialNumber,
        id: id.FileId.Identifier,
    })
}
pub(super) fn device(volume: &Path) -> Option<File> {
    let volume = volume.to_str()?;
    let s = volume
        .strip_prefix(r"\\?\")
        .unwrap_or(volume)
        .trim_end_matches('\\');
    if s.len() != 2 || !s.ends_with(':') {
        return None;
    }
    OpenOptions::new()
        .access_mode(0)
        .share_mode(7)
        .open(format!(r"\\.\{s}"))
        .ok()
}
fn ioctl<T>(file: &File, code: u32, input: Option<&T>, out: &mut [u8]) -> Option<usize> {
    let mut used = 0;
    // SAFETY: the synchronous call borrows a native input and a sized writable output only until return.
    unsafe {
        DeviceIoControl(
            handle(file),
            code,
            input.map(|p| std::ptr::from_ref(p).cast()),
            input.map_or(0, |p| size_of_val(p) as u32),
            Some(out.as_mut_ptr().cast()),
            out.len() as u32,
            Some(&mut used),
            None,
        )
    }
    .ok()?;
    (used as usize <= out.len()).then_some(used as usize)
}
pub(super) fn device_number(file: &File) -> Option<STORAGE_DEVICE_NUMBER> {
    let mut bytes = [0; size_of::<STORAGE_DEVICE_NUMBER>()];
    let used = ioctl::<()>(file, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, &mut bytes)?;
    if used != bytes.len() {
        return None;
    }
    // SAFETY: the complete record contains only u32 fields. The buffer is byte-aligned.
    Some(unsafe {
        bytes
            .as_ptr()
            .cast::<STORAGE_DEVICE_NUMBER>()
            .read_unaligned()
    })
}

pub(super) fn bus_type(volume: &Path) -> Option<u32> {
    let file = device(volume)?;
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        ..Default::default()
    };
    let mut bytes = [0; 4096];
    let used = ioctl(
        &file,
        IOCTL_STORAGE_QUERY_PROPERTY,
        Some(&query),
        &mut bytes,
    )?;
    // STORAGE_DEVICE_DESCRIPTOR.BusType follows the four string offsets.
    Some(u32::from_le_bytes(field(&bytes[..used], 28)?))
}

pub(super) fn seek_penalty(volume: &Path) -> bool {
    let Some(f) = device(volume) else {
        return false;
    };
    let q = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        ..Default::default()
    };
    let mut bytes = [0; 32];
    ioctl(&f, IOCTL_STORAGE_QUERY_PROPERTY, Some(&q), &mut bytes)
        .is_some_and(|n| incurs_seek_penalty(&bytes[..n]))
}
fn incurs_seek_penalty(descriptor: &[u8]) -> bool {
    descriptor.get(8).is_some_and(|v| *v != 0)
}
fn field<const N: usize>(b: &[u8], i: usize) -> Option<[u8; N]> {
    b.get(i..i + N)?.try_into().ok()
}
fn journal_handle(volume: &Path) -> Option<(File, (u64, i64, i64))> {
    // Some volume stacks accept unprivileged journal controls only on the filesystem
    // root handle. Both routes use ordinary shared, metadata-only access.
    let query = |file: File| {
        let state = query_cursor(&file)?;
        Some((file, state))
    };
    device(volume).and_then(query).or_else(|| {
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode(7)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(volume)
            .ok()?;
        query(file)
    })
}
pub(super) fn cursor(volume: &Path) -> Option<(u64, i64, i64)> {
    Some(journal_handle(volume)?.1)
}
fn query_cursor(file: &File) -> Option<(u64, i64, i64)> {
    let mut b = [0u8; 128];
    let n = ioctl::<()>(file, FSCTL_QUERY_USN_JOURNAL, None, &mut b)?;
    let b = &b[..n];
    Some((
        u64::from_le_bytes(field(b, 0)?),
        i64::from_le_bytes(field(b, 8)?).max(i64::from_le_bytes(field(b, 24)?)),
        i64::from_le_bytes(field(b, 16)?),
    ))
}
fn records(mut b: &[u8], mut visit: impl FnMut([u8; 16], [u8; 16])) -> Option<usize> {
    let mut n = 0;
    while !b.is_empty() {
        let len = u32::from_le_bytes(field(b, 0)?) as usize;
        let (record, rest) = b.split_at_checked(len)?;
        let (width, min) = match u16::from_le_bytes(field(record, 4)?) {
            2 => (8, 60),
            3 => (16, 76),
            _ => return None,
        };
        if len < min || !len.is_multiple_of(8) {
            return None;
        }
        let mut id = [0; 16];
        let mut parent = [0; 16];
        id[..width].copy_from_slice(&record[8..8 + width]);
        parent[..width].copy_from_slice(&record[8 + width..8 + 2 * width]);
        visit(id, parent);
        b = rest;
        n += 1;
    }
    Some(n)
}
pub(super) fn delta(
    s: &IndexSnapshot,
    root: &Root,
    token: &CancellationToken,
) -> Option<(i64, usize, HashSet<u32>)> {
    let (file, (id, lowest, end)) = journal_handle(&root.volume)?;
    if root.journal != id || root.next < lowest || root.next > end {
        return None;
    }
    let mut next = root.next;
    let mut dirty = HashSet::new();
    let mut count = 0;
    let mut buf = vec![0; 65536];
    while next < end && !token.is_cancelled() {
        let q = READ_USN_JOURNAL_DATA_V1 {
            StartUsn: next,
            ReasonMask: u32::MAX,
            UsnJournalID: id,
            MinMajorVersion: 2,
            MaxMajorVersion: 3,
            ..Default::default()
        };
        let n = ioctl(
            &file,
            FSCTL_READ_UNPRIVILEGED_USN_JOURNAL,
            Some(&q),
            &mut buf,
        )?;
        let b = &buf[..n];
        let advanced = i64::from_le_bytes(field(b, 0)?);
        if advanced <= next {
            return None;
        }
        count += records(&b[8..], |file, parent| {
            for value in [parent, file] {
                if let Some(entry) = s.get_id(&FileId {
                    volume: root.serial,
                    id: value,
                }) {
                    dirty.insert(entry);
                }
            }
        })?;
        next = advanced;
    }
    (!token.is_cancelled()).then_some((end, count, dirty))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hdd_descriptor_distinguishes_seek_penalty() {
        let mut d = [0; 12];
        assert!(!incurs_seek_penalty(&d));
        d[8] = 1;
        assert!(incurs_seek_penalty(&d));
        assert!(!incurs_seek_penalty(&d[..8]));
    }
    #[test]
    fn decodes_both_record_widths_and_rejects_truncation() {
        for (version, width, len) in [(2u16, 8, 64u32), (3, 16, 80)] {
            let mut b = vec![0; len as usize];
            b[..4].copy_from_slice(&len.to_le_bytes());
            b[4..6].copy_from_slice(&version.to_le_bytes());
            b[8..8 + width].fill(7);
            b[8 + width..8 + 2 * width].fill(9);
            assert_eq!(
                records(&b, |id, parent| {
                    assert_eq!(&id[..width], vec![7; width]);
                    assert_eq!(&parent[..width], vec![9; width]);
                    assert!(id[width..].iter().all(|v| *v == 0));
                }),
                Some(1)
            );
            assert_eq!(records(&b[..24], |_, _| {}), None);
        }
    }
}
