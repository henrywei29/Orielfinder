use crate::process::Process;
use oriel_preview::office::wire::Frame;
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    time::Instant,
};
use windows::Win32::{
    Foundation::{
        ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_NOT_CONNECTED, HANDLE, WAIT_OBJECT_0,
        WAIT_TIMEOUT,
    },
    Storage::FileSystem::{ReadFile, WriteFile, FILE_FLAG_OVERLAPPED},
    System::{
        Pipes::{GetNamedPipeServerProcessId, PeekNamedPipe},
        Threading::{CreateEventW, INFINITE},
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
    },
    UI::WindowsAndMessaging::{
        DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, TranslateMessage, MSG,
        MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT,
    },
};

pub struct Pipe {
    file: File,
    event: OwnedHandle,
    parent: Process,
}

impl Pipe {
    pub fn open(path: &Path, parent: Process, parent_pid: u32) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(FILE_FLAG_OVERLAPPED.0)
            .open(path)?;
        let mut server = 0;
        // SAFETY: The pipe is live, and the PID output points to a writable local.
        unsafe { GetNamedPipeServerProcessId(HANDLE(file.as_raw_handle()), &mut server)? };
        if server != parent_pid || parent.exited(0) != Some(false) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        // SAFETY: CreateEventW transfers a fresh manual-reset event on success.
        let event =
            unsafe { OwnedHandle::from_raw_handle(CreateEventW(None, true, false, None)?.0) };
        Ok(Self {
            file,
            event,
            parent,
        })
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.file.as_raw_handle())
    }

    pub fn receive(&self, idle_deadline: impl FnMut() -> Option<Instant>) -> io::Result<Frame> {
        if self.parent.exited(0) != Some(false) {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Frame::read_from(Reader {
            pipe: self,
            idle_deadline,
        })
    }

    pub fn continuing(&self) -> bool {
        if self.parent.exited(0) != Some(false) {
            return false;
        }
        // The client sends no additional data during an active job except to quit.
        let mut available = 0;
        // SAFETY: The pipe and writable output remain valid for this nonblocking call.
        let result =
            unsafe { PeekNamedPipe(self.handle(), None, 0, None, Some(&mut available), None) };
        result.is_ok() && available == 0
    }

    fn transfer(
        &self,
        mut idle_deadline: impl FnMut() -> Option<Instant>,
        start: impl FnOnce(HANDLE, &mut OVERLAPPED) -> windows::core::Result<()>,
    ) -> io::Result<usize> {
        let event = HANDLE(self.event.as_raw_handle());
        let mut op = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };
        let mut bytes = 0;
        let pipe = self.handle();
        if let Err(error) = start(pipe, &mut op) {
            if error.code() != ERROR_IO_PENDING.to_hresult() {
                return Err(pipe_error(error));
            }
            if let Err(error) = self.wait(event, &mut idle_deadline) {
                // SAFETY: Cancel only this operation and drain completion before the
                // borrowed buffer and OVERLAPPED go out of scope.
                unsafe {
                    let _ = CancelIoEx(pipe, Some(&op));
                    let _ = GetOverlappedResult(pipe, &op, &mut bytes, true);
                }
                return Err(error);
            }
        }
        // SAFETY: The operation completed synchronously or signaled its manual-reset event.
        unsafe { GetOverlappedResult(pipe, &op, &mut bytes, false) }.map_err(pipe_error)?;
        Ok(bytes as usize)
    }

    fn wait(
        &self,
        event: HANDLE,
        idle_deadline: &mut impl FnMut() -> Option<Instant>,
    ) -> io::Result<()> {
        let handles = [self.parent.handle(), event];
        loop {
            let timeout = idle_deadline().map_or(INFINITE, |deadline| {
                let ns = deadline
                    .saturating_duration_since(Instant::now())
                    .as_nanos();
                ns.div_ceil(1_000_000).min(u128::from(INFINITE - 1)) as u32
            });
            // SAFETY: Both handles remain owned through the wait. Only this STA pumps messages.
            let wake = unsafe {
                MsgWaitForMultipleObjectsEx(
                    Some(&handles),
                    timeout,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                )
            };
            match wake {
                WAIT_OBJECT_0 => return Err(io::ErrorKind::BrokenPipe.into()),
                _ if wake.0 == WAIT_OBJECT_0.0 + 1 => return Ok(()),
                _ if wake.0 == WAIT_OBJECT_0.0 + 2 => pump(),
                WAIT_TIMEOUT => {}
                _ => return Err(io::Error::last_os_error()),
            }
        }
    }
}

struct Reader<'a, F> {
    pipe: &'a Pipe,
    idle_deadline: F,
}

impl<F: FnMut() -> Option<Instant>> Read for Reader<'_, F> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.pipe.transfer(&mut self.idle_deadline, |pipe, op| {
            // SAFETY: transfer keeps the operation and buffer live until completion.
            unsafe { ReadFile(pipe, Some(bytes), None, Some(op)) }
        })
    }
}

impl Write for &Pipe {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.transfer(
            || None,
            |pipe, op| {
                // SAFETY: transfer keeps the operation and buffer live until completion.
                unsafe { WriteFile(pipe, Some(bytes), None, Some(op)) }
            },
        )
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn pipe_error(error: windows::core::Error) -> io::Error {
    match error.code() {
        code if code == ERROR_BROKEN_PIPE.to_hresult()
            || code == ERROR_PIPE_NOT_CONNECTED.to_hresult() =>
        {
            io::Error::new(io::ErrorKind::BrokenPipe, error)
        }
        _ => io::Error::other(error),
    }
}

pub fn pump() {
    let mut message = MSG::default();
    // SAFETY: Only this STA owns the message loop and the initialized MSG.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}
