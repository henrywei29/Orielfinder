//! Local byte pipes. All frames are u32-LE byte count followed by UTF-8.
//! The hub gets the full session name. The client sends PICKER_READY before the request.
use super::*;
use oriel_core::identity::{instance_scope, scoped, CURRENT};
use std::{
    os::windows::ffi::{OsStrExt, OsStringExt},
    time::{Duration, Instant},
};
use windows::Win32::{
    Security::{
        Authorization::*, GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR,
        SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    },
    Storage::FileSystem::*,
    System::{LibraryLoader::GetModuleFileNameW, Pipes::*, Registry::*, Threading::*, IO::*},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
static SEQ: AtomicUsize = AtomicUsize::new(0);
type Deadline = Option<Instant>;

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: this guard owns one valid kernel handle.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct Owner {
    hwnd: HWND,
    thread: u32,
    picker_pid: u32,
}

fn window_process(hwnd: HWND) -> (u32, u32) {
    let mut pid = 0;
    // SAFETY: read-only query, including for a handle that just went away.
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (thread, pid)
}

fn may_activate(owner: HWND, foreground: HWND, parent: HWND, pid: u32, picker_pid: u32) -> bool {
    foreground.is_invalid() || foreground == owner || (pid == picker_pid && parent == owner)
}

impl Owner {
    fn disable(hwnd: HWND, picker_pid: u32) -> Option<Self> {
        let (thread, pid) = window_process(hwnd);
        // SAFETY: never disable another process's HWND or re-enable a pre-disabled window.
        unsafe {
            if thread == 0 || pid != std::process::id() || !IsWindowEnabled(hwnd).as_bool() {
                return None;
            }
            let _ = EnableWindow(hwnd, false);
        }
        Some(Self {
            hwnd,
            thread,
            picker_pid,
        })
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        let owner = self.hwnd;
        if window_process(owner) != (self.thread, std::process::id()) {
            return;
        }
        // SAFETY: enable first even on a broken pipe. WM_ENABLE can re-enter the
        // caller, so recheck both identity and foreground before activating.
        unsafe {
            let _ = EnableWindow(owner, true);
            let front = GetForegroundWindow();
            if window_process(owner) == (self.thread, std::process::id())
                && may_activate(
                    owner,
                    front,
                    GetWindow(front, GW_OWNER).unwrap_or_default(),
                    window_process(front).1,
                    self.picker_pid,
                )
            {
                let _ = SetForegroundWindow(owner);
                let _ = SetActiveWindow(owner);
            }
        }
    }
}

pub(crate) fn proxy_name() -> &'static str {
    if cfg!(target_arch = "x86") {
        CURRENT.filedlg_proxy32_dll_name
    } else {
        CURRENT.filedlg_proxy_dll_name
    }
}

fn repair_if_external(process: Option<&Path>, repair: impl FnOnce()) {
    use oriel_core::identity::{DEV, RELEASE};
    let Some(name) = process.and_then(Path::file_name).and_then(|n| n.to_str()) else {
        return;
    };
    if ![DEV.exe_name, RELEASE.exe_name]
        .iter()
        .any(|exe| name.eq_ignore_ascii_case(exe))
    {
        repair();
    }
}

fn host() -> Result<PathBuf> {
    let module = HMODULE(MODULE.load(Ordering::Acquire) as *mut c_void);
    if module.is_invalid() {
        return Err(E_FAIL.into());
    }
    let mut path = vec![0u16; 32768];
    // SAFETY: DllMain recorded the live module. The slice provides its actual capacity.
    let count = unsafe { GetModuleFileNameW(module, &mut path) } as usize;
    if count == 0 || count >= path.len() {
        return Err(E_FAIL.into());
    }
    let exe = PathBuf::from(OsString::from_wide(&path[..count])).with_file_name(CURRENT.exe_name);
    if !exe.is_file() {
        repair_if_external(std::env::current_exe().ok().as_deref(), || {
            #[cfg(not(test))]
            let _ = self_heal_clsid_under(r"Software\Classes");
        });
        return Err(E_FAIL.into());
    }
    Ok(exe)
}

