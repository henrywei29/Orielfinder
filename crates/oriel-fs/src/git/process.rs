//! Creation-time process-wide kill-on-close Job assignment -> resume. Both output
//! pipes are drained on the requesting worker, with no reader threads to join.
use super::OUTPUT_LIMIT;
use std::{
    ffi::{OsStr, OsString},
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        Security::SECURITY_ATTRIBUTES,
        Storage::FileSystem::ReadFile,
        System::{JobObjects::*, Pipes::*, Threading::*},
    },
};

#[derive(Clone, Debug)]
pub enum Event {
    Discovery {
        path: Option<PathBuf>,
        version: Option<String>,
        ms: f64,
    },
    Status {
        repo: PathBuf,
        entries: usize,
        ms: f64,
    },
    Bar {
        repo: PathBuf,
        folder: PathBuf,
    },
    Killed {
        pid: u32,
        reason: &'static str,
    },
    Spawned {
        pid: u32,
    },
    Invalidated {
        repo: PathBuf,
    },
}
#[derive(Default)]
pub struct Control {
    stopped: AtomicBool,
}
impl Control {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    /// Signal only: never acquire a worker lock, wait, or join on the UI thread.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }
    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
}
struct Handle(HANDLE);
// SAFETY: uniquely owned kernel handles have thread-safe close/query semantics;
// they are not COM objects. The job is process-wide and initialized by OnceLock.
unsafe impl Send for Handle {}
// SAFETY: shared job access only assigns children; it never mutates its limits.
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: each wrapper owns exactly one live handle.
        let _ = unsafe { CloseHandle(self.0) };
    }
}
static JOB: OnceLock<Result<Handle, String>> = OnceLock::new();
fn job() -> io::Result<HANDLE> {
    JOB.get_or_init(|| {
        // SAFETY: an unnamed job; the initialized limit structure matches its class.
        unsafe {
            let handle = Handle(CreateJobObjectW(None, PCWSTR::null()).map_err(|e| e.to_string())?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                handle.0,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of_val(&limits) as u32,
            )
            .map_err(|e| e.to_string())?;
            Ok(handle)
        }
    })
    .as_ref()
    .map(|h| h.0)
    .map_err(|e| io::Error::other(e.clone()))
}
fn pipe() -> io::Result<(Handle, Handle)> {
    let (mut read, mut write) = (HANDLE::default(), HANDLE::default());
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        bInheritHandle: TRUE,
        ..Default::default()
    };
    type CreatePipeFn = unsafe extern "system" fn(
        *mut HANDLE,
        *mut HANDLE,
        *const SECURITY_ATTRIBUTES,
        u32,
    ) -> BOOL;
    static CREATE_PIPE: OnceLock<Result<CreatePipeFn, String>> = OnceLock::new();
    let create = CREATE_PIPE
        .get_or_init(|| {
            use windows::{
                core::{w, PCSTR},
                Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
            };
            // SAFETY: kernel32 is already loaded for the process lifetime. Resolve
            // lazily so this feature adds no static CreatePipe import to the exe.
            unsafe {
                let module = GetModuleHandleW(w!("kernel32.dll")).map_err(|e| e.to_string())?;
                let function = GetProcAddress(module, PCSTR(c"CreatePipe".as_ptr().cast()))
                    .ok_or_else(|| "CreatePipe unavailable".to_owned())?;
                // SAFETY: the documented CreatePipe WINAPI signature matches this
                // function type, and the module outlives every spawned Git child.
                Ok(std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    CreatePipeFn,
                >(function))
            }
        })
        .as_ref()
        .map_err(|e| io::Error::other(e.clone()))?;
    // SAFETY: two live output slots, initialized security attributes, private pipe.
    unsafe {
        if !create(&mut read, &mut write, &sa, 0).as_bool() {
            return Err(io::Error::last_os_error());
        }
    }
    Ok((Handle(read), Handle(write)))
}
struct Attributes {
    buffer: Vec<usize>,
    list: LPPROC_THREAD_ATTRIBUTE_LIST,
}
impl Attributes {
    fn new(handles: &[HANDLE], jobs: &[HANDLE]) -> io::Result<Self> {
        let mut bytes = 0;
        // SAFETY: the first call only obtains the allocation size.
        let _ = unsafe {
            InitializeProcThreadAttributeList(
                LPPROC_THREAD_ATTRIBUTE_LIST::default(),
                2,
                0,
                &mut bytes,
            )
        };
        let mut buffer = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(buffer.as_mut_ptr().cast());
        // SAFETY: aligned buffer of the queried size; handle list stays alive until spawn.
        unsafe {
            InitializeProcThreadAttributeList(list, 2, 0, &mut bytes)?;
        }
        let result = Self { buffer, list };
        // SAFETY: list is initialized and handles points to the caller's live slice.
        unsafe {
            UpdateProcThreadAttribute(
                result.list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                Some(handles.as_ptr().cast()),
                size_of_val(handles),
                None,
                None,
            )?;
            UpdateProcThreadAttribute(
                result.list,
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                Some(jobs.as_ptr().cast()),
                size_of_val(jobs),
                None,
                None,
            )?;
        }
        Ok(result)
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the buffer still owns an initialized attribute list.
        unsafe { DeleteProcThreadAttributeList(self.list) };
        let _ = &self.buffer;
    }
}
fn quote(arg: &OsStr, out: &mut Vec<u16>) {
    out.push(b'"' as u16);
    let mut slashes = 0;
    for c in arg.encode_wide() {
        if c == b'\\' as u16 {
            slashes += 1;
            continue;
        }
        if c == b'"' as u16 {
            out.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2 + 1));
        } else {
            out.extend(std::iter::repeat_n(b'\\' as u16, slashes));
        }
        slashes = 0;
        out.push(c);
    }
    out.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2));
    out.push(b'"' as u16);
}
struct Child {
    process: Handle,
    pid: u32,
    finished: bool,
}
impl Child {
    fn kill(&mut self, reason: &'static str, observer: &dyn Fn(Event)) {
        // SAFETY: owned process handle; TerminateProcess is nonblocking.
        if !self.finished && unsafe { TerminateProcess(self.process.0, 1) }.is_ok() {
            observer(Event::Killed {
                pid: self.pid,
                reason,
            });
        }
    }
}
impl Drop for Child {
    fn drop(&mut self) {
        if !self.finished {
            // SAFETY: fail-closed cleanup for every error after successful process creation.
            let _ = unsafe { TerminateProcess(self.process.0, 1) };
        }
    }
}
fn drain(pipe: &Handle, mut consume: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<usize> {
    let mut available = 0;
    // SAFETY: live read handle, no other reader, writable byte-count slot.
    if let Err(e) = unsafe { PeekNamedPipe(pipe.0, None, 0, None, Some(&mut available), None) } {
        if e.code() == ERROR_BROKEN_PIPE.to_hresult() {
            return Ok(0);
        }
        return Err(e.into());
    }
    let mut buffer = [0u8; 16384];
    let mut consumed = 0;
    while available > 0 {
        let size = (available as usize).min(buffer.len());
        let mut read = 0;
        // SAFETY: Peek confirmed these bytes; this worker is the sole reader.
        unsafe {
            ReadFile(pipe.0, Some(&mut buffer[..size]), Some(&mut read), None)?;
        }
        if read == 0 {
            break;
        }
        consume(&buffer[..read as usize])?;
        consumed += read as usize;
        available -= read;
    }
    Ok(consumed)
}

pub(super) fn run(
    exe: &Path,
    args: &[OsString],
    control: &Control,
    timeout: Duration,
    observer: &dyn Fn(Event),
    mut sink: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<String> {
    if control.stopped() {
        return Err(io::Error::from(io::ErrorKind::Interrupted));
    }
    let started = Instant::now();
    let job = job()?;
    let (stdout, out_write) = pipe()?;
    let (stderr, err_write) = pipe()?;
    let (stdin, in_write) = pipe()?;
    let handles = [stdin.0, out_write.0, err_write.0];
    let jobs = [job];
    let attributes = Attributes::new(&handles, &jobs)?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = stdin.0;
    startup.StartupInfo.hStdOutput = out_write.0;
    startup.StartupInfo.hStdError = err_write.0;
    startup.lpAttributeList = attributes.list;
    let image: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let mut command = Vec::new();
    quote(exe.as_os_str(), &mut command);
    for arg in args {
        command.push(b' ' as u16);
        quote(arg, &mut command);
    }
    command.push(0);
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: explicit executable, quoted mutable command, inherited handles are
    // whitelisted. The job is assigned inside CreateProcessW, avoiding a crash
    // gap between creation and AssignProcessToJobObject. Both lists stay live.
    unsafe {
        CreateProcessW(
            PCWSTR(image.as_ptr()),
            PWSTR(command.as_mut_ptr()),
            None,
            None,
            true,
            CREATE_NO_WINDOW | CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT,
            None,
            PCWSTR::null(),
            &startup.StartupInfo,
            &mut info,
        )?;
    }
    let mut child = Child {
        process: Handle(info.hProcess),
        pid: info.dwProcessId,
        finished: false,
    };
    let thread = Handle(info.hThread);
    // SAFETY: child is still suspended and all process/job/thread handles are live.
    unsafe {
        #[cfg(test)]
        {
            let mut member = BOOL::default();
            IsProcessInJob(child.process.0, job, &mut member)?;
            assert!(
                member.as_bool(),
                "Git must already be in our job before ResumeThread"
            );
        }
        if ResumeThread(thread.0) == u32::MAX {
            return Err(windows::core::Error::from_win32().into());
        }
    }
    drop(thread);
    drop(stdin);
    drop(out_write);
    drop(err_write);
    observer(Event::Spawned { pid: child.pid });
    let mut total = 0usize;
    let mut text = Vec::new();
    loop {
        let reason = if control.stopped() {
            Some(("shutdown", io::ErrorKind::Interrupted))
        } else if started.elapsed() >= timeout {
            Some(("timeout", io::ErrorKind::TimedOut))
        } else {
            None
        };
        if let Some((reason, kind)) = reason {
            child.kill(reason, observer);
            return Err(io::Error::new(kind, format!("Git {reason}")));
        }
        let mut take = |bytes: &[u8], is_stdout: bool| -> io::Result<()> {
            total = total.saturating_add(bytes.len());
            if total > OUTPUT_LIMIT {
                return Err(io::Error::other(
                    "Git output exceeds 64 MiB; result discarded",
                ));
            }
            if is_stdout {
                sink(bytes)?;
                text.extend_from_slice(bytes);
            }
            Ok(())
        };
        let received = match drain(&stdout, |b| take(b, true))
            .and_then(|n| drain(&stderr, |b| take(b, false)).map(|m| n + m))
        {
            Ok(n) => n,
            Err(e) => {
                child.kill("output_error", observer);
                return Err(e);
            }
        };
        // SAFETY: the live process handle supports a bounded 5 ms wait on this worker.
        if unsafe { WaitForSingleObject(child.process.0, if received > 0 { 0 } else { 5 }) }
            == WAIT_OBJECT_0
        {
            // Drain bytes written between the preceding drain and process exit.
            drain(&stdout, |b| take(b, true))?;
            drain(&stderr, |b| take(b, false))?;
            let mut code = 0;
            // SAFETY: exited process, live writable DWORD.
            unsafe {
                GetExitCodeProcess(child.process.0, &mut code)?;
            }
            child.finished = true;
            drop(in_write);
            if code != 0 {
                return Err(io::Error::other(format!("Git exit code {code}")));
            }
            return String::from_utf8(text).map_err(io::Error::other);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_quoting_preserves_spaces_quotes_and_trailing_backslash() {
        let mut out = Vec::new();
        quote(OsStr::new("a b\\\"c\\"), &mut out);
        assert_eq!(String::from_utf16(&out).unwrap(), "\"a b\\\\\\\"c\\\\\"");
    }
}
