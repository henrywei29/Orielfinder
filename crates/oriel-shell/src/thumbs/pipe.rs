//! Overlapped NamedPipe I/O shared by the main process and `oriel-thumbhost`.
//!
//! Both ends open the pipe with `FILE_FLAG_OVERLAPPED`: synchronous I/O on one handle is
//! serialized by the I/O manager, so a blocked reader thread would block every writer.
//! Every operation waits for its own completion (after `CancelIoEx` on timeout) before the
//! buffer and `OVERLAPPED` go out of scope.
use std::io;
use std::time::Duration;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED,
    HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{FlushFileBuffers, ReadFile, WriteFile};
use windows::Win32::System::Threading::{
    CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
};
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

/// Ends a wait in another thread. Once set, it stays set.
#[derive(Debug)]
pub struct StopSignal(OwnedHandle);

impl StopSignal {
    pub fn new() -> io::Result<Self> {
        event().map(Self)
    }
    pub fn set(&self) {
        // SAFETY: owned event handle.
        let _ = unsafe { SetEvent(self.0.raw()) }; // Cannot fail for a live event.
    }
    fn is_set(&self) -> bool {
        // SAFETY: owned event handle; no time to wait means only a look at its state.
        (unsafe { WaitForSingleObject(self.0.raw(), 0) }) == WAIT_OBJECT_0
    }
}

/// Why [`Pipe::wait_until_peer_is_gone`] has returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerWait {
    Gone,
    Stopped,
}

/// False if the time is over, `stop` was set or the wait itself has failed.
fn finishes(operation: &OwnedHandle, timeout: Option<Duration>, stop: Option<&StopSignal>) -> bool {
    let millis = timeout.map_or(INFINITE, |t| {
        t.as_millis().min(u128::from(INFINITE - 1)) as u32
    });
    let mut events = vec![operation.raw()];
    events.extend(stop.map(|stop| stop.0.raw()));
    // SAFETY: the owners of the events are borrowed until the wait is over.
    (unsafe { WaitForMultipleObjects(&events, false, millis) }) == WAIT_OBJECT_0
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

    fn run(
        &self,
        op: Op<'_>,
        timeout: Option<Duration>,
        stop: Option<&StopSignal>,
    ) -> io::Result<usize> {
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
            if !finishes(&event, timeout, stop) {
                // SAFETY: cancels only this operation; completion is awaited below.
                let _ = unsafe { CancelIoEx(self.raw(), Some(pointer)) }; // May already be done.
            }
        }
        let mut transferred = 0u32;
        // SAFETY: waits (bWait = TRUE) until the kernel no longer references the buffer.
        unsafe { GetOverlappedResult(self.raw(), pointer, &mut transferred, true) }.map_err(map)?;
        Ok(transferred as usize)
    }

    /// Blocks until data arrives; `Ok(0)` means the other end closed the pipe.
    pub fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.run(Op::Read(buffer), None, None) {
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(0),
            other => other,
        }
    }

    /// Waits until the other end is closed. Only for a time in which the other end has nothing
    /// to say: if it does send something, that counts as gone as well.
    pub fn wait_until_peer_is_gone(&self, stop: &StopSignal) -> io::Result<PeerWait> {
        let mut unexpected = [0];
        let read = self.run(Op::Read(&mut unexpected), None, Some(stop));
        // Both can happen at the same time. Whoever has set `stop` is not interested any more.
        if stop.is_set() {
            return Ok(PeerWait::Stopped);
        }
        match read {
            Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(e),
            _ => Ok(PeerWait::Gone),
        }
    }

    /// Writes all bytes or fails; a write that does not finish within `timeout` is cancelled.
    pub fn write_all(&self, mut data: &[u8], timeout: Option<Duration>) -> io::Result<()> {
        while !data.is_empty() {
            let n = self.run(Op::Write(data), timeout, None)?;
            if n == 0 {
                return Err(io::Error::from(io::ErrorKind::TimedOut));
            }
            data = &data[n..];
        }
        Ok(())
    }

    /// Waits until the other end has read everything that was written.
    pub fn flush(&self) -> io::Result<()> {
        // SAFETY: valid owned handle.
        unsafe { FlushFileBuffers(self.raw()) }.map_err(map)
    }

    /// Cancels pending I/O issued by any thread (unblocks a reader on shutdown).
    pub fn cancel(&self) {
        // SAFETY: valid owned handle; cancelling with no pending I/O is harmless.
        let _ = unsafe { CancelIoEx(self.raw(), None) }; // Nothing pending is not an error here.
    }
}

