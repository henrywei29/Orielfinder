use super::{Error, Mark, Resume};
use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    mem::size_of,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::*,
    System::{Ioctl::FSCTL_SET_SPARSE, SystemServices::FILE_NAMED_STREAMS, IO::DeviceIoControl},
};

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match error.raw_os_error() {
            Some(39 | 112) => Self::DiskFull,
            Some(5 | 32 | 33) => Self::PermissionDenied,
            _ if error.kind() == io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            _ => Self::Io(error.kind()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct FileId(pub u32, pub u32, pub u32);

pub(super) fn identity(file: &File) -> Result<FileId, Error> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the borrowed handle remains open and info has the expected size.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|_| io::Error::last_os_error())?;
    Ok(FileId(
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

pub(super) fn open(path: &Path, resume: Option<&Resume>) -> Result<File, Error> {
    open_part(path, resume, false)
}

pub(super) fn open_part(path: &Path, resume: Option<&Resume>, hidden: bool) -> Result<File, Error> {
    // Pin the leaf against writers and replacement, including during publication.
    let file = OpenOptions::new()
        .write(true)
        .access_mode((FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE).0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .attributes(if hidden {
            FILE_ATTRIBUTE_HIDDEN.0
        } else {
            FILE_ATTRIBUTE_NORMAL.0
        })
        .create_new(resume.is_none())
        .open(path)
        .map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => Error::TemporaryExists,
            io::ErrorKind::NotFound if resume.is_some() => Error::TemporaryChanged,
            _ => Error::from(e),
        })?;
    if let Some(info) = resume {
        let meta = file.metadata()?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            || meta.len() != info.length
            || Some(identity(&file)?) != info.id
        {
            return Err(Error::TemporaryChanged);
        }
    }
    Ok(file)
}

pub(super) fn set_sparse(file: &File, enabled: bool) -> bool {
    let flag = u8::from(enabled);
    let mut returned = 0;
    // SAFETY: FILE_SET_SPARSE_BUFFER is a single BOOLEAN. The synchronous call
    // borrows the open file, input byte and returned count until it returns.
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            FSCTL_SET_SPARSE,
            Some(std::ptr::from_ref(&flag).cast()),
            1,
            None,
            0,
            Some(&mut returned),
            None,
        )
        .is_ok()
    }
}

pub(super) fn checkpoint(file: &File, info: &mut Resume) -> Result<(), Error> {
    file.sync_all()?;
    info.id = Some(identity(file)?);
    info.length = file.metadata()?.len();
    Ok(())
}

pub(super) fn publish(file: &File, part: &Path, dest: &Path, info: &Resume) -> Result<Mark, Error> {
    let mark = prepare(file, part, info, false)?;
    rename(file, dest)?;
    Ok(mark)
}

pub(super) fn prepare(
    file: &File,
    part: &Path,
    info: &Resume,
    queued: bool,
) -> Result<Mark, Error> {
    let metadata = file.metadata()?;
    let length = metadata.len();
    let expected = info.total.unwrap_or(length);
    if length != expected || !info.covers(expected) {
        return Err(Error::Incomplete);
    }
    file.sync_all()?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE.0 != 0 {
        set_sparse(file, false);
    }
    write_source_mark(file, part, info, queued)
}

pub(super) fn write_source_mark(
    file: &File,
    path: &Path,
    info: &Resume,
    queued: bool,
) -> Result<Mark, Error> {
    let address = info.resource.as_ref().ok_or(Error::Incomplete)?;
    let origin = format!("{}://{}", address.scheme(), address.host);
    mark_source(file, path, &origin, queued)
}

fn mark_source(file: &File, part: &Path, origin: &str, queued: bool) -> Result<Mark, Error> {
    let mut flags = 0;
    // SAFETY: flags is writable, no name buffers are requested.
    unsafe {
        GetVolumeInformationByHandleW(
            HANDLE(file.as_raw_handle()),
            None,
            None,
            None,
            Some(&mut flags),
            None,
        )
    }
    .map_err(|_| io::Error::last_os_error())?;
    if flags & FILE_NAMED_STREAMS == 0 {
        return Ok(Mark::Unsupported);
    }
    let mut stream = part.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let mut zone = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(stream)?;
    if identity(&zone)? != identity(file)? {
        return Err(Error::TemporaryChanged);
    }
    zone.set_len(0)?;
    write!(zone, "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl={origin}/\r\n")?;
    if queued {
        zone.write_all(b"OrielDownload=1\r\n")?;
    }
    zone.sync_all()?;
    Ok(Mark::Written)
}

pub(super) fn hidden(file: &File, hide: bool) -> Result<(), Error> {
    let mut attrs = file.metadata()?.file_attributes();
    if hide {
        attrs |= FILE_ATTRIBUTE_HIDDEN.0;
    } else {
        attrs &= !FILE_ATTRIBUTE_HIDDEN.0;
    }
    let basic = FILE_BASIC_INFO {
        FileAttributes: if attrs == 0 {
            FILE_ATTRIBUTE_NORMAL.0
        } else {
            attrs
        },
        ..Default::default()
    };
    // SAFETY: change only attributes through the pinned handle, never a replacement path.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileBasicInfo,
            std::ptr::from_ref(&basic).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    }
    .map_err(|_| io::Error::last_os_error())?;
    Ok(())
}

pub(super) fn rename(file: &File, dest: &Path) -> Result<(), Error> {
    let name: Vec<_> = dest.as_os_str().encode_wide().collect();
    if !dest.is_absolute() || name.len() > 32767 || name.contains(&0) {
        return Err(Error::Io(io::ErrorKind::InvalidInput));
    }
    let bytes = size_of::<FILE_RENAME_INFO>() + name.len() * 2;
    let mut storage = vec![0u64; bytes.div_ceil(8)];
    let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: aligned zeroed header leaves ReplaceIfExists false. Trailing storage
    // fits the entire UTF-16 name. The checked handle stays live through rename.
    let result = unsafe {
        (*info).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast(),
            name.len(),
        );
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileRenameInfo,
            info.cast(),
            bytes as u32,
        )
    };
    result.map_err(|e| match e.code().0 as u32 & 0xffff {
        80 | 183 => Error::NameTaken,
        code => io::Error::from_raw_os_error(code as i32).into(),
    })
}
