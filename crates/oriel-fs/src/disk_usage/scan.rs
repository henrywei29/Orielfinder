//! Directory handles only. Never open a file to query size or hard-link identity.
use super::tree::Flags;
use crate::{enumerate::scan_all, path::wide_path, CancellationToken, FsError};
use std::{mem::offset_of, path::Path, sync::OnceLock};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Storage::FileSystem::*,
        System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL},
    },
};

pub(super) struct Entry {
    pub name: Vec<u16>,
    pub flags: Flags,
    pub size: u64,
    pub allocated: u64,
    pub key: [u8; 16],
}

fn classify(attrs: u32, tag: u32) -> Flags {
    let reparse = attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;
    // IO_REPARSE_TAG_CLOUD and CLOUD_1 through CLOUD_F differ only at bits 12..15.
    let cloud_tag = tag & !0xf000 == 0x9000001a;
    let directory = attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    // Non-surrogates such as WOF and DEDUP store real file data.
    let link = reparse
        && if directory {
            !cloud_tag
        } else {
            tag & 0x2000_0000 != 0
        };
    let recall = FILE_ATTRIBUTE_RECALL_ON_OPEN.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;
    Flags {
        directory,
        link,
        cloud: !link && attrs & recall != 0,
    }
}
fn entry(name: &[u16], attrs: u32, tag: u32, size: u64, allocated: u64, key: [u8; 16]) -> Entry {
    let flags = classify(attrs, tag);
    let data = !flags.directory && !flags.link;
    Entry {
        name: name.to_vec(),
        flags,
        size: if data { size } else { 0 },
        allocated: if data { allocated } else { 0 },
        key: if data { key } else { [0; 16] },
    }
}

