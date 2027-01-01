//! Per-user, medium-integrity local byte pipe shared by BrowserHost and OrielFolder.
//! Frames carry a u32-LE byte count followed by UTF-8 JSON; buffers zeroize on drop.
use oriel_core::identity::{instance_scope, scoped, Identity, CURRENT};
use std::{
    ffi::OsString,
    fmt, io,
    mem::size_of,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::{
            CloseHandle, LocalFree, ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND,
            ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PATH_NOT_FOUND, ERROR_PIPE_BUSY,
            ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, ERROR_SEM_TIMEOUT, ERROR_TIMEOUT,
            FALSE, HANDLE, HLOCAL, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SDDL_REVISION_1,
            },
            GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
            TOKEN_USER,
        },
        Storage::FileSystem::{
            CreateFileW, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED,
            FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING,
            PIPE_ACCESS_DUPLEX, SECURITY_ANONYMOUS, SECURITY_SQOS_PRESENT,
        },
        System::{
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe,
                GetNamedPipeClientProcessId, GetNamedPipeServerProcessId, WaitNamedPipeW,
                PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
                PIPE_UNLIMITED_INSTANCES,
            },
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                CreateEventW, GetCurrentProcess, OpenProcess, OpenProcessToken,
                QueryFullProcessImageNameW, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
                INFINITE, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            },
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        },
    },
};
pub use zeroize::Zeroizing;

/// Room for the base64 encoding of a 2 MiB form, plus cookies and JSON.
pub const MAX_FRAME: usize = 4 * 1024 * 1024;
pub const MAX_CONNECTIONS: usize = 16;

const SERVER_READ_TIMEOUT: Duration = Duration::from_secs(2);
const SERVER_WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const SERVER_EOF_TIMEOUT: Duration = Duration::from_millis(250);
const SERVER_SHUTDOWN_DRAIN: Duration = Duration::from_millis(80);
const INSTANCE_RETRY_MS: u32 = 25;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Error {
    NotFound,
    Busy,
    AccessDenied,
    PeerMismatch,
    TimedOut,
    InvalidFrame,
    Disconnected,
    Stopped,
    Io(io::ErrorKind),
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::NotFound => "NotFound",
            Self::Busy => "Busy",
            Self::AccessDenied => "AccessDenied",
            Self::PeerMismatch => "PeerMismatch",
            Self::TimedOut => "TimedOut",
            Self::InvalidFrame => "InvalidFrame",
            Self::Disconnected => "Disconnected",
            Self::Stopped => "Stopped",
            Self::Io(_) => "Io",
        };
        f.write_str(label)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "browser pipe error ({self:?})")
    }
}

impl std::error::Error for Error {}

impl Error {
    fn from_win32_code(code: u32) -> Self {
        match code {
            x if x == ERROR_FILE_NOT_FOUND.0 || x == ERROR_PATH_NOT_FOUND.0 => Self::NotFound,
            x if x == ERROR_PIPE_BUSY.0 => Self::Busy,
            x if x == ERROR_ACCESS_DENIED.0 => Self::AccessDenied,
            x if x == ERROR_TIMEOUT.0 || x == ERROR_SEM_TIMEOUT.0 => Self::TimedOut,
            x if x == ERROR_BROKEN_PIPE.0
                || x == ERROR_NO_DATA.0
                || x == ERROR_PIPE_NOT_CONNECTED.0 =>
            {
                Self::Disconnected
            }
            _ => Self::Io(io::Error::from_raw_os_error(code as i32).kind()),
        }
    }

    fn from_win(err: windows::core::Error) -> Self {
        let hr = err.code().0 as u32;
        if (hr & 0xffff_0000) == 0x8007_0000 {
            Self::from_win32_code(hr & 0xffff)
        } else {
            Self::Io(io::ErrorKind::Other)
        }
    }

    fn from_os(err: io::Error) -> Self {
        match err.raw_os_error() {
            Some(raw) if raw >= 0 => Self::from_win32_code(raw as u32),
            _ => Self::Io(err.kind()),
        }
    }
}

/// Zeroizing byte buffer whose `Debug` output never reveals payload bytes.
pub struct Payload(Zeroizing<Vec<u8>>);

impl Payload {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Zeroizing::new(bytes))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Payload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Payload")
            .field("len", &self.0.len())
            .finish()
    }
}

struct Handle(HANDLE);

// SAFETY: kernel event and pipe handles owned exclusively by one Handle guard are thread-safe.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: this guard uniquely owns one open kernel handle.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            // SAFETY: allocated once by ConvertStringSecurityDescriptorToSecurityDescriptorW.
            unsafe {
                let _ = LocalFree(HLOCAL(self.0 .0));
            }
        }
    }
}

pub fn current_session_id() -> Result<u32, Error> {
    let mut session = 0u32;
    // SAFETY: query the session ID of our own live process into stack storage.
    unsafe { ProcessIdToSessionId(std::process::id(), &mut session) }.map_err(Error::from_win)?;
    Ok(session)
}

pub fn pipe_name_for(identity: &Identity, scope: Option<&str>, session: u32) -> String {
    let base = scoped(identity.browser_pipe_name, scope);
    format!(r"\\.\pipe\{base}.{session}")
}

pub fn pipe_name() -> Result<String, Error> {
    let session = current_session_id()?;
    Ok(pipe_name_for(CURRENT, instance_scope().as_deref(), session))
}

