use super::section::owned;
use crate::thumbs::pipe::OwnedHandle;
use oriel_preview::pdf::{
    Frame, Message, CONTROL_TIMEOUT, EXPORT_TIMEOUT, OPEN_TIMEOUT, PAGE_TIMEOUT,
};
use std::{
    io::{self, Read, Write},
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::Arc,
    time::Instant,
};
use windows::{
    core::{Error, Result, PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        Security::{Authorization::*, *},
        Storage::FileSystem::*,
        System::{Com::CoCreateGuid, JobObjects::*, Pipes::*, Threading::*, IO::*},
    },
};

const SE_GROUP_INTEGRITY: u32 = 0x20;
pub(super) const LOW_RID: u32 = 4096;
pub(super) const MEDIUM_RID: u32 = 8192;

fn raw(h: &OwnedHandle) -> HANDLE {
    h.raw()
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

pub(super) fn event(manual: bool) -> io::Result<OwnedHandle> {
    // SAFETY: creates an unnamed, initially unsignaled event.
    Ok(owned(unsafe {
        CreateEventW(None, manual, false, PCWSTR::null())?
    }))
}

pub(super) fn signal(handle: &OwnedHandle) {
    // SAFETY: borrowed event remains live.
    let _ = unsafe { SetEvent(raw(handle)) };
}

pub(super) fn wait(handles: &[HANDLE], millis: u32) -> WAIT_EVENT {
    // SAFETY: call sites hold all referenced handles throughout the wait.
    unsafe { WaitForMultipleObjects(handles, false, millis) }
}

fn pipe_pair() -> Result<(OwnedHandle, OwnedHandle)> {
    // SAFETY: CoCreateGuid supplies a unique per-spawn pipe name.
    let nonce = unsafe { CoCreateGuid()? }.to_u128();
    let name = format!(
        r"\\.\pipe\oriel-pdfhost-{}-{nonce:032x}",
        std::process::id()
    );
    let name: Vec<_> = name.encode_utf16().chain([0]).collect();
    let name = PCWSTR(name.as_ptr());
    let server = current_user_pipe(
        name,
        PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
        NAMED_PIPE_MODE(0),
        65536,
    )?;
    // SAFETY: The name is live. The child gets only the connected client end.
    unsafe {
        let client = owned(CreateFileW(
            name,
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_MODE(0),
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )?);
        // A client connected before ConnectNamedPipe. Read/write are already valid
        // in this state, so no outstanding connection operation is necessary.
        Ok((server, client))
    }
}

pub(super) struct Spawned {
    pub connection: Connection,
    pub job: OwnedHandle,
    pub pid: u32,
}

fn job() -> Result<OwnedHandle> {
    // SAFETY: new job is privately owned and the limit structure matches the information class.
    unsafe {
        let job = owned(CreateJobObjectW(None, PCWSTR::null())?);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
            | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_JOB_MEMORY;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        limits.JobMemoryLimit = 1024 * 1024 * 1024;
        SetInformationJobObject(
            raw(&job),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        )?;
        Ok(job)
    }
}

pub(super) fn spawn(
    exe: &Path,
    quit: Arc<OwnedHandle>,
    allow_test: bool,
    medium: bool,
) -> io::Result<Spawned> {
    let low = if medium {
        if integrity_rid(&token(TOKEN_QUERY)?)? != MEDIUM_RID {
            return Err(io::Error::other(
                "PDF host fallback requires a medium-integrity parent",
            ));
        }
        None
    } else {
        Some(low_token().map_err(|error| io::Error::other(LowLaunch(error)))?)
    };
    let (pipe, client) = pipe_pair()?;
    let client = inherited(&client, 0, DUPLICATE_SAME_ACCESS)?;
    let stop = inherited(&quit, SYNCHRONIZE.0, DUPLICATE_HANDLE_OPTIONS(0))?;
    // SAFETY: the new real handle to the parent process carries only SYNCHRONIZE.
    let parent = owned(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, true, std::process::id())? });
    let handles = [raw(&client), raw(&stop), raw(&parent)];
    let job = job()?;
    // The child joins the kill-on-close job inside CreateProcess (JOB_LIST), so a parent
    // that dies at any point after creation takes the child with it. Assigning after a
    // suspended creation left a window where the child stayed suspended forever.
    let jobs = [raw(&job)];
    let attrs = Attributes::new(&handles, &jobs)?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.lpAttributeList = attrs.list;
    let image = wide(exe);
    let mut command = std::ffi::OsString::from("\"");
    command.push(exe);
    command.push(format!(
        "\" {} {} {}",
        handles[0].0 as usize, handles[1].0 as usize, handles[2].0 as usize
    ));
    if allow_test {
        command.push(" --allow-test-commands");
    }
    let mut command = wide(Path::new(&command));
    let done = event(true)?;
    let flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_NO_WINDOW;
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: live buffers, initialized handle whitelist and job list. The child is
    // created inside the configured job and stays suspended until resumed below.
    // Creation is on the IO thread.
    unsafe {
        if let Some(low) = low.as_ref() {
            CreateProcessAsUserW(
                raw(low),
                PCWSTR(image.as_ptr()),
                PWSTR(command.as_mut_ptr()),
                None,
                None,
                true,
                flags,
                None,
                PCWSTR::null(),
                &startup.StartupInfo,
                &mut info,
            )
            .map_err(|error| io::Error::other(LowLaunch(error.to_string())))?;
        } else {
            CreateProcessW(
                PCWSTR(image.as_ptr()),
                PWSTR(command.as_mut_ptr()),
                None,
                None,
                true,
                flags,
                None,
                PCWSTR::null(),
                &startup.StartupInfo,
                &mut info,
            )?;
        }
        let process = owned(info.hProcess);
        let thread = owned(info.hThread);
        debug_assert!(in_job(&job, &process), "PDF host created outside its job");
        #[cfg(test)]
        job_list_tests::pause_before_resume(info.dwProcessId);
        let result = if ResumeThread(raw(&thread)) == u32::MAX {
            Err(Error::from_win32())
        } else {
            Ok(())
        };
        if let Err(error) = result {
            let _ = TerminateProcess(raw(&process), 1);
            return Err(error.into());
        }
        Ok(Spawned {
            connection: Connection {
                pipe,
                process,
                quit,
                done,
                deadline: Instant::now() + CONTROL_TIMEOUT,
            },
            job,
            pid: info.dwProcessId,
        })
    }
}