pub(super) fn lower_priority() {
    // SAFETY: the pseudo-handle refers to the calling background thread only.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}
fn code(e: windows::core::Error) -> u32 {
    FsError::windows(e, false).raw_code
}

pub(super) fn missing(path: &Path) -> bool {
    let Ok(wide) = wide_path(path) else {
        return false;
    };
    // SAFETY: wide_path returns a live NUL-terminated path. Access denied,
    // offline shares and all other uncertain results must preserve the node.
    unsafe {
        GetFileAttributesW(PCWSTR(wide.as_ptr())) == INVALID_FILE_ATTRIBUTES
            && matches!(code(windows::core::Error::from_win32()), 2 | 3)
    }
}

struct Directory(HANDLE);
impl Drop for Directory {
    fn drop(&mut self) {
        // SAFETY: sole owner of a successful CreateFileW result.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn open(path: &[u16]) -> Result<Directory, u32> {
    // SAFETY: path comes from wide_path, is NUL terminated and lives through both calls.
    let attrs = unsafe { GetFileAttributesW(PCWSTR(path.as_ptr())) };
    if attrs == INVALID_FILE_ATTRIBUTES {
        return Err(code(windows::core::Error::from_win32()));
    }
    if attrs & FILE_ATTRIBUTE_DIRECTORY.0 == 0 {
        return Err(267);
    }
    if attrs & (FILE_ATTRIBUTE_RECALL_ON_OPEN.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0) != 0 {
        return Err(1920);
    }
    // SAFETY: no borrowed output storage. Open the reparse point itself, including
    // when a directory has been replaced with a junction since its parent was read.
    let dir = Directory(
        unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                FILE_LIST_DIRECTORY.0 | FILE_READ_ATTRIBUTES.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_OPEN_NO_RECALL,
                None,
            )
        }
        .map_err(code)?,
    );
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: live handle and matching, initialized output structure.
    let result = unsafe {
        GetFileInformationByHandleEx(
            dir.0,
            FileAttributeTagInfo,
            (&mut info as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
            size_of_val(&info) as u32,
        )
    };
    match result {
        Ok(()) if !classify(info.FileAttributes, info.ReparseTag).descend() => return Err(1920),
        Err(e) if attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 => return Err(code(e)),
        _ => {}
    }
    Ok(dir)
}

fn supports_ids(dir: &Directory) -> bool {
    let mut fs = [0; 32];
    // SAFETY: valid directory handle and writable file-system name buffer.
    if unsafe { GetVolumeInformationByHandleW(dir.0, None, None, None, None, Some(&mut fs)) }
        .is_err()
    {
        return false;
    }
    let name = String::from_utf16_lossy(&fs[..fs.iter().position(|&c| c == 0).unwrap_or(fs.len())]);
    name.eq_ignore_ascii_case("NTFS") || name.eq_ignore_ascii_case("ReFS")
}

fn cluster(path: &[u16]) -> u64 {
    let mut root = vec![0u16; 32768];
    let (mut sectors, mut bytes) = (0, 0);
    // SAFETY: input and volume root are NUL terminated on success, outputs live
    // through the synchronous calls. If geometry is unavailable use a 4 KiB estimate.
    unsafe {
        if GetVolumePathNameW(PCWSTR(path.as_ptr()), &mut root).is_ok()
            && GetDiskFreeSpaceW(
                PCWSTR(root.as_ptr()),
                Some(&mut sectors),
                Some(&mut bytes),
                None,
                None,
            )
            .is_ok()
        {
            return (u64::from(sectors) * u64::from(bytes)).max(1);
        }
    }
    4096
}

#[derive(Default)]
pub(super) struct Volume {
    ids: OnceLock<bool>,
    cluster: OnceLock<u64>,
}

fn batch(buf: &[u64], ids: bool, visit: &mut impl FnMut(Entry)) -> Result<(), u32> {
    const NAME: usize = offset_of!(FILE_ID_EXTD_DIR_INFO, FileName);
    let mut offset = 0;
    let len = size_of_val(buf);
    while offset + size_of::<FILE_ID_EXTD_DIR_INFO>() <= len {
        // SAFETY: u64 storage is 8-byte aligned, every offset is checked, all
        // fields are integer data, and at least one full header remains.
        let info = unsafe { &*buf.as_ptr().add(offset / 8).cast::<FILE_ID_EXTD_DIR_INFO>() };
        let bytes = info.FileNameLength as usize;
        let next = info.NextEntryOffset as usize;
        if bytes == 0
            || !bytes.is_multiple_of(2)
            || offset + NAME + bytes > len
            || (next != 0 && (next < NAME + bytes || !next.is_multiple_of(8)))
        {
            return Err(13);
        }
        // SAFETY: UTF-16 payload is aligned and entirely within the buffer.
        let name = unsafe {
            std::slice::from_raw_parts(
                buf.as_ptr().cast::<u16>().add((offset + NAME) / 2),
                bytes / 2,
            )
        };
        if name != [46] && name != [46, 46] {
            visit(entry(
                name,
                info.FileAttributes,
                info.ReparsePointTag,
                info.EndOfFile.max(0) as u64,
                info.AllocationSize.max(0) as u64,
                if ids { info.FileId.Identifier } else { [0; 16] },
            ));
        }
        if next == 0 {
            return Ok(());
        }
        offset += next;
    }
    Err(13)
}

pub(super) fn read(
    path: &Path,
    cancel: &CancellationToken,
    volume: &Volume,
    buf: &mut [u64],
    mut visit: impl FnMut(Entry),
) -> Result<(), u32> {
    let wide = wide_path(path).map_err(|e| e.raw_code)?;
    let dir = open(&wide)?;
    let ids = *volume.ids.get_or_init(|| supports_ids(&dir));
    let mut first = true;
    while !cancel.is_cancelled() {
        // SAFETY: aligned, writable buffer with exact byte capacity, kept alive
        // through the call and parsed before the next synchronous query.
        let result = unsafe {
            GetFileInformationByHandleEx(
                dir.0,
                FileIdExtdDirectoryInfo,
                buf.as_mut_ptr().cast(),
                size_of_val(buf) as u32,
            )
        };
        match result.map_err(code) {
            Ok(()) => {
                batch(buf, ids, &mut visit)?;
                first = false;
            }
            Err(18) => break,
            Err(1 | 50 | 87 | 120 | 124) if first => {
                let unit = *volume.cluster.get_or_init(|| cluster(&wide));
                scan_all(path, cancel, |name, data| {
                    let size = u64::from(data.nFileSizeHigh) << 32 | u64::from(data.nFileSizeLow);
                    visit(entry(
                        name,
                        data.dwFileAttributes,
                        data.dwReserved0,
                        size,
                        size.div_ceil(unit).saturating_mul(unit),
                        [0; 16],
                    ));
                })
                .map_err(|e| e.raw_code)?;
                break;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_non_redirecting_files_keep_sizes() {
        let attrs = FILE_ATTRIBUTE_REPARSE_POINT.0;
        for tag in [0x80000013, 0x80000017, 0x80000018] {
            let file = entry(&[65], attrs, tag, 91, 42, [3; 16]);
            assert!(!file.flags.link);
            assert_eq!((file.size, file.allocated, file.key), (91, 42, [3; 16]));
            assert!(classify(attrs | FILE_ATTRIBUTE_DIRECTORY.0, tag).link);
        }
        assert!(classify(attrs, 0xa000000c).link);
    }
    #[test]
    fn real_directory_supplies_file_ids_and_allocation() {
        let path = Path::new(oriel_core::test_root::ROOT).join(r"fixtures\m8-zip");
        let volume = Volume::default();
        let mut entries = Vec::new();
        read(
            &path,
            &CancellationToken::default(),
            &volume,
            &mut vec![0; 8192],
            |e| entries.push(e),
        )
        .unwrap();
        let file = entries
            .iter()
            .find(|e| e.size > 1024 * 1024 && !e.flags.directory)
            .unwrap();
        assert!(file.allocated > 0);
        if volume.ids.get() == Some(&true) {
            assert_ne!(file.key, [0; 16]);
        } else {
            eprintln!("SKIP file IDs: volume is not NTFS or ReFS");
        }
    }
    #[test]
    fn cloud_and_redirection_policy() {
        let dir = FILE_ATTRIBUTE_DIRECTORY.0 | FILE_ATTRIBUTE_REPARSE_POINT.0;
        for tag in [0xa0000003, 0xa000000c, 0x12345] {
            let e = entry(&[65], dir, tag, 500, 1024, [8; 16]);
            assert!(e.flags.link && !e.flags.descend());
            assert_eq!((e.size, e.allocated), (0, 0));
        }
        // Deduplicated and WOF files keep their size; a file symlink does not.
        let file = FILE_ATTRIBUTE_REPARSE_POINT.0;
        for tag in [0x80000013, 0x80000017, 0x80000018] {
            assert_eq!(entry(&[65], file, tag, 500, 1024, [0; 16]).size, 500);
        }
        assert_eq!(entry(&[65], file, 0xa000000c, 500, 0, [0; 16]).size, 0);
        for tag in [0x9000001a, 0x9000101a, 0x9000f01a] {
            assert!(classify(dir, tag).descend());
            for recall in [
                FILE_ATTRIBUTE_RECALL_ON_OPEN,
                FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            ] {
                let f = classify(dir | recall.0, tag);
                assert!(f.cloud && !f.descend());
                let file = entry(
                    &[65],
                    FILE_ATTRIBUTE_REPARSE_POINT.0 | recall.0,
                    tag,
                    123,
                    4,
                    [0; 16],
                );
                assert!(file.flags.cloud);
                assert_eq!((file.size, file.allocated), (123, 4));
            }
        }
    }
}