pub fn current_user_sid() -> Result<String, Error> {
    let mut raw = HANDLE::default();
    // SAFETY: open a query-only token for our own process and wrap it in Handle immediately.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) }
        .map_err(Error::from_win)?;
    let token = Handle(raw);
    let mut len = 0u32;
    // SAFETY: probe the required byte count for TokenUser.
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut len) };
    if (len as usize) < size_of::<TOKEN_USER>() {
        return Err(Error::AccessDenied);
    }
    let mut storage = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: aligned buffer has `len` bytes; SID pointer stays valid until string conversion finishes.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(storage.as_mut_ptr().cast()),
            len,
            &mut len,
        )
        .map_err(Error::from_win)?;
        let user = &*storage.as_ptr().cast::<TOKEN_USER>();
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text).map_err(Error::from_win)?;
        let sid = text.to_string().map_err(|_| Error::AccessDenied);
        let _ = LocalFree(HLOCAL(text.0.cast()));
        sid
    }
}

pub fn pipe_sddl() -> Result<String, Error> {
    let sid = current_user_sid()?;
    Ok(format!("D:P(A;;GA;;;{sid})S:(ML;;NWNRNX;;;ME)"))
}

fn create_pipe_instance(name: &HSTRING, sddl: &HSTRING, first: bool) -> Result<Handle, Error> {
    let mut raw_sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: SDDL is NUL-terminated; Windows allocates a descriptor freed by SecurityDescriptor::drop.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl,
            SDDL_REVISION_1,
            &mut raw_sd,
            None,
        )
    }
    .map_err(Error::from_win)?;
    let _sd = SecurityDescriptor(raw_sd);
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: raw_sd.0,
        bInheritHandle: FALSE,
    };
    let mut open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
    if first {
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    // SAFETY: CreateNamedPipeW copies the security descriptor before _sd drops.
    let handle = unsafe {
        CreateNamedPipeW(
            name,
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            65536,
            65536,
            0,
            Some(&sa),
        )
    };
    if handle.is_invalid() {
        return Err(Error::from_os(io::Error::last_os_error()));
    }
    Ok(Handle(handle))
}

#[derive(Clone, Copy)]
enum Peer {
    Client,
    Server,
}

fn verify_peer(pipe: HANDLE, peer: Peer, expected_exe: &Path) -> Result<(), Error> {
    if !expected_exe.is_absolute() {
        return Err(Error::PeerMismatch);
    }
    let mut pid = 0u32;
    // SAFETY: live connected pipe handle and stack output u32.
    let res = unsafe {
        match peer {
            Peer::Client => GetNamedPipeClientProcessId(pipe, &mut pid),
            Peer::Server => GetNamedPipeServerProcessId(pipe, &mut pid),
        }
    };
    res.map_err(|_| Error::PeerMismatch)?;
    if pid == 0 {
        return Err(Error::PeerMismatch);
    }
    // SAFETY: query-only process handle owned by Handle.
    let proc_handle = Handle(
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            .map_err(|_| Error::PeerMismatch)?,
    );
    let mut buf = vec![0u16; 32768];
    let mut count = buf.len() as u32;
    // SAFETY: writable UTF-16 buffer of `count` elements.
    unsafe {
        QueryFullProcessImageNameW(
            proc_handle.0,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut count,
        )
    }
    .map_err(|_| Error::PeerMismatch)?;
    if count == 0 || (count as usize) > buf.len() {
        return Err(Error::PeerMismatch);
    }
    let actual = OsString::from_wide(&buf[..count as usize]);
    if !actual.eq_ignore_ascii_case(expected_exe.as_os_str()) {
        return Err(Error::PeerMismatch);
    }
    Ok(())
}

fn wait_events(
    io_event: HANDLE,
    stop_event: Option<HANDLE>,
    deadline: Option<Instant>,
) -> Result<(), Error> {
    let ms = match deadline {
        Some(end) => {
            let Some(rem) = end.checked_duration_since(Instant::now()) else {
                return Err(Error::TimedOut);
            };
            rem.as_millis().min((INFINITE - 1) as u128) as u32
        }
        None => INFINITE,
    };
    let mut handles = [io_event, HANDLE::default()];
    let slice = if let Some(stop) = stop_event {
        handles[1] = stop;
        &handles[..2]
    } else {
        &handles[..1]
    };
    // SAFETY: all handles in `slice` remain open for the duration of the wait on this worker thread.
    let status = unsafe { WaitForMultipleObjects(slice, false, ms) };
    if status == WAIT_OBJECT_0 {
        Ok(())
    } else if stop_event.is_some() && status.0 == WAIT_OBJECT_0.0 + 1 {
        Err(Error::Stopped)
    } else if status == WAIT_TIMEOUT {
        Err(Error::TimedOut)
    } else {
        Err(Error::from_os(io::Error::last_os_error()))
    }
}