#[derive(Debug)]
pub(super) struct LowLaunch(String);

impl std::fmt::Display for LowLaunch {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(out)
    }
}
impl std::error::Error for LowLaunch {}

pub(super) struct Connection {
    pipe: OwnedHandle,
    process: OwnedHandle,
    quit: Arc<OwnedHandle>,
    done: OwnedHandle,
    deadline: Instant,
}

impl Connection {
    pub(super) fn process(&self) -> HANDLE {
        raw(&self.process)
    }

    pub(super) fn duplicate(&self, section: HANDLE, rights: u32) -> io::Result<u64> {
        // SAFETY: live parent section and child process. Only the child owns the new handle.
        unsafe {
            let mut remote = HANDLE::default();
            DuplicateHandle(
                GetCurrentProcess(),
                section,
                self.process(),
                &mut remote,
                rights,
                false,
                DUPLICATE_HANDLE_OPTIONS(0),
            )?;
            Ok(remote.0 as usize as u64)
        }
    }

    pub(super) fn exchange(&mut self, req_id: u64, message: Message) -> io::Result<Message> {
        self.deadline = Instant::now()
            + match message {
                Message::Open { .. } => OPEN_TIMEOUT,
                Message::Render { .. } | Message::Text { .. } => PAGE_TIMEOUT,
                Message::ExportOpen { .. }
                | Message::ExportImage { .. }
                | Message::ExportAnnotate { .. }
                | Message::ExportRender { .. }
                | Message::ExportReplace { .. }
                | Message::ExportFlatten { .. }
                | Message::ExportSave { .. }
                | Message::ExportRead { .. } => EXPORT_TIMEOUT,
                _ => CONTROL_TIMEOUT,
            };
        Frame { req_id, message }.write_to(&mut *self)?;
        let reply = Frame::read_from(&mut *self)?;
        if reply.req_id != req_id {
            return Err(io::Error::other("wrong PDF host reply ID"));
        }
        Ok(reply.message)
    }