/// Self-heals owned `CLSID_FileSaveDialog` / `CLSID_FileOpenDialog` `InProcServer32` keys under
/// `HKCU\<classes_subkey>` when the companion `OrielFolder[Dev].exe` has been moved or deleted.
/// Never touches foreign registrations and never recurses.
pub(crate) fn self_heal_clsid_under(classes_subkey: &str) -> bool {
    #[cfg(test)]
    if !classes_subkey
        .get(..r"Software\OrielFolderDevTest\".len())
        .is_some_and(|p| p.eq_ignore_ascii_case(r"Software\OrielFolderDevTest\"))
    {
        return false;
    }
    let mut healed = false;
    for clsid in [CLSID_FILE_SAVE_DIALOG_STR, CLSID_FILE_OPEN_DIALOG_STR] {
        let parent = format!(r"{classes_subkey}\CLSID\{clsid}");
        let leaf = format!(r"{parent}\InProcServer32");
        let leaf_w = HSTRING::from(&leaf);
        let mut hkey = HKEY::default();
        // SAFETY: read-only open under HKCU to inspect ownership and subkey count.
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &leaf_w, 0, KEY_READ, &mut hkey) }
            != ERROR_SUCCESS
        {
            continue;
        }
        let key = RegGuard(hkey);
        let (mut subkeys, mut len, mut kind) = (0u32, 0u32, REG_VALUE_TYPE::default());
        // SAFETY: valid open key and stack output pointers.
        let info_ok = unsafe {
            RegQueryInfoKeyW(
                key.0,
                PWSTR::null(),
                None,
                None,
                Some(&mut subkeys),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
        } == ERROR_SUCCESS;
        if !info_ok || subkeys != 0 {
            continue;
        }
        // SAFETY: probing default value byte length.
        if unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR::null(),
                None,
                Some(&mut kind),
                None,
                Some(&mut len),
            )
        } != ERROR_SUCCESS
            || (kind != REG_SZ && kind != REG_EXPAND_SZ)
            || len == 0
        {
            continue;
        }
        let mut buf = vec![0u8; len as usize];
        // SAFETY: buffer allocated to exact `len` bytes.
        if unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR::null(),
                None,
                Some(&mut kind),
                Some(buf.as_mut_ptr()),
                Some(&mut len),
            )
        } != ERROR_SUCCESS
        {
            continue;
        }
        buf.truncate(len as usize);
        let units: Vec<u16> = buf
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .take_while(|&u| u != 0)
            .collect();
        let val = PathBuf::from(OsString::from_wide(&units));
        let is_ours = val.is_absolute()
            && val
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case(proxy_name()));
        drop(key);
        if !is_ours {
            continue;
        }
        // SAFETY: leaf key verified owned by this identity and has 0 subkeys.
        if unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &leaf_w) } == ERROR_SUCCESS {
            healed = true;
            let parent_w = HSTRING::from(&parent);
            let mut ph = HKEY::default();
            // SAFETY: check whether parent CLSID key is now completely empty before deleting it.
            if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &parent_w, 0, KEY_READ, &mut ph) }
                == ERROR_SUCCESS
            {
                let pkey = RegGuard(ph);
                let (mut ps, mut pv) = (0u32, 0u32);
                let empty = unsafe {
                    RegQueryInfoKeyW(
                        pkey.0,
                        PWSTR::null(),
                        None,
                        None,
                        Some(&mut ps),
                        None,
                        None,
                        Some(&mut pv),
                        None,
                        None,
                        None,
                        None,
                    )
                } == ERROR_SUCCESS
                    && ps == 0
                    && pv == 0;
                drop(pkey);
                if empty {
                    // SAFETY: parent `{CLSID}` key has 0 subkeys and 0 values.
                    let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &parent_w) };
                }
            }
        }
    }
    healed
}

struct RegGuard(HKEY);
impl Drop for RegGuard {
    fn drop(&mut self) {
        // SAFETY: handle owned by RegGuard is closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn user_acl() -> Result<HSTRING> {
    let mut token = HANDLE::default();
    // SAFETY: query our own process and take ownership of the returned handle.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)? };
    let token = Handle(token);
    let mut len = 0;
    // SAFETY: query the required size, then allocate aligned TOKEN_USER storage.
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut len) };
    if (len as usize) < size_of::<TOKEN_USER>() {
        return Err(E_FAIL.into());
    }
    let mut data = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: TOKEN_USER and its SID live in data through conversion. LocalFree owns the text.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(data.as_mut_ptr().cast()),
            len,
            &mut len,
        )?;
        let user = &*data.as_ptr().cast::<TOKEN_USER>();
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let sid = text.to_string();
        let _ = LocalFree(HLOCAL(text.0.cast()));
        Ok(HSTRING::from(format!(
            "D:P(A;;GA;;;{})",
            sid.map_err(|_| E_FAIL)?
        )))
    }
}