fn overlapped(
    pipe: HANDLE,
    stop_event: Option<HANDLE>,
    deadline: Option<Instant>,
    start: impl FnOnce(*mut OVERLAPPED) -> windows::core::Result<()>,
) -> Result<usize, Error> {
    // SAFETY: create an uninherited manual-reset event owned exclusively by Handle.
    let event = Handle(unsafe { CreateEventW(None, true, false, None) }.map_err(Error::from_win)?);
    let mut ov = OVERLAPPED {
        hEvent: event.0,
        ..Default::default()
    };
    let mut transferred = 0u32;
    match start(&mut ov) {
        Ok(()) => {}
        Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
            if let Err(wait_err) = wait_events(event.0, stop_event, deadline) {
                // SAFETY: cancel and wait for kernel completion before dropping `ov` or caller buffers.
                unsafe {
                    let _ = CancelIoEx(pipe, Some(&ov));
                    let _ = GetOverlappedResult(pipe, &ov, &mut transferred, true);
                }
                return Err(wait_err);
            }
        }
        Err(e) => return Err(Error::from_win(e)),
    }
    // SAFETY: the operation completed synchronously or signalled `event`.
    unsafe { GetOverlappedResult(pipe, &ov, &mut transferred, false) }.map_err(Error::from_win)?;
    Ok(transferred as usize)
}

fn connect_pipe(pipe: HANDLE, stop_event: HANDLE) -> Result<(), Error> {
    // SAFETY: `overlapped` keeps `OVERLAPPED` and its event alive until completion or cancellation.
    let event = Handle(unsafe { CreateEventW(None, true, false, None) }.map_err(Error::from_win)?);
    let mut ov = OVERLAPPED {
        hEvent: event.0,
        ..Default::default()
    };
    let mut transferred = 0u32;
    // SAFETY: `pipe` and `ov` are valid; `ERROR_PIPE_CONNECTED` means a client already connected.
    match unsafe { ConnectNamedPipe(pipe, Some(&mut ov)) } {
        Ok(()) => return Ok(()),
        Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => return Ok(()),
        Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
            if let Err(wait_err) = wait_events(event.0, Some(stop_event), None) {
                // SAFETY: cancel pending ConnectNamedPipe and drain before dropping `ov`.
                unsafe {
                    let _ = CancelIoEx(pipe, Some(&ov));
                    let _ = GetOverlappedResult(pipe, &ov, &mut transferred, true);
                }
                return Err(wait_err);
            }
        }
        Err(e) => return Err(Error::from_win(e)),
    }
    // SAFETY: `event` was signalled by ConnectNamedPipe completion.
    unsafe { GetOverlappedResult(pipe, &ov, &mut transferred, false) }.map_err(Error::from_win)?;
    Ok(())
}

fn write_exact(
    pipe: HANDLE,
    mut bytes: &[u8],
    stop_event: Option<HANDLE>,
    deadline: Instant,
) -> Result<(), Error> {
    while !bytes.is_empty() {
        // SAFETY: `bytes` outlives `overlapped` including cancel-and-drain on timeout/stop.
        let n = overlapped(pipe, stop_event, Some(deadline), |ov| unsafe {
            WriteFile(pipe, Some(bytes), None, Some(ov))
        })?;
        if n == 0 {
            return Err(Error::Disconnected);
        }
        bytes = &bytes[n..];
    }
    Ok(())
}

fn read_exact(
    pipe: HANDLE,
    mut bytes: &mut [u8],
    stop_event: Option<HANDLE>,
    deadline: Instant,
) -> Result<(), Error> {
    while !bytes.is_empty() {
        // SAFETY: exclusive mutable slice outlives `overlapped` including cancel-and-drain.
        let n = overlapped(pipe, stop_event, Some(deadline), |ov| unsafe {
            ReadFile(pipe, Some(bytes), None, Some(ov))
        })?;
        if n == 0 {
            return Err(Error::Disconnected);
        }
        bytes = &mut bytes[n..];
    }
    Ok(())
}

fn send_frame(
    pipe: HANDLE,
    payload: &[u8],
    stop_event: Option<HANDLE>,
    deadline: Instant,
) -> Result<(), Error> {
    if payload.is_empty() || payload.len() > MAX_FRAME || std::str::from_utf8(payload).is_err() {
        return Err(Error::InvalidFrame);
    }
    let header = (payload.len() as u32).to_le_bytes();
    write_exact(pipe, &header, stop_event, deadline)?;
    write_exact(pipe, payload, stop_event, deadline)
}

fn recv_frame(
    pipe: HANDLE,
    stop_event: Option<HANDLE>,
    deadline: Instant,
) -> Result<Payload, Error> {
    let mut header = [0u8; 4];
    read_exact(pipe, &mut header, stop_event, deadline)?;
    let size = u32::from_le_bytes(header) as usize;
    if size == 0 || size > MAX_FRAME {
        return Err(Error::InvalidFrame);
    }
    let mut bytes = Zeroizing::new(vec![0u8; size]);
    read_exact(pipe, &mut bytes, stop_event, deadline)?;
    if std::str::from_utf8(&bytes).is_err() {
        return Err(Error::InvalidFrame);
    }
    Ok(Payload(bytes))
}

fn wait_client_close(pipe: HANDLE, stop_event: HANDLE, deadline: Instant) {
    let mut byte = [0u8; 1];
    // SAFETY: wait briefly for EOF so DisconnectNamedPipe never discards unread reply bytes.
    let _ = overlapped(pipe, Some(stop_event), Some(deadline), |ov| unsafe {
        ReadFile(pipe, Some(&mut byte), None, Some(ov))
    });
}

struct SharedControl {
    stop_event: Handle,
    state: Mutex<(bool, usize)>,
    changed: Condvar,
}

