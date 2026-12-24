use crate::thumbs::pipe::OwnedHandle;
use std::{
    io::{self, Read},
    ptr,
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HANDLE, INVALID_HANDLE_VALUE},
        System::Memory::{
            CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_READ, FILE_MAP_WRITE,
            MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
        },
    },
};

pub(super) fn owned(raw: HANDLE) -> OwnedHandle {
    // SAFETY: callers pass only fresh successful Win32 ownership transfers.
    unsafe { OwnedHandle::new(raw) }.expect("fresh kernel handle")
}

pub(super) struct Section {
    handle: OwnedHandle,
    len: u32,
}

impl Section {
    pub(super) fn new(len: u32) -> io::Result<Self> {
        // SAFETY: unnamed pagefile-backed section, without inheritable security attributes.
        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                len,
                PCWSTR::null(),
            )?
        };
        Ok(Self {
            handle: owned(handle),
            len,
        })
    }

    pub(super) fn from_bytes(bytes: &[u8]) -> io::Result<Self> {
        Self::from_reader(bytes, bytes.len() as u32)
    }

    pub(super) fn from_reader(mut reader: impl Read, len: u32) -> io::Result<Self> {
        let section = Self::new(len)?;
        let view = section.map(true)?;
        // SAFETY: the unpublished section is exclusively writable for exactly len bytes.
        let output = unsafe { std::slice::from_raw_parts_mut(view.address(), view.len) };
        reader.read_exact(output)?;
        Ok(section)
    }

    pub(super) fn raw(&self) -> HANDLE {
        self.handle.raw()
    }
    pub(super) fn len(&self) -> u32 {
        self.len
    }

    pub(super) fn map(&self, write: bool) -> io::Result<View> {
        let access = if write { FILE_MAP_WRITE } else { FILE_MAP_READ };
        // SAFETY: the section is alive and the full requested range was allocated by new.
        let address = unsafe { MapViewOfFile(self.raw(), access, 0, 0, self.len as usize) };
        if address.Value.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(View {
            address,
            len: self.len as usize,
        })
    }
}

pub(super) struct View {
    address: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
}

impl View {
    fn address(&self) -> *mut u8 {
        self.address.Value.cast()
    }

    // Only the serialized IO worker uses this, after receiving a validated render reply.
    pub(super) fn copy(&self, range: std::ops::Range<usize>) -> Option<Vec<u8>> {
        let len = range.len();
        if range.start > range.end || range.end > self.len {
            return None;
        }
        let mut copy = vec![0; len];
        // SAFETY: bounds are checked above. Use a raw copy so Rust references never alias
        // the host's mapping. All byte values are valid, and no metadata comes from the view.
        unsafe {
            ptr::copy_nonoverlapping(self.address().add(range.start), copy.as_mut_ptr(), len)
        };
        Some(copy)
    }
}

impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: this view owns a successful mapping.
        let _ = unsafe { UnmapViewOfFile(self.address) };
    }
}
