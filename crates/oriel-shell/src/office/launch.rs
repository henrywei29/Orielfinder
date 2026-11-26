use crate::{pdf::launch::current_user_pipe, thumbs::pipe::OwnedHandle};
use oriel_preview::office::wire::{self, Frame, Message};
use std::{
    io,
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command},
    time::{Duration, Instant},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{ERROR_ACCESS_DENIED, ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING},
        Storage::FileSystem::{ReadFile, WriteFile, PIPE_ACCESS_DUPLEX},
        System::{
            Com::CoCreateGuid,
            Pipes::{
                ConnectNamedPipe, GetNamedPipeClientProcessId, PeekNamedPipe,
                SetNamedPipeHandleState, PIPE_NOWAIT, PIPE_WAIT,
            },
            Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW},
        },
    },
};

pub(crate) const STARTUP: Duration = Duration::from_secs(5);

pub struct Connection {
    pipe: OwnedHandle,
    child: Child,
}

impl Connection {
    pub fn spawn(exe: &Path, root: &Path, exiting: impl Fn() -> bool) -> io::Result<Self> {
        // SAFETY: CoCreateGuid needs no COM initialization and returns an initialized GUID.
        let nonce = unsafe { CoCreateGuid()? }.to_u128();
        let pid = std::process::id();
        let name = format!(r"\\.\pipe\oriel-officehost-{pid}-{nonce:032x}");
        let wide = name.encode_utf16().chain([0]).collect::<Vec<_>>();
        let pipe = current_user_pipe(
            PCWSTR(wide.as_ptr()),
            PIPE_ACCESS_DUPLEX,
            PIPE_NOWAIT,
            (wire::HEADER + wire::MAX_BODY) as u32 + 4096,
        )?;
        let mut command = Command::new(exe);
        command.arg(name).arg(pid.to_string()).arg(root);
        let mut child = command
            .creation_flags((CREATE_BREAKAWAY_FROM_JOB | CREATE_NO_WINDOW).0)
            .spawn()
            .or_else(|error| {
                if error.raw_os_error() == Some(ERROR_ACCESS_DENIED.0 as i32) {
                    command.creation_flags(CREATE_NO_WINDOW.0).spawn()
                } else {
                    Err(error)
                }
            })?;
        let start = Instant::now();
        loop {
            if exiting() || start.elapsed() >= STARTUP || child.try_wait()?.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "Office host did not connect",
                ));
            }
            // SAFETY: The listening server is nonblocking and its handle is retained.
            match unsafe { ConnectNamedPipe(pipe.raw(), None) } {
                Ok(()) => break,
                Err(error) if error.code() == ERROR_PIPE_CONNECTED.to_hresult() => break,
                Err(error) if error.code() == ERROR_PIPE_LISTENING.to_hresult() => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => return Err(error.into()),
            }
        }
        let mut actual = 0;
        // SAFETY: The connected server and both local data slots remain live.
        unsafe {
            GetNamedPipeClientProcessId(pipe.raw(), &mut actual)?;
            if actual != child.id() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "unexpected Office pipe client",
                ));
            }
            SetNamedPipeHandleState(pipe.raw(), Some(&PIPE_WAIT), None, None)?;
        }
        Ok(Self { pipe, child })
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn send(&self, job: u64, message: Message) -> io::Result<()> {
        let mut bytes = Vec::new();
        Frame { job, message }.write_to(&mut bytes)?;
        let mut count = 0;
        // SAFETY: Synchronous transfer with a retained pipe and live frame buffer.
        unsafe { WriteFile(self.pipe.raw(), Some(&bytes), Some(&mut count), None)? };
        if count as usize != bytes.len() {
            return Err(io::Error::from(io::ErrorKind::WriteZero));
        }
        Ok(())
    }

    pub fn receive(&self) -> io::Result<Option<Frame>> {
        let mut header = [0; wire::HEADER];
        let (mut peeked, mut available) = (0, 0);
        // SAFETY: The pipe and writable outputs remain live through PeekNamedPipe.
        unsafe {
            PeekNamedPipe(
                self.pipe.raw(),
                Some(header.as_mut_ptr().cast()),
                header.len() as u32,
                Some(&mut peeked),
                Some(&mut available),
                None,
            )?;
        }
        if peeked as usize != header.len() {
            return Ok(None);
        }
        let size = wire::frame_size(&header)?;
        if (available as usize) < size {
            return Ok(None);
        }
        let mut bytes = vec![0; size];
        let mut read = 0;
        // SAFETY: The worker is the sole reader and PeekNamedPipe confirmed the frame is buffered.
        unsafe { ReadFile(self.pipe.raw(), Some(&mut bytes), Some(&mut read), None)? };
        if read as usize != size {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        }
        Frame::read_from(bytes.as_slice()).map(Some)
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.send(0, Message::Quit);
        // Closing this pipe also signals the host. Let its STA finish any COM call.
    }
}