/// Cooperative stop handle passed to server request handlers.
#[derive(Clone)]
pub struct Stop(Arc<SharedControl>);

impl Stop {
    pub fn is_stopped(&self) -> bool {
        self.0.state.lock().unwrap().0
    }

    pub fn recv_timeout<T>(
        &self,
        rx: &mpsc::Receiver<T>,
        timeout: Duration,
    ) -> Result<T, mpsc::RecvTimeoutError> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.is_stopped() {
                return Err(mpsc::RecvTimeoutError::Disconnected);
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(mpsc::RecvTimeoutError::Timeout);
            };
            match rx.recv_timeout(remaining.min(Duration::from_millis(10))) {
                Ok(value) => return Ok(value),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(mpsc::RecvTimeoutError::Disconnected)
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if Instant::now() >= deadline {
                        return Err(mpsc::RecvTimeoutError::Timeout);
                    }
                }
            }
        }
    }
}

struct WorkerLease(Arc<SharedControl>);

impl Drop for WorkerLease {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap();
        state.1 = state.1.saturating_sub(1);
        if state.1 == 0 {
            self.0.changed.notify_all();
        }
    }
}

type Handler = Arc<dyn Fn(&[u8], &Stop) -> Vec<u8> + Send + Sync>;

pub struct Server {
    control: Arc<SharedControl>,
    accept: Option<JoinHandle<()>>,
}

impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("pipe::Server")
    }
}

impl Server {
    pub fn start<F>(expected_client: PathBuf, handler: F) -> Result<Self, Error>
    where
        F: Fn(&[u8], &Stop) -> Vec<u8> + Send + Sync + 'static,
    {
        let name = pipe_name()?;
        Self::bind(&name, expected_client, handler)
    }

    pub fn bind<F>(pipe_name: &str, expected_client: PathBuf, handler: F) -> Result<Self, Error>
    where
        F: Fn(&[u8], &Stop) -> Vec<u8> + Send + Sync + 'static,
    {
        if !expected_client.is_absolute() {
            return Err(Error::PeerMismatch);
        }
        let name = HSTRING::from(pipe_name);
        let sddl = HSTRING::from(pipe_sddl()?);
        let first = create_pipe_instance(&name, &sddl, true)?;
        Self::accept(first, name, sddl, expected_client, Arc::new(handler))
    }

