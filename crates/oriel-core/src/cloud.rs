//! Shared metadata checks for file walkers. No file contents are opened here.
use windows::{
    core::PCWSTR,
    Win32::Storage::FileSystem::{
        FindClose, FindFirstFileW, FILE_ATTRIBUTE_REPARSE_POINT, WIN32_FIND_DATAW,
    },
};

/// Metadata-only decision shared by thumbnails, browsing and preview workers.
pub const RECALL_ATTRIBUTES: u32 = 0x0040_0000 | 0x0004_0000 | 0x0000_1000;
pub fn cloud_only(attributes: u32) -> bool {
    attributes & RECALL_ATTRIBUTES != 0
}

/// The files and folders of a cloud drive have this tag. Bits 12 to 15 tell the drives apart.
pub fn is_cloud_tag(tag: u32) -> bool {
    tag & !0xf000 == 0x9000_001a
}

/// Only locally available cloud entries can be traversed through a reparse point.
/// A missing or unknown tag must never allow a junction or symlink through.
pub fn local_entry(attributes: u32, tag: u32) -> bool {
    !cloud_only(attributes)
        && (attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 || is_cloud_tag(tag))
}

/// Query the tag only for reparse points where the caller has no directory listing.
pub fn local_path(attributes: u32, wide_path: impl FnOnce() -> Option<Vec<u16>>) -> bool {
    if cloud_only(attributes) {
        return false;
    }
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 {
        return true;
    }
    wide_path()
        .and_then(|path| reparse_data(&path))
        .is_some_and(|(attributes, tag)| local_entry(attributes, tag))
}

/// Read attributes and the reparse tag together, without opening file contents.
pub fn reparse_data(path: &[u16]) -> Option<(u32, u32)> {
    if path.last() != Some(&0) {
        return None;
    }
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: the terminated buffer and output live through the call. Close each successful find.
    unsafe {
        let handle = FindFirstFileW(PCWSTR(path.as_ptr()), &mut data).ok()?;
        let _ = FindClose(handle);
    }
    Some((data.dwFileAttributes, data.dwReserved0))
}
