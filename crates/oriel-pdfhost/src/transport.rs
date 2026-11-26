use std::{
    fs::File,
    io,
    ops::Range,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    rc::Rc,
};
use windows::{
    core::{w, Result},
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        Security::{
            GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel,
            TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
        },
        System::{
            Diagnostics::Debug::{SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX},
            LibraryLoader::{
                SetDefaultDllDirectories, SetDllDirectoryW, LOAD_LIBRARY_SEARCH_APPLICATION_DIR,
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            },
            Memory::{
                MapViewOfFile, UnmapViewOfFile, FILE_MAP_READ, FILE_MAP_WRITE,
                MEMORY_MAPPED_VIEW_ADDRESS,
            },
            Threading::{
                GetCurrentProcess, OpenProcessToken, TerminateProcess, WaitForMultipleObjects,
                INFINITE,
            },
        },
    },
};

/// # Safety
/// The parent must have transferred a valid owned Win32 handle, exactly once.
pub unsafe fn take_handle(value: u64) -> OwnedHandle {
    // SAFETY: ownership is the caller's contract.
    unsafe { OwnedHandle::from_raw_handle(value as usize as *mut _) }
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

pub fn start() -> std::result::Result<(File, bool), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let allow_test = match args.as_slice() {
        [_, _, _] => false,
        [_, _, _, flag] if flag == "--allow-test-commands" => true,
        _ => return Err("invalid PDF host arguments".into()),
    };
    let mut handles = [0; 3];
    for (arg, value) in args.iter().zip(handles.iter_mut()) {
        *value = arg
            .to_str()
            .ok_or("invalid inherited handle")?
            .parse::<u64>()?;
        if !(1..=i32::MAX as u64).contains(value) {
            return Err("invalid inherited handle".into());
        }
    }
    let [pipe, quit, parent] = handles;
    if pipe == quit || pipe == parent || quit == parent {
        return Err("duplicate inherited handle".into());
    }
    // SAFETY: the internal launch allowlist transfers these three distinct handles.
    let (pipe, quit, parent) =
        unsafe { (take_handle(pipe), take_handle(quit), take_handle(parent)) };
    // SAFETY: only this executable's DLL policy and error mode are changed, before loading PDFium.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        SetDefaultDllDirectories(
            LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_APPLICATION_DIR,
        )?;
        SetDllDirectoryW(w!(""))?;
    }
    // The watchdog makes even a stuck native call abandonable. It never calls PDFium.
    std::thread::Builder::new()
        .name("pdfhost-parent-watch".into())
        .spawn(move || {
            // SAFETY: both handles transfer to this thread and outlive the wait.
            unsafe {
                let wait = WaitForMultipleObjects(&[raw(&quit), raw(&parent)], false, INFINITE);
                let _ = TerminateProcess(
                    GetCurrentProcess(),
                    u32::from(wait != WAIT_OBJECT_0 && wait.0 != WAIT_OBJECT_0.0 + 1),
                );
            }
        })?;
    Ok((File::from(pipe), allow_test))
}

pub fn integrity_rid() -> Result<u32> {
    // SAFETY: thread-local handles and an aligned buffer hold the token label and SID.
    unsafe {
        let mut handle = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut handle)?;
        let token = take_handle(handle.0 as usize as u64);
        let mut size = 0;
        let _ = GetTokenInformation(raw(&token), TokenIntegrityLevel, None, 0, &mut size);
        let mut data = vec![0_usize; (size as usize).div_ceil(size_of::<usize>())];
        GetTokenInformation(
            raw(&token),
            TokenIntegrityLevel,
            Some(data.as_mut_ptr().cast()),
            size,
            &mut size,
        )?;
        let sid = (*data.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let last = u32::from(*GetSidSubAuthorityCount(sid)) - 1;
        Ok(*GetSidSubAuthority(sid, last))
    }
}

pub struct Mapping {
    address: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
    writable: bool,
}

impl Mapping {
    pub fn new(handle: &OwnedHandle, len: usize, writable: bool) -> io::Result<Self> {
        let access = if writable {
            FILE_MAP_WRITE
        } else {
            FILE_MAP_READ
        };
        // SAFETY: Win32 validates the received section handle, access and mapping length.
        let address = unsafe { MapViewOfFile(raw(handle), access, 0, 0, len) };
        if address.Value.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            address,
            len,
            writable,
        })
    }

    /// The whole mapping (input sections are written by the parent before transfer).
    pub fn input(&self) -> &[u8] {
        // SAFETY: the view is mapped for exactly len bytes and outlives the borrow;
        // the parent finished writing before it transferred the handle.
        unsafe { std::slice::from_raw_parts(self.address.Value.cast::<u8>(), self.len) }
    }

    pub fn output(&mut self, range: Range<usize>) -> Option<&mut [u8]> {
        if !self.writable || range.start > range.end || range.end > self.len {
            return None;
        }
        // SAFETY: checked writable mapping and range; the parent waits for Rendered
        // before reading this slot, and the host has sole access during rendering.
        Some(unsafe {
            std::slice::from_raw_parts_mut(
                self.address.Value.cast::<u8>().add(range.start),
                range.len(),
            )
        })
    }
}

/// Immutable view shared by the Rust document reader and PDFium's Unicode map.
#[derive(Clone)]
pub struct PdfBytes(Rc<Mapping>);

impl PdfBytes {
    pub fn new(handle: &OwnedHandle, len: usize) -> io::Result<Self> {
        Mapping::new(handle, len, false).map(|mapping| Self(Rc::new(mapping)))
    }
}

impl AsRef<[u8]> for PdfBytes {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: only a read-only input section can create a PdfBytes. The parent
        // completes its writes before transferring the handle and never mutates it.
        // The Rc retains the mapping for the full lifetime of the returned slice.
        unsafe { std::slice::from_raw_parts(self.0.address.Value.cast(), self.0.len) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: this object owns a successful mapping.
        let _ = unsafe { UnmapViewOfFile(self.address) };
    }
}
