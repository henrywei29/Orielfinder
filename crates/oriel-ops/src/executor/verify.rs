//! Optional verification on the copy worker. No content opens during planning.
use super::*;
use oriel_core::catalogue::{current, Key};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_FLAG_NO_BUFFERING, FILE_FLAG_OPEN_NO_RECALL, FILE_SHARE_DELETE, FILE_SHARE_MODE,
    FILE_SHARE_READ, FILE_SHARE_WRITE,
};

const BLOCK: usize = 1024 * 1024;
// Both the buffer address and the request size satisfy 512 B, 4 KiB and
// larger power-of-two sectors up to 64 KiB. No large stack allocations.
const ALIGN: usize = 64 * 1024;

#[derive(Default)]
pub(super) struct Buffers {
    source: Vec<u8>,
    target: Vec<u8>,
}

fn aligned(storage: &mut Vec<u8>) -> &mut [u8] {
    storage.resize(BLOCK + ALIGN, 0);
    let start = storage.as_ptr().align_offset(ALIGN);
    &mut storage[start..start + BLOCK]
}

fn resident(attributes: u32) -> bool {
    attributes
        & (FILE_ATTRIBUTE_OFFLINE.0
            | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0)
        == 0
}

fn error(path: &Path, kind: ErrorKind, key: Key, code: u32) -> OpError {
    let mut e = OpError::new(code, path, current(key));
    e.kind = kind;
    e
}

fn read_error(path: &Path, e: io::Error) -> OpError {
    error(
        path,
        ErrorKind::VerificationRead,
        Key::Op_VerifyReadFailed,
        e.raw_os_error().unwrap_or(1) as u32,
    )
}

pub(super) fn changed(path: &Path) -> OpError {
    error(path, ErrorKind::Modified, Key::Op_CopySourceChanged, 1)
}

pub(super) fn prepare(source: &Path, target: &Path) -> Result<Option<Stamp>, OpError> {
    if !native::local_disk(source)? || !native::local_disk(target.parent().unwrap_or(target))? {
        return Ok(None);
    }
    let m = fs::symlink_metadata(source).map_err(|e| read_error(source, e))?;
    if !resident(m.file_attributes()) {
        return Ok(None);
    }
    Stamp::from_metadata(&m, source).map(Some)
}

fn ensure_resident(path: &Path) -> Result<(), OpError> {
    let m = fs::symlink_metadata(path).map_err(|e| read_error(path, e))?;
    if !resident(m.file_attributes()) || !m.is_file() {
        return Err(read_error(path, io::ErrorKind::NotConnected.into()));
    }
    Ok(())
}

fn open(path: &Path, share: FILE_SHARE_MODE, direct: bool) -> io::Result<File> {
    record_open();
    let flags = FILE_FLAG_OPEN_NO_RECALL.0 | if direct { FILE_FLAG_NO_BUFFERING.0 } else { 0 };
    OpenOptions::new()
        .read(true)
        .share_mode(share.0)
        .custom_flags(flags)
        .open(path)
}

fn unsupported(e: &io::Error) -> bool {
    // INVALID_FUNCTION, NOT_SUPPORTED, INVALID_PARAMETER (sector constraints).
    matches!(e.raw_os_error(), Some(1 | 50 | 87))
}

struct Reader<'a> {
    path: &'a Path,
    file: File,
    share: FILE_SHARE_MODE,
    direct: bool,
}

impl<'a> Reader<'a> {
    fn new(path: &'a Path, share: FILE_SHARE_MODE) -> Result<Self, OpError> {
        let (file, direct) = match open(path, share, true) {
            Ok(f) => (f, true),
            Err(e) if unsupported(&e) => {
                let file = open(path, share, false).map_err(|e| read_error(path, e))?;
                (file, false)
            }
            Err(e) => return Err(read_error(path, e)),
        };
        Ok(Self {
            path,
            file,
            share,
            direct,
        })
    }

    fn block(&mut self, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        record_read();
        let mut n = match self.file.read(buf) {
            Err(e) if self.direct && unsupported(&e) => {
                self.file = open(self.path, self.share, false)?;
                self.direct = false;
                self.file.seek(SeekFrom::Start(offset))?;
                self.file.read(buf)?
            }
            result => result?,
        };
        while !self.direct && n > 0 && n < buf.len() {
            match self.file.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(more) => n += more,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        // Windows returns the unpadded tail. Confirm EOF against the open
        // handle instead of issuing another read at an unaligned offset.
        if n < BLOCK && offset + n as u64 != self.file.metadata()?.len() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(n)
    }
}

impl Buffers {
    pub(super) fn check(
        &mut self,
        source: &Path,
        target: &Path,
        stamp: &Stamp,
        flushed: bool,
        control: &Control,
        progress: impl FnMut(u64),
    ) -> Result<(), OpError> {
        if !control.checkpoint() {
            return Err(OpError::new(1235, source, ""));
        }
        ensure_resident(source)?;
        ensure_resident(target)?;
        if !flushed {
            OpenOptions::new()
                .write(true)
                .custom_flags(FILE_FLAG_OPEN_NO_RECALL.0)
                .open(target)
                .and_then(|file| file.sync_all())
                .map_err(|e| {
                    error(
                        target,
                        ErrorKind::VerificationFlush,
                        Key::Op_CopyFlushFailed,
                        e.raw_os_error().unwrap_or(1) as u32,
                    )
                })?;
        }
        let result = self.compare(source, target, control, progress);
        // A concurrent length change can also cause a short read or mismatch.
        // Check the source stamp before returning either error.
        if !control.cancelled() {
            let after = fs::symlink_metadata(source).map_err(|e| read_error(source, e))?;
            if Stamp::from_metadata(&after, source)? != *stamp {
                return Err(changed(source));
            }
        }
        result
    }

    fn compare(
        &mut self,
        source: &Path,
        target: &Path,
        control: &Control,
        mut progress: impl FnMut(u64),
    ) -> Result<(), OpError> {
        let mut original = Reader::new(
            source,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        )?;
        let mut copy = Reader::new(target, FILE_SHARE_READ)?;
        let a = aligned(&mut self.source);
        let b = aligned(&mut self.target);
        let mut offset = 0;
        loop {
            if !control.checkpoint() {
                return Err(OpError::new(1235, source, ""));
            }
            let n = original
                .block(a, offset)
                .map_err(|e| read_error(source, e))?;
            let m = copy.block(b, offset).map_err(|e| read_error(target, e))?;
            if a[..n] != b[..m] {
                return Err(error(
                    target,
                    ErrorKind::ContentMismatch,
                    Key::Op_ContentMismatch,
                    23,
                ));
            }
            offset += n as u64;
            progress(offset);
            if n < BLOCK {
                return Ok(());
            }
        }
    }
}

#[cfg(not(test))]
fn record_open() {}
#[cfg(not(test))]
fn record_read() {}

#[cfg(test)]
use tests::{record_open, record_read};
#[cfg(test)]
mod tests;