    fn transfer(
        &self,
        start: impl FnOnce(HANDLE, &mut OVERLAPPED) -> Result<()>,
    ) -> io::Result<usize> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(self.timeout());
        }
        let pipe = raw(&self.pipe);
        let done = raw(&self.done);
        let mut op = OVERLAPPED {
            hEvent: done,
            ..Default::default()
        };
        let mut transferred = 0;
        // SAFETY: this reusable event has no pending operation when transfer starts.
        unsafe {
            ResetEvent(done)?;
        }
        if let Err(error) = start(pipe, &mut op) {
            if error.code() != ERROR_IO_PENDING.to_hresult() {
                return Err(error.into());
            }
            let millis = remaining.as_nanos().div_ceil(1_000_000) as u32;
            let ready = wait(&[raw(&self.quit), self.process(), done], millis);
            if ready.0 != WAIT_OBJECT_0.0 + 2 {
                let timed_out = (ready == WAIT_TIMEOUT).then(|| self.timeout());
                // SAFETY: cancel only our operation, then drain it before the caller's
                // buffer and OVERLAPPED can go out of scope.
                unsafe {
                    let _ = CancelIoEx(pipe, Some(&op));
                    let _ = GetOverlappedResult(pipe, &op, &mut transferred, true);
                }
                if let Some(error) = timed_out {
                    return Err(error);
                }
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "PDF host stopped",
                ));
            }
        }
        // SAFETY: the operation completed synchronously or its event was signaled.
        unsafe {
            GetOverlappedResult(pipe, &op, &mut transferred, false)?;
        }
        Ok(transferred as usize)
    }

    fn timeout(&self) -> io::Error {
        // SAFETY: this handle retains the child created for this connection.
        let _ = unsafe { TerminateProcess(self.process(), 1) };
        io::Error::new(
            io::ErrorKind::TimedOut,
            "PDF host exchange deadline expired",
        )
    }
}

pub(super) fn kill_job(job: &OwnedHandle) -> io::Result<()> {
    // SAFETY: only the process-owned PDF host job is passed here.
    unsafe { TerminateJobObject(raw(job), 1).map_err(Into::into) }
}

impl Read for Connection {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.transfer(|pipe, op| {
            // SAFETY: transfer reaps completion before returning the caller's buffer.
            unsafe { ReadFile(pipe, Some(buf), None, Some(op)) }
        })
    }
}

impl Write for Connection {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.transfer(|pipe, op| {
            // SAFETY: transfer reaps completion before returning the caller's buffer.
            unsafe { WriteFile(pipe, Some(buf), None, Some(op)) }
        })
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn inherited(
    handle: &OwnedHandle,
    access: u32,
    options: DUPLICATE_HANDLE_OPTIONS,
) -> Result<OwnedHandle> {
    // SAFETY: the handle belongs to this process and the duplicate has independent ownership.
    unsafe {
        let current = GetCurrentProcess();
        let mut duplicate = HANDLE::default();
        DuplicateHandle(
            current,
            raw(handle),
            current,
            &mut duplicate,
            access,
            true,
            options,
        )?;
        Ok(owned(duplicate))
    }
}

fn token(access: TOKEN_ACCESS_MASK) -> Result<OwnedHandle> {
    // SAFETY: OpenProcessToken initializes a uniquely owned output handle on success.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), access, &mut token)?;
        Ok(owned(token))
    }
}

fn token_info(token: &OwnedHandle, class: TOKEN_INFORMATION_CLASS) -> Result<Vec<usize>> {
    let mut size = 0;
    // SAFETY: the first call asks for the size, then aligned storage holds the output and SID.
    unsafe {
        let sizing = GetTokenInformation(raw(token), class, None, 0, &mut size);
        if size == 0 {
            sizing?;
            return Err(Error::from_win32());
        }
        let mut data = vec![0_usize; (size as usize).div_ceil(size_of::<usize>())];
        GetTokenInformation(
            raw(token),
            class,
            Some(data.as_mut_ptr().cast()),
            size,
            &mut size,
        )?;
        Ok(data)
    }
}

fn integrity_rid(token: &OwnedHandle) -> Result<u32> {
    let info = token_info(token, TokenIntegrityLevel)?;
    // SAFETY: GetTokenInformation returned a mandatory label and SID in the aligned buffer.
    unsafe {
        let sid = (*info.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let last = u32::from(*GetSidSubAuthorityCount(sid)) - 1;
        Ok(*GetSidSubAuthority(sid, last))
    }
}

struct Local(HLOCAL);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: the conversion API allocated this object with LocalAlloc.
        let _ = unsafe { LocalFree(self.0) };
    }
}