fn map(error: windows::core::Error) -> io::Error {
    // Windows reports a closed pipe in three ways: when reading, before anybody has connected,
    // and when writing.
    let closed = [ERROR_BROKEN_PIPE, ERROR_PIPE_NOT_CONNECTED, ERROR_NO_DATA];
    if closed.iter().any(|code| code.to_hresult() == error.code()) {
        io::Error::new(io::ErrorKind::BrokenPipe, error)
    } else {
        io::Error::other(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{
            atomic::{AtomicUsize, Ordering},
            mpsc, Arc,
        },
        thread,
    };
    use windows::{
        core::HSTRING,
        Win32::{
            Foundation::{GENERIC_READ, GENERIC_WRITE},
            Storage::FileSystem::{
                CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING,
                PIPE_ACCESS_DUPLEX,
            },
            System::Pipes::{CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS},
        },
    };

    const DEADLINE: Duration = Duration::from_secs(20);

    fn connected_pair() -> (Pipe, Pipe) {
        static NUMBER: AtomicUsize = AtomicUsize::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let name = format!(r"\\.\pipe\oriel-test-pipe-{}-{number}", std::process::id());
        let name = HSTRING::from(name);
        // SAFETY: both new handles get their only owners here.
        unsafe {
            let server = CreateNamedPipeW(
                &name,
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_REJECT_REMOTE_CLIENTS,
                1,
                512,
                512,
                0,
                None,
            );
            let client = CreateFileW(
                &name,
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            );
            let owned = |handle| Pipe::new(OwnedHandle::new(handle).unwrap());
            (owned(server), owned(client.unwrap()))
        }
    }

    /// Waits in another thread, so that a wait without an end fails the test.
    fn start_waiting(pipe: &Arc<Pipe>, stop: &Arc<StopSignal>) -> mpsc::Receiver<PeerWait> {
        let (pipe, stop) = (pipe.clone(), stop.clone());
        let (sender, result) = mpsc::channel();
        thread::spawn(move || sender.send(pipe.wait_until_peer_is_gone(&stop).unwrap()));
        result
    }

    fn still_waits(result: &mpsc::Receiver<PeerWait>) -> bool {
        result.recv_timeout(Duration::from_millis(50)) == Err(mpsc::RecvTimeoutError::Timeout)
    }

    #[test]
    fn a_wait_ends_when_the_other_end_is_closed() {
        let (server, client) = connected_pair();
        let (client, stop) = (Arc::new(client), Arc::new(StopSignal::new().unwrap()));
        let result = start_waiting(&client, &stop);
        assert!(still_waits(&result));
        drop(server);
        assert_eq!(result.recv_timeout(DEADLINE), Ok(PeerWait::Gone));
        // It was closed before this one starts.
        let result = start_waiting(&client, &stop);
        assert_eq!(result.recv_timeout(DEADLINE), Ok(PeerWait::Gone));
    }

    #[test]
    fn a_stopped_wait_leaves_the_pipe_usable() {
        let (server, client) = connected_pair();
        let (client, stop) = (Arc::new(client), Arc::new(StopSignal::new().unwrap()));
        let result = start_waiting(&client, &stop);
        assert!(still_waits(&result));
        client.write_all(b"while waiting", Some(DEADLINE)).unwrap();
        stop.set();
        assert_eq!(result.recv_timeout(DEADLINE), Ok(PeerWait::Stopped));
        client.write_all(b", and after", None).unwrap();

        let mut received = [0; 24];
        let mut length = 0;
        while length < received.len() {
            length += server.read(&mut received[length..]).unwrap();
        }
        assert_eq!(&received, b"while waiting, and after");
    }

    #[test]
    fn a_stopped_wait_does_not_report_a_closed_pipe() {
        let (server, client) = connected_pair();
        let (client, stop) = (Arc::new(client), Arc::new(StopSignal::new().unwrap()));
        stop.set();
        drop(server);
        let result = start_waiting(&client, &stop);
        assert_eq!(result.recv_timeout(DEADLINE), Ok(PeerWait::Stopped));
    }

    #[test]
    fn writing_to_a_closed_pipe_is_recognized() {
        let (server, client) = connected_pair();
        drop(server);
        let error = client.write_all(b"text", Some(DEADLINE)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    }
}