fn server(name: &str) -> Result<Handle> {
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: CreateNamedPipeW copies the user-only descriptor before LocalFree.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &user_acl()?,
            SDDL_REVISION_1,
            &mut sd,
            None,
        )?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: FALSE,
        };
        let handle = CreateNamedPipeW(
            &HSTRING::from(name),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            65536,
            65536,
            0,
            Some(&sa),
        );
        let _ = LocalFree(HLOCAL(sd.0));
        if handle.is_invalid() {
            return Err(E_FAIL.into());
        }
        Ok(Handle(handle))
    }
}

fn wait(event: HANDLE, deadline: Deadline) -> Result<()> {
    loop {
        let ms = match deadline {
            Some(end) => end
                .checked_duration_since(Instant::now())
                .ok_or(ERROR_TIMEOUT.to_hresult())?
                .as_millis() as u32,
            None => INFINITE,
        };
        // SAFETY: event and MSG storage remain live while dispatching on the calling STA.
        unsafe {
            let result =
                MsgWaitForMultipleObjectsEx(Some(&[event]), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            if result == WAIT_OBJECT_0 {
                return Ok(());
            }
            if result == WAIT_TIMEOUT {
                return Err(ERROR_TIMEOUT.to_hresult().into());
            }
            if result.0 != WAIT_OBJECT_0.0 + 1 {
                return Err(E_FAIL.into());
            }
            let mut msg = MSG::default();
            for _ in 0..32 {
                if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    break;
                }
                if msg.message == WM_QUIT {
                    PostQuitMessage(msg.wParam.0 as i32);
                    return Err(E_ABORT.into());
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

fn operation(
    pipe: HANDLE,
    end: Deadline,
    start: impl FnOnce(*mut OVERLAPPED) -> Result<()>,
) -> Result<usize> {
    // SAFETY: fresh manual-reset event per operation, not inherited.
    let event = Handle(unsafe { CreateEventW(None, true, false, None) }?);
    let mut ov = OVERLAPPED {
        hEvent: event.0,
        ..Default::default()
    };
    let mut count = 0;
    match start(&mut ov) {
        Ok(()) => {}
        Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
            if let Err(e) = wait(event.0, end) {
                // SAFETY: cancel and drain before releasing OVERLAPPED or the caller's buffer.
                unsafe {
                    let _ = CancelIoEx(pipe, Some(&ov));
                    let _ = GetOverlappedResult(pipe, &ov, &mut count, true);
                }
                return Err(e);
            }
        }
        Err(e) => return Err(e),
    }
    // SAFETY: completion was synchronous or signalled for this precise operation.
    unsafe { GetOverlappedResult(pipe, &ov, &mut count, false) }?;
    Ok(count as usize)
}
fn connect(pipe: HANDLE, end: Deadline) -> Result<()> {
    // SAFETY: operation keeps OVERLAPPED and the event alive to completion.
    match operation(pipe, end, |ov| unsafe { ConnectNamedPipe(pipe, Some(ov)) }) {
        Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => Ok(()),
        other => other.map(|_| ()),
    }
}
fn send(pipe: HANDLE, data: &[u8], end: Deadline) -> Result<()> {
    if data.len() > MAX_FRAME {
        return Err(E_INVALIDARG.into());
    }
    let size = (data.len() as u32).to_le_bytes();
    for mut bytes in [size.as_slice(), data] {
        while !bytes.is_empty() {
            // SAFETY: the slice is borrowed through completion, bounded by MAX_FRAME.
            let n = operation(pipe, end, |ov| unsafe {
                WriteFile(pipe, Some(bytes), None, Some(ov))
            })?;
            if n == 0 {
                return Err(E_FAIL.into());
            }
            bytes = &bytes[n..];
        }
    }
    Ok(())
}
fn read(pipe: HANDLE, mut bytes: &mut [u8], end: Deadline) -> Result<()> {
    while !bytes.is_empty() {
        // SAFETY: exclusive output slice lives until completion and is bounded by MAX_FRAME.
        let n = operation(pipe, end, |ov| unsafe {
            ReadFile(pipe, Some(bytes), None, Some(ov))
        })?;
        if n == 0 {
            return Err(E_FAIL.into());
        }
        bytes = &mut bytes[n..];
    }
    Ok(())
}
fn receive(pipe: HANDLE) -> Result<Vec<u8>> {
    let mut len = [0; 4];
    read(pipe, &mut len, None)?;
    let size = u32::from_le_bytes(len) as usize;
    if size == 0 || size > MAX_FRAME {
        return Err(E_INVALIDARG.into());
    }
    let mut bytes = vec![0; size];
    read(pipe, &mut bytes, None)?;
    Ok(bytes)
}

fn launch(exe: &Path, name: &str) -> Result<u32> {
    let mut cmd: Vec<_> = std::iter::once(34)
        .chain(exe.as_os_str().encode_wide())
        .chain(format!("\" --file-dialog-picker \"{name}\"\0").encode_utf16())
        .collect();
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: absolute application path, writable terminated command, no inherited handles.
    unsafe {
        CreateProcessW(
            &HSTRING::from(exe.as_os_str()),
            PWSTR(cmd.as_mut_ptr()),
            None,
            None,
            false,
            CREATE_NO_WINDOW,
            None,
            None,
            &startup,
            &mut info,
        )
    }?;
    let _thread = Handle(info.hThread);
    let _process = Handle(info.hProcess);
    Ok(info.dwProcessId)
}
fn notify(exe: &Path, base: &str, name: &str, end: Deadline) -> Result<u32> {
    let hub = HSTRING::from(format!("{base}.hub"));
    // SAFETY: local name and anonymous impersonation level. The result is uniquely owned.
    let pipe = match unsafe {
        CreateFileW(
            &hub,
            GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
            None,
        )
    } {
        Ok(h) => Handle(h),
        Err(e)
            if e.code() == ERROR_FILE_NOT_FOUND.to_hresult()
                || e.code() == ERROR_PIPE_BUSY.to_hresult() =>
        {
            return launch(exe, name)
        }
        Err(e) => return Err(e),
    };
    let mut pid = 0;
    let mut path = vec![0; 32768];
    let mut count = path.len() as u32;
    // SAFETY: handles are live and output capacity is measured in UTF-16 units.
    unsafe {
        GetNamedPipeServerProcessId(pipe.0, &mut pid)?;
        let process = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?);
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut count,
        )?;
    }
    if !OsString::from_wide(&path[..count as usize]).eq_ignore_ascii_case(exe.as_os_str()) {
        return Err(E_ACCESSDENIED.into());
    }
    send(pipe.0, name.as_bytes(), end)?;
    Ok(pid)
}

fn verify_client(pipe: HANDLE, expected: u32) -> Result<()> {
    let mut pid = 0;
    // SAFETY: the connected pipe stays live and the output is writable.
    unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) }?;
    if pid != expected {
        return Err(E_ACCESSDENIED.into());
    }
    Ok(())
}