    fn accept(
        first: Handle,
        name: HSTRING,
        sddl: HSTRING,
        expected_client: PathBuf,
        handler: Handler,
    ) -> Result<Self, Error> {
        // SAFETY: manual-reset event signalled once on Server::drop.
        let stop_event =
            Handle(unsafe { CreateEventW(None, true, false, None) }.map_err(Error::from_win)?);
        let control = Arc::new(SharedControl {
            stop_event,
            state: Mutex::new((false, 0)),
            changed: Condvar::new(),
        });
        let loop_control = control.clone();
        let accept = thread::Builder::new()
            .name("browser-pipe-accept".into())
            .spawn(move || accept_loop(first, name, sddl, expected_client, handler, loop_control))
            .map_err(Error::from_os)?;
        Ok(Self {
            control,
            accept: Some(accept),
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        {
            let mut state = self.control.state.lock().unwrap();
            state.0 = true;
        }
        self.control.changed.notify_all();
        // SAFETY: stop_event remains valid inside Arc<SharedControl>.
        unsafe {
            let _ = SetEvent(self.control.stop_event.0);
        }
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
        let state = self.control.state.lock().unwrap();
        let _ =
            self.control
                .changed
                .wait_timeout_while(state, SERVER_SHUTDOWN_DRAIN, |(_, active)| *active > 0);
    }
}

fn disconnect_pipe(pipe: &Handle) {
    // SAFETY: disconnect this server instance before closing its handle.
    unsafe {
        let _ = DisconnectNamedPipe(pipe.0);
    }
}

fn accept_loop(
    mut current: Handle,
    name: HSTRING,
    sddl: HSTRING,
    expected_client: PathBuf,
    handler: Handler,
    control: Arc<SharedControl>,
) {
    loop {
        if control.state.lock().unwrap().0 {
            break;
        }
        let mut accepted = match connect_pipe(current.0, control.stop_event.0) {
            Ok(()) => true,
            Err(Error::Stopped) => break,
            Err(_) => {
                disconnect_pipe(&current);
                false
            }
        };
        // Keep the old handle until its replacement exists, so the pipe name stays owned.
        let next = loop {
            match create_pipe_instance(&name, &sddl, false) {
                Ok(next) => break next,
                Err(_) => {
                    if accepted {
                        disconnect_pipe(&current);
                        accepted = false;
                    }
                    // SAFETY: control owns this stop event for the entire wait.
                    if unsafe { WaitForSingleObject(control.stop_event.0, INSTANCE_RETRY_MS) }
                        == WAIT_OBJECT_0
                    {
                        return;
                    }
                }
            }
        };
        let connected = std::mem::replace(&mut current, next);
        if !accepted {
            continue;
        }
        let lease = {
            let mut state = control.state.lock().unwrap();
            if state.0 {
                disconnect_pipe(&connected);
                break;
            }
            if state.1 >= MAX_CONNECTIONS {
                None
            } else {
                state.1 += 1;
                Some(WorkerLease(control.clone()))
            }
        };
        let Some(lease) = lease else {
            disconnect_pipe(&connected);
            continue;
        };
        let peer = expected_client.clone();
        let handler = handler.clone();
        let stop = Stop(control.clone());
        let _ = thread::Builder::new()
            .name("browser-pipe-conn".into())
            .spawn(move || {
                let _lease = lease;
                serve_connection(connected, &peer, &handler, &stop);
            });
    }
}

fn serve_connection(pipe: Handle, expected_client: &Path, handler: &Handler, stop: &Stop) {
    let stop_event = stop.0.stop_event.0;
    let mut replied = false;
    if verify_peer(pipe.0, Peer::Client, expected_client).is_ok() {
        let read_deadline = Instant::now() + SERVER_READ_TIMEOUT;
        if let Ok(req) = recv_frame(pipe.0, Some(stop_event), read_deadline) {
            if !stop.is_stopped() {
                let reply = Zeroizing::new(handler(req.as_bytes(), stop));
                drop(req);
                if !stop.is_stopped() && !reply.is_empty() {
                    let write_deadline = Instant::now() + SERVER_WRITE_TIMEOUT;
                    replied = send_frame(pipe.0, &reply, Some(stop_event), write_deadline).is_ok();
                }
            }
        }
    }
    if replied && !stop.is_stopped() {
        wait_client_close(pipe.0, stop_event, Instant::now() + SERVER_EOF_TIMEOUT);
    }
    disconnect_pipe(&pipe);
}

pub fn request(
    expected_server: &Path,
    payload: &[u8],
    connect_timeout: Duration,
    total_timeout: Duration,
) -> Result<Payload, Error> {
    let name = pipe_name()?;
    request_named(
        &name,
        expected_server,
        payload,
        connect_timeout,
        total_timeout,
    )
}

pub fn request_named(
    pipe_name: &str,
    expected_server: &Path,
    payload: &[u8],
    connect_timeout: Duration,
    total_timeout: Duration,
) -> Result<Payload, Error> {
    if !expected_server.is_absolute() {
        return Err(Error::PeerMismatch);
    }
    if payload.is_empty() || payload.len() > MAX_FRAME || std::str::from_utf8(payload).is_err() {
        return Err(Error::InvalidFrame);
    }
    let start = Instant::now();
    let connect_deadline = start + connect_timeout;
    let total_deadline = start + total_timeout;
    let name_w = HSTRING::from(pipe_name);
    let pipe = loop {
        // SAFETY: local named pipe open with anonymous SQOS so the server cannot impersonate us.
        let result = unsafe {
            CreateFileW(
                &name_w,
                (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
                None,
            )
        };
        match result {
            Ok(h) => break Handle(h),
            Err(e) if e.code() == ERROR_PIPE_BUSY.to_hresult() => {
                let Some(rem) = connect_deadline.checked_duration_since(Instant::now()) else {
                    return Err(Error::Busy);
                };
                let wait_ms = (rem.as_millis().min((INFINITE - 1) as u128) as u32).max(1);
                // SAFETY: wait up to the remaining connect budget for an available pipe instance.
                let available = unsafe { WaitNamedPipeW(&name_w, wait_ms) }.as_bool();
                if !available {
                    let os_err = Error::from_os(io::Error::last_os_error());
                    if matches!(os_err, Error::NotFound | Error::AccessDenied) {
                        return Err(os_err);
                    }
                    if Instant::now() >= connect_deadline {
                        return Err(Error::Busy);
                    }
                    thread::sleep(Duration::from_millis(2));
                }
            }
            Err(e) => return Err(Error::from_win(e)),
        }
    };
    verify_peer(pipe.0, Peer::Server, expected_server)?;
    send_frame(pipe.0, payload, None, total_deadline)?;
    let reply = recv_frame(pipe.0, None, total_deadline)?;
    drop(pipe);
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::identity::{DEV, RELEASE};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use windows::Win32::{
        Security::{
            Authorization::{
                ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertStringSidToSidW,
                GetSecurityInfo, SE_KERNEL_OBJECT,
            },
            DuplicateTokenEx, GetLengthSid, RevertToSelf, SecurityImpersonation,
            SetTokenInformation, TokenImpersonation, TokenIntegrityLevel,
            DACL_SECURITY_INFORMATION, LABEL_SECURITY_INFORMATION, PSID, SID_AND_ATTRIBUTES,
            TOKEN_ALL_ACCESS, TOKEN_MANDATORY_LABEL,
        },
        Storage::FileSystem::{READ_CONTROL, SECURITY_IDENTIFICATION},
        System::Threading::SetThreadToken,
    };

    static NEXT_PIPE: AtomicUsize = AtomicUsize::new(1);

    fn unique_pipe(tag: &str) -> String {
        format!(
            r"\\.\pipe\OrielTest.BrowserPipe.{tag}.{}.{}",
            std::process::id(),
            NEXT_PIPE.fetch_add(1, Ordering::Relaxed)
        )
    }

    fn transport_sddl() -> HSTRING {
        // The security test separately exercises the production mandatory label.
        let sid = current_user_sid().unwrap();
        HSTRING::from(format!("D:P(A;;GA;;;{sid})"))
    }

    fn bind_transport(
        name: &str,
        exe: PathBuf,
        handler: impl Fn(&[u8], &Stop) -> Vec<u8> + Send + Sync + 'static,
    ) -> Server {
        let name = HSTRING::from(name);
        let sddl = transport_sddl();
        let first = create_pipe_instance(&name, &sddl, true).unwrap();
        Server::accept(first, name, sddl, exe, Arc::new(handler)).unwrap()
    }

    fn open_raw(name: &HSTRING) -> Handle {
        let deadline = Instant::now() + Duration::from_millis(300);
        loop {
            // SAFETY: open a raw client handle on our local test pipe.
            match unsafe {
                CreateFileW(
                    name,
                    (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
                    None,
                )
            } {
                Ok(handle) => return Handle(handle),
                Err(error)
                    if error.code() == ERROR_PIPE_BUSY.to_hresult()
                        && Instant::now() < deadline =>
                {
                    // SAFETY: the local pipe name remains valid through the bounded wait.
                    unsafe {
                        let _ = WaitNamedPipeW(name, 50);
                    }
                }
                Err(error) => panic!("raw client could not connect: {error:?}"),
            }
        }
    }

    #[test]
    fn repeated_disconnects_before_requests_leave_the_pipe_serving() {
        let name = unique_pipe("quick_close");
        let exe = std::env::current_exe().unwrap();
        let wide_name = HSTRING::from(&name);
        let sddl = transport_sddl();
        let first = create_pipe_instance(&wide_name, &sddl, true).unwrap();
        // Close before the accept thread calls ConnectNamedPipe, forcing ERROR_NO_DATA.
        drop(open_raw(&wide_name));
        let server = Server::accept(
            first,
            wide_name,
            sddl,
            exe.clone(),
            Arc::new(|raw, _| raw.to_vec()),
        )
        .unwrap();
        let wide_name = HSTRING::from(&name);
        // SAFETY: wait for the listener to replace the disconnected first instance.
        assert!(unsafe { WaitNamedPipeW(&wide_name, 300) }.as_bool());
        let reply = || {
            request_named(
                &name,
                &exe,
                b"{}",
                Duration::from_millis(300),
                Duration::from_secs(2),
            )
        };
        assert_eq!(reply().unwrap().as_bytes(), b"{}");
        for _ in 0..64 {
            drop(open_raw(&wide_name));
        }
        // On a busy computer these can still fill MAX_CONNECTIONS, so the next one is refused.
        let deadline = Instant::now() + Duration::from_secs(10);
        let after = loop {
            match reply() {
                Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
                result => break result,
            }
        };
        assert_eq!(after.unwrap().as_bytes(), b"{}");
        drop(server);
    }

    fn toggle_ascii_case(path: &Path) -> PathBuf {
        let flipped: String = path
            .to_string_lossy()
            .chars()
            .map(|c| {
                if c.is_ascii_lowercase() {
                    c.to_ascii_uppercase()
                } else if c.is_ascii_uppercase() {
                    c.to_ascii_lowercase()
                } else {
                    c
                }
            })
            .collect();
        PathBuf::from(flipped)
    }

    #[test]
    fn pipe_names_separate_identities_scopes_and_sessions() {
        assert_ne!(
            pipe_name_for(&DEV, None, 1),
            pipe_name_for(&RELEASE, None, 1)
        );
        assert_ne!(
            pipe_name_for(&DEV, None, 1),
            pipe_name_for(&DEV, Some("t1"), 1)
        );
        assert_ne!(pipe_name_for(&DEV, None, 1), pipe_name_for(&DEV, None, 2));
        let live = pipe_name().unwrap();
        assert!(live.starts_with(r"\\.\pipe\OrielFolder"));
        assert!(live.ends_with(&format!(".{}", current_session_id().unwrap())));
    }

    #[test]
    fn pipe_security_descriptor_and_low_integrity_rejection() {
        let name = unique_pipe("sddl");
        let exe = std::env::current_exe().unwrap();
        let _server = Server::bind(&name, exe.clone(), |_, _| b"{\"status\":\"ok\"}".to_vec())
            .expect("bind first server");

        // FILE_FLAG_FIRST_PIPE_INSTANCE refuses a second server on the same pipe name.
        assert_eq!(
            Server::bind(&name, exe.clone(), |_, _| Vec::new()).unwrap_err(),
            Error::AccessDenied
        );

        // Read back the live DACL and Mandatory Label SACL from the kernel object.
        let name_w = HSTRING::from(&name);
        let read_handle = Handle(
            // SAFETY: open only READ_CONTROL on our own local pipe to inspect its security descriptor.
            unsafe {
                CreateFileW(
                    &name_w,
                    READ_CONTROL.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
                    None,
                )
            }
            .unwrap(),
        );
        let mut raw_sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: query DACL and Mandatory Label from the live kernel pipe handle.
        unsafe {
            GetSecurityInfo(
                read_handle.0,
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION,
                None,
                None,
                None,
                None,
                Some(&mut raw_sd),
            )
            .ok()
            .unwrap();
        }
        let _sd = SecurityDescriptor(raw_sd);
        let mut sddl_ptr = PWSTR::null();
        // SAFETY: format DACL + LABEL back to SDDL string and free via LocalFree.
        let actual_sddl = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                raw_sd,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION,
                &mut sddl_ptr,
                None,
            )
            .unwrap();
            let text = sddl_ptr.to_string().unwrap();
            let _ = LocalFree(HLOCAL(sddl_ptr.0.cast()));
            text
        };
        drop(read_handle);
        let sid = current_user_sid().unwrap();
        // Windows maps GENERIC_ALL (GA) on a named pipe object to FILE_ALL_ACCESS (FA).
        assert!(
            actual_sddl == format!("D:P(A;;FA;;;{sid})S:AI(ML;;NWNRNX;;;ME)")
                || actual_sddl == format!("D:P(A;;FA;;;{sid})S:(ML;;NWNRNX;;;ME)")
                || actual_sddl == pipe_sddl().unwrap(),
            "unexpected pipe DACL or mandatory label"
        );
        assert!(actual_sddl.contains("(ML;;NWNRNX;;;ME)"));
        assert_eq!(actual_sddl.matches("(A;").count(), 1);

        // Simulate a low-integrity caller on a dedicated worker thread using an impersonation token.
        let pipe_for_low = name.clone();
        let denied = thread::spawn(move || {
            let mut proc_tok = HANDLE::default();
            let mut low_tok = HANDLE::default();
            let mut low_sid = PSID::default();
            // SAFETY: duplicate our own token, lower its integrity level to S-1-16-4096 (Low),
            // impersonate on this dedicated thread only, probe CreateFileW, then RevertToSelf.
            unsafe {
                OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut proc_tok).unwrap();
                let _proc_tok = Handle(proc_tok);
                DuplicateTokenEx(
                    proc_tok,
                    TOKEN_ALL_ACCESS,
                    None,
                    SecurityImpersonation,
                    TokenImpersonation,
                    &mut low_tok,
                )
                .unwrap();
                let _low_tok = Handle(low_tok);
                ConvertStringSidToSidW(&HSTRING::from("S-1-16-4096"), &mut low_sid).unwrap();
                let label = TOKEN_MANDATORY_LABEL {
                    Label: SID_AND_ATTRIBUTES {
                        Sid: low_sid,
                        Attributes: 0x20, // SE_GROUP_INTEGRITY
                    },
                };
                let label_len = size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(low_sid);
                let set_res = SetTokenInformation(
                    low_tok,
                    TokenIntegrityLevel,
                    (&label as *const TOKEN_MANDATORY_LABEL).cast(),
                    label_len,
                );
                let _ = LocalFree(HLOCAL(low_sid.0));
                set_res.unwrap();
                SetThreadToken(None, low_tok).unwrap();
                let open_res = CreateFileW(
                    &HSTRING::from(&pipe_for_low),
                    (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    None,
                );
                let _ = RevertToSelf();
                open_res.map(|h| drop(Handle(h))).map_err(Error::from_win)
            }
        })
        .join()
        .unwrap();
        let err = denied.expect_err("low-integrity caller must be rejected");
        assert_eq!(err, Error::AccessDenied);

        // Normal medium-integrity request still succeeds.
        let reply = request_named(
            &name,
            &exe,
            b"{\"v\":1}",
            Duration::from_millis(300),
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(reply.as_bytes(), b"{\"status\":\"ok\"}");
    }

    #[test]
    fn peer_path_mismatch_blocks_cookies_in_both_directions() {
        let exe = std::env::current_exe().unwrap();
        let wrong = exe.with_file_name("WrongExecutable.exe");
        let secret = br#"{"cookies":[{"name":"sid","value":"never-transmit-8b"}]}"#;

        // Direction 1: client expects a different server executable -> client refuses before sending.
        let name_a = unique_pipe("peer_server");
        let server_hits = Arc::new(AtomicUsize::new(0));
        let hits = server_hits.clone();
        let _server_a = bind_transport(&name_a, exe.clone(), move |_, _| {
            hits.fetch_add(1, Ordering::SeqCst);
            b"{\"status\":\"ok\"}".to_vec()
        });
        let err = request_named(
            &name_a,
            &wrong,
            secret,
            Duration::from_millis(300),
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert_eq!(err, Error::PeerMismatch);
        thread::sleep(Duration::from_millis(40));
        assert_eq!(server_hits.load(Ordering::SeqCst), 0);

        // Case-insensitive match of the real executable path succeeds.
        let flipped = toggle_ascii_case(&exe);
        assert_eq!(
            request_named(
                &name_a,
                &flipped,
                b"{\"ok\":true}",
                Duration::from_millis(300),
                Duration::from_secs(1),
            )
            .unwrap()
            .as_bytes(),
            b"{\"status\":\"ok\"}"
        );
        assert_eq!(server_hits.load(Ordering::SeqCst), 1);

        // Direction 2: server expects a different client executable -> server disconnects without reading.
        let name_b = unique_pipe("peer_client");
        let bad_hits = Arc::new(AtomicUsize::new(0));
        let hits_b = bad_hits.clone();
        let _server_b = bind_transport(&name_b, wrong, move |_, _| {
            hits_b.fetch_add(1, Ordering::SeqCst);
            b"{\"status\":\"ok\"}".to_vec()
        });
        assert!(request_named(
            &name_b,
            &exe,
            secret,
            Duration::from_millis(300),
            Duration::from_secs(1),
        )
        .is_err());
        assert_eq!(bad_hits.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn oversize_truncated_and_silent_clients_do_not_stall_others_or_shutdown() {
        let name = unique_pipe("framing");
        let exe = std::env::current_exe().unwrap();
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let active_in_handler = Arc::new(AtomicUsize::new(0));
        let gate_srv = gate.clone();
        let in_handler = active_in_handler.clone();
        let server = bind_transport(&name, exe.clone(), move |req, stop| {
            if req == b"\"hold\"" {
                in_handler.fetch_add(1, Ordering::SeqCst);
                let (lock, cvar) = &*gate_srv;
                let mut open = lock.lock().unwrap();
                while !*open && !stop.is_stopped() {
                    open = cvar
                        .wait_timeout(open, Duration::from_millis(20))
                        .unwrap()
                        .0;
                }
            }
            b"{\"status\":\"ok\"}".to_vec()
        });

        let name_w = HSTRING::from(&name);
        let open = || open_raw(&name_w);

        // Invalid lengths must be rejected before the client sends any body.
        for bad_len in [0u32, (MAX_FRAME as u32) + 1, u32::MAX] {
            let client = open();
            let _ = write_exact(
                client.0,
                &bad_len.to_le_bytes(),
                None,
                Instant::now() + Duration::from_millis(300),
            );
            let mut probe = [0u8; 4];
            assert_eq!(
                read_exact(
                    client.0,
                    &mut probe,
                    None,
                    Instant::now() + Duration::from_millis(300)
                ),
                Err(Error::Disconnected)
            );
        }

        // Exact MAX_FRAME succeeds, confirming the boundary.
        let max_body = format!("\"{}\"", "a".repeat(MAX_FRAME - 2));
        assert_eq!(max_body.len(), MAX_FRAME);
        assert_eq!(
            request_named(
                &name,
                &exe,
                max_body.as_bytes(),
                Duration::from_millis(300),
                Duration::from_secs(2),
            )
            .unwrap()
            .as_bytes(),
            b"{\"status\":\"ok\"}"
        );

        // Half-written frame + silent clients stay connected while normal clients succeed.
        let half = open();
        write_exact(
            half.0,
            &64u32.to_le_bytes(),
            None,
            Instant::now() + Duration::from_millis(300),
        )
        .unwrap();
        write_exact(
            half.0,
            b"{\"v\":",
            None,
            Instant::now() + Duration::from_millis(300),
        )
        .unwrap();
        let silent: Vec<Handle> = (0..4).map(|_| open()).collect();

        let ok = request_named(
            &name,
            &exe,
            b"{\"v\":1}",
            Duration::from_millis(300),
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(ok.as_bytes(), b"{\"status\":\"ok\"}");
        let deadline = Instant::now() + Duration::from_secs(3);
        for client in std::iter::once(&half).chain(&silent) {
            assert_eq!(
                read_exact(client.0, &mut [0], None, deadline),
                Err(Error::Disconnected)
            );
        }
        drop(half);
        drop(silent);

        // Fill all 16 slots on a fresh server.
        let cap_name = unique_pipe("cap16");
        let cap_gate = Arc::new((Mutex::new(false), Condvar::new()));
        let cap_count = Arc::new(AtomicUsize::new(0));
        let g = cap_gate.clone();
        let c = cap_count.clone();
        let cap_server = bind_transport(&cap_name, exe.clone(), move |_, stop| {
            c.fetch_add(1, Ordering::SeqCst);
            let (lock, cvar) = &*g;
            let mut open = lock.lock().unwrap();
            while !*open && !stop.is_stopped() {
                open = cvar
                    .wait_timeout(open, Duration::from_millis(20))
                    .unwrap()
                    .0;
            }
            b"{\"status\":\"ok\"}".to_vec()
        });
        let mut holders = Vec::new();
        for _ in 0..MAX_CONNECTIONS {
            let p = cap_name.clone();
            let e = exe.clone();
            holders.push(thread::spawn(move || {
                request_named(
                    &p,
                    &e,
                    b"\"hold\"",
                    Duration::from_millis(300),
                    Duration::from_secs(5),
                )
            }));
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while cap_count.load(Ordering::SeqCst) < MAX_CONNECTIONS {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        // The 17th simultaneous connection is disconnected right away.
        assert!(request_named(
            &cap_name,
            &exe,
            b"\"extra\"",
            Duration::from_millis(300),
            Duration::from_millis(500),
        )
        .is_err());
        *cap_gate.0.lock().unwrap() = true;
        cap_gate.1.notify_all();
        for h in holders {
            assert!(h.join().unwrap().is_ok());
        }
        drop(cap_server);

        // Silent clients connected right at exit must not stall Server::drop past 150 ms.
        let _linger: Vec<Handle> = (0..4).map(|_| open()).collect();
        let stop_start = Instant::now();
        drop(server);
        let stop_elapsed = stop_start.elapsed();
        assert!(
            stop_elapsed < Duration::from_millis(150),
            "Server::drop took {stop_elapsed:?}"
        );
    }

    #[test]
    fn debug_and_error_strings_contain_no_payload_secrets() {
        let canary = "secret-cookie-value-8b";
        let payload = Payload::new(canary.as_bytes().to_vec());
        assert!(!format!("{payload:?}").contains(canary));
        for err in [
            Error::NotFound,
            Error::Busy,
            Error::AccessDenied,
            Error::PeerMismatch,
            Error::TimedOut,
            Error::InvalidFrame,
            Error::Disconnected,
            Error::Stopped,
            Error::Io(io::ErrorKind::BrokenPipe),
        ] {
            let text = format!("{err:?} {err}");
            assert!(!text.contains(canary));
        }
    }
}