fn user_pipe_descriptor() -> Result<Local> {
    let info = token_info(&token(TOKEN_QUERY)?, TokenUser)?;
    // SAFETY: the token buffer and converted string stay live until the descriptor is built.
    unsafe {
        let sid = (*info.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let mut sid_text = PWSTR::null();
        ConvertSidToStringSidW(sid, &mut sid_text)?;
        let _sid_text = Local(HLOCAL(sid_text.0.cast()));
        let dacl = format!("D:P(A;;GA;;;{})", sid_text.to_string()?);
        let dacl: Vec<_> = dacl.encode_utf16().chain([0]).collect();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(dacl.as_ptr()),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )?;
        Ok(Local(HLOCAL(descriptor.0)))
    }
}

pub(crate) fn current_user_pipe(
    name: PCWSTR,
    access: FILE_FLAGS_AND_ATTRIBUTES,
    mode: NAMED_PIPE_MODE,
    buffer: u32,
) -> Result<OwnedHandle> {
    let descriptor = user_pipe_descriptor()?;
    let security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0 .0,
        bInheritHandle: false.into(),
    };
    // SAFETY: The caller borrows a live name and the security descriptor outlives this call.
    let pipe = unsafe {
        CreateNamedPipeW(
            name,
            access | FILE_FLAG_FIRST_PIPE_INSTANCE,
            mode | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            buffer,
            buffer,
            0,
            Some(&security),
        )
    };
    if pipe == INVALID_HANDLE_VALUE {
        return Err(Error::from_win32());
    }
    Ok(owned(pipe))
}

fn low_token() -> std::result::Result<OwnedHandle, String> {
    let current = token(TOKEN_DUPLICATE).map_err(|e| format!("OpenProcessToken: {e}"))?;
    // SAFETY: the SID storage is aligned and lives through SetTokenInformation.
    unsafe {
        let mut low = HANDLE::default();
        DuplicateTokenEx(
            raw(&current),
            TOKEN_ASSIGN_PRIMARY | TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut low,
        )
        .map_err(|e| format!("DuplicateTokenEx: {e}"))?;
        let low = owned(low);
        let mut sid = [0_u32; (SECURITY_MAX_SID_SIZE as usize).div_ceil(4)];
        let mut sid_len = size_of_val(&sid) as u32;
        let sid = PSID(sid.as_mut_ptr().cast());
        CreateWellKnownSid(WinLowLabelSid, PSID::default(), sid, &mut sid_len)
            .map_err(|e| format!("CreateWellKnownSid: {e}"))?;
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: sid,
                Attributes: SE_GROUP_INTEGRITY,
            },
        };
        SetTokenInformation(
            raw(&low),
            TokenIntegrityLevel,
            (&label as *const TOKEN_MANDATORY_LABEL).cast(),
            size_of::<TOKEN_MANDATORY_LABEL>() as u32 + sid_len,
        )
        .map_err(|e| format!("SetTokenInformation(TokenIntegrityLevel): {e}"))?;
        Ok(low)
    }
}

struct Attributes {
    list: LPPROC_THREAD_ATTRIBUTE_LIST,
    _storage: Vec<usize>,
}

/// The process belongs to the job (checked in debug builds right after creation).
fn in_job(job: &OwnedHandle, process: &OwnedHandle) -> bool {
    let mut member = BOOL::default();
    // SAFETY: both handles are live; the out value is a local BOOL.
    unsafe { IsProcessInJob(raw(process), raw(job), &mut member) }.is_ok() && member.as_bool()
}

impl Attributes {
    fn new(handles: &[HANDLE], jobs: &[HANDLE]) -> Result<Self> {
        // SAFETY: aligned storage is pinned by its Vec allocation; the handle and job
        // slices live through CreateProcess at the caller.
        unsafe {
            let mut size = 0;
            let _ = InitializeProcThreadAttributeList(
                LPPROC_THREAD_ATTRIBUTE_LIST::default(),
                2,
                0,
                &mut size,
            );
            let mut storage = vec![0_usize; size.div_ceil(size_of::<usize>())];
            let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast());
            InitializeProcThreadAttributeList(list, 2, 0, &mut size)?;
            let attrs = Self {
                list,
                _storage: storage,
            };
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                Some(handles.as_ptr().cast()),
                size_of_val(handles),
                None,
                None,
            )?;
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                Some(jobs.as_ptr().cast()),
                size_of_val(jobs),
                None,
                None,
            )?;
            Ok(attrs)
        }
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: this initialized list is backed by live storage until Drop returns.
        unsafe { DeleteProcThreadAttributeList(self.list) };
    }
}

#[cfg(test)]
mod job_list_tests {
    use super::*;

    const HELPER: &str = "ORIEL_TEST_SUSPENDED_PDF_PARENT";