pub(super) fn run(req: &PickerRequest) -> Result<PickerResponse> {
    let exe = host()?;
    let base = format!(
        r"\\.\pipe\{}",
        scoped(CURRENT.filedlg_pipe_name, instance_scope().as_deref())
    );
    let name = format!(
        "{base}.{}.{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let pipe = server(&name)?;
    let end = Some(Instant::now() + Duration::from_millis(1500));
    let pid = notify(&exe, &base, &name, end)?;
    connect(pipe.0, end)?;
    verify_client(pipe.0, pid)?;
    let mut ready = [0];
    read(pipe.0, &mut ready, end)?;
    if ready != [PICKER_READY] {
        return Err(E_INVALIDARG.into());
    }
    // SAFETY: the verified pipe client needs foreground permission even when
    // the caller provided no owner or the browser already disabled it.
    unsafe {
        let _ = AllowSetForegroundWindow(pid);
    }
    let owner = Owner::disable(HWND(req.owner_hwnd as *mut c_void), pid);
    send(pipe.0, req.to_json_string().as_bytes(), end)?;
    let bytes = receive(pipe.0);
    // The picker watches for pipe closure as acknowledgement of this handoff.
    drop(owner);
    drop(pipe);
    let bytes = bytes?;
    PickerResponse::from_json_str(std::str::from_utf8(&bytes).map_err(|_| E_INVALIDARG)?)
        .map_err(|_| E_INVALIDARG.into())
}

#[cfg(test)]
mod tests;
