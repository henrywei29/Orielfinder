//! Overlapped NamedPipe I/O shared by the main process and `oriel-thumbhost`.
//!
//! Both ends open the pipe with `FILE_FLAG_OVERLAPPED`: synchronous I/O on one handle is
//! serialized by the I/O manager, so a blocked reader thread would block every writer.
//! Every operation waits for its own completion (after `CancelIoEx` on timeout) before the
//! buffer and `OVERLAPPED` go out of scope.
use std::io;
use std::time::Duration;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_NOT_CONNECTED, HANDLE,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

/// An owned kernel handle closed on drop.
#[derive(Debug)]
pub struct OwnedHandle(HANDLE);

// SAFETY: a kernel handle value may be used and closed from any thread; this type owns it.
unsafe impl Send for OwnedHandle {}
// SAFETY: all operations through `&OwnedHandle` are thread-safe Win32 calls on the value.
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    /// # Safety
    /// `handle` must be a valid handle owned by the caller and not closed elsewhere.
    pub unsafe fn new(handle: HANDLE) -> Option<Self> {
        (!handle.is_invalid() && !handle.0.is_null()).then_some(Self(handle))
    }
    pub fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned and closed exactly once here.
        let _ = unsafe { CloseHandle(self.0) }; // Nothing to recover while releasing.
    }
}

fn event() -> io::Result<OwnedHandle> {
    // SAFETY: anonymous manual-reset event; ownership moves into OwnedHandle.
    let handle = unsafe { CreateEventW(None, true, false, None)? };
    // SAFETY: freshly created, owned handle.
    unsafe { OwnedHandle::new(handle) }.ok_or_else(io::Error::last_os_error)
}

/// A connected pipe end opened with `FILE_FLAG_OVERLAPPED`.
#[derive(Debug)]
pub struct Pipe {
    handle: OwnedHandle,
}

enum Op<'a> {
    Read(&'a mut [u8]),
    Write(&'a [u8]),
}

impl Pipe {
    pub fn new(handle: OwnedHandle) -> Self {
        Self { handle }
    }
    pub fn raw(&self) -> HANDLE {
        self.handle.raw()
    }

    fn run(&self, op: Op<'_>, timeout: Option<Duration>) -> io::Result<usize> {
        let event = event()?;
        let mut overlapped = OVERLAPPED {
            hEvent: event.raw(),
            ..Default::default()
        };
        let pointer: *mut OVERLAPPED = &mut overlapped;
        // SAFETY: the buffer and `overlapped` stay alive and unmoved until the operation has
        // completed: every path below either sees synchronous completion or waits for it.
        let started = unsafe {
            match op {
                Op::Read(buffer) => ReadFile(self.raw(), Some(buffer), None, Some(pointer)),
                Op::Write(buffer) => WriteFile(self.raw(), Some(buffer), None, Some(pointer)),
            }
        };
        if let Err(error) = started {
            if error.code() != ERROR_IO_PENDING.to_hresult() {
                return Err(map(error));
            }
            let millis = timeout.map_or(INFINITE, |t| {
                t.as_millis().min(u128::from(INFINITE - 1)) as u32
            });
            // SAFETY: owned event handle.
            let wait = unsafe { WaitForSingleObject(event.raw(), millis) };
            if wait == WAIT_TIMEOUT {
                // SAFETY: cancels only this operation; completion is awaited below.
                let _ = unsafe { CancelIoEx(self.raw(), Some(pointer)) }; // May already be done.
            } else if wait != WAIT_OBJECT_0 {
                // SAFETY: as above.
                let _ = unsafe { CancelIoEx(self.raw(), Some(pointer)) }; // Best effort.
            }
        }
        let mut transferred = 0u32;
        // SAFETY: waits (bWait = TRUE) until the kernel no longer references the buffer.
        unsafe { GetOverlappedResult(self.raw(), pointer, &mut transferred, true) }.map_err(map)?;
        Ok(transferred as usize)
    }

    /// Blocks until data arrives; `Ok(0)` means the other end closed the pipe.
    pub fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.run(Op::Read(buffer), None) {
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(0),
            other => other,
        }
    }

    /// Writes all bytes or fails; a write that does not finish within `timeout` is cancelled.
    pub fn write_all(&self, mut data: &[u8], timeout: Duration) -> io::Result<()> {
        while !data.is_empty() {
            let n = self.run(Op::Write(data), Some(timeout))?;
            if n == 0 {
                return Err(io::Error::from(io::ErrorKind::TimedOut));
            }
            data = &data[n..];
        }
        Ok(())
    }

    /// Cancels pending I/O issued by any thread (unblocks a reader on shutdown).
    pub fn cancel(&self) {
        // SAFETY: valid owned handle; cancelling with no pending I/O is harmless.
        let _ = unsafe { CancelIoEx(self.raw(), None) }; // Nothing pending is not an error here.
    }
}

fn map(error: windows::core::Error) -> io::Error {
    let code = error.code();
    if code == ERROR_BROKEN_PIPE.to_hresult() || code == ERROR_PIPE_NOT_CONNECTED.to_hresult() {
        io::Error::new(io::ErrorKind::BrokenPipe, error)
    } else {
        io::Error::other(error)
    }
}