    pub(super) fn pause_before_resume(pid: u32) {
        if std::env::var_os(HELPER).is_some() {
            println!("suspended-pdf={pid}");
            io::stdout().flush().unwrap();
            // A broken test driver must not strand the helper indefinitely.
            std::thread::sleep(std::time::Duration::from_secs(10));
            panic!("parent termination timed out");
        }
    }

    #[test]
    fn suspended_pdf_dies_when_helper_is_terminated_before_resume() {
        use std::{
            io::{BufRead, BufReader},
            os::windows::io::AsRawHandle,
            process::{Command, Stdio},
        };
        let exe = std::env::current_exe().unwrap();
        let profile = exe.parent().unwrap().parent().unwrap();
        let host = profile
            .with_file_name("release")
            .join("OrielFolderDev.PdfHost.exe");
        if std::env::var_os(HELPER).is_some() {
            let _child = spawn(&host, Arc::new(event(true).unwrap()), false, false).unwrap();
            panic!("unexpected resume");
        }
        assert!(
            host.is_file(),
            "build the Dev PdfHost with tools/build-dev.ps1 first"
        );
        let mut parent = Command::new(&exe)
            .args([
                "suspended_pdf_dies_when_helper_is_terminated_before_resume",
                "--nocapture",
            ])
            .env(HELPER, "1")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = BufReader::new(parent.stdout.take().unwrap())
            .lines()
            .map_while(io::Result::ok)
            .find_map(|s| s.split_once("suspended-pdf=")?.1.trim().parse::<u32>().ok())
            .expect("helper did not reach ResumeThread");
        let helper = HANDLE(parent.as_raw_handle());
        // SAFETY: verify both images on live handles. Terminate only our helper,
        // keep the suspended process handle open across the parent's death.
        unsafe {
            let child = owned(
                OpenProcess(
                    PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    pid,
                )
                .unwrap(),
            );
            for (handle, expected) in [(helper, &exe), (raw(&child), &host)] {
                let mut buf = [0u16; 32768];
                let mut len = buf.len() as u32;
                QueryFullProcessImageNameW(
                    handle,
                    PROCESS_NAME_WIN32,
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                )
                .unwrap();
                assert_eq!(
                    Path::new(&String::from_utf16_lossy(&buf[..len as usize])),
                    expected
                );
            }
            assert_eq!(WaitForSingleObject(raw(&child), 0), WAIT_TIMEOUT);
            TerminateProcess(helper, 17).unwrap();
            assert_eq!(WaitForSingleObject(raw(&child), 2000), WAIT_OBJECT_0);
        }
        assert_eq!(parent.wait().unwrap().code(), Some(17));
    }

    /// M9.13 regression (PdfHost orphans): a host created suspended is already inside its
    /// kill-on-close job, so the parent going away (its job handle closing) ends the child
    /// even if it never ran. Before, the child joined the job only after creation and a
    /// parent that died in between left it suspended forever, locking the executable.
    #[test]
    fn suspended_child_is_in_the_job_and_dies_with_the_job_handle() {
        let job = job().unwrap();
        let marker = inherited(&event(true).unwrap(), 0, DUPLICATE_SAME_ACCESS).unwrap();
        let handles = [raw(&marker)];
        let jobs = [raw(&job)];
        let attrs = Attributes::new(&handles, &jobs).unwrap();
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.lpAttributeList = attrs.list;
        // The child never runs: any executable works, this test binary is at hand.
        let exe = std::env::current_exe().unwrap();
        let image = wide(&exe);
        let mut command = wide(Path::new(&format!("\"{}\" --list", exe.display())));
        let mut info = PROCESS_INFORMATION::default();
        // SAFETY: live buffers, handle whitelist and job list; the returned handles are owned.
        unsafe {
            CreateProcessW(
                PCWSTR(image.as_ptr()),
                PWSTR(command.as_mut_ptr()),
                None,
                None,
                true,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_NO_WINDOW,
                None,
                PCWSTR::null(),
                &startup.StartupInfo,
                &mut info,
            )
            .unwrap();
        }
        let process = owned(info.hProcess);
        let _thread = owned(info.hThread);
        assert!(in_job(&job, &process), "created outside the job");
        drop(job);
        // SAFETY: live process handle.
        let wait = unsafe { WaitForSingleObject(raw(&process), 5000) };
        assert_eq!(wait, WAIT_OBJECT_0, "suspended child outlived its job");
    }
}
