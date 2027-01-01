//! Stage A byte pipes. All blocking operations stay off the main window thread.
use super::{caller::Caller, *};
use oriel_core::{
    file_dialog::{MAX_FRAME, PICKER_READY},
    identity::{instance_scope, scoped},
};
use std::{
    fs::File,
    io::{Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
};
use windows::Win32::{
    Security::{
        Authorization::*, GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR,
        SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    },
    Storage::FileSystem::*,
    System::{
        Pipes::*,
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

pub(super) fn valid_name(name: &str) -> bool {
    name.len() <= 512
        && name
            .strip_prefix(r"\\.\pipe\")
            .is_some_and(|s| !s.is_empty() && !s.contains(['\0', '\\', '/']))
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid picker frame")
}
pub(super) fn read_frame(input: &mut impl Read, limit: usize) -> io::Result<String> {
    let mut header = [0; 4];
    input.read_exact(&mut header)?;
    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > limit {
        return Err(invalid());
    }
    let mut bytes = vec![0; len];
    input.read_exact(&mut bytes)?;
    String::from_utf8(bytes).map_err(|_| invalid())
}
pub(super) fn write_frame(out: &mut impl Write, text: &str) -> io::Result<()> {
    if text.is_empty() || text.len() > MAX_FRAME {
        return Err(invalid());
    }
    out.write_all(&(text.len() as u32).to_le_bytes())?;
    out.write_all(text.as_bytes())
}

pub(super) fn serve_session_pipe(name: &str) -> io::Result<()> {
    if !valid_name(name) {
        return Err(invalid());
    }
    let caller = Caller::connect(name)?;
    answer(&caller, |request, reply| {
        super::show(request, &caller, reply)
    })
}

pub(super) type Reply<'a> = dyn FnMut(PickerResponse) -> io::Result<()> + 'a;

/// Returns when the caller has read the answer.
pub(super) fn answer(
    mut caller: &Caller,
    show: impl FnOnce(PickerRequest, &mut Reply<'_>) -> io::Result<()>,
) -> io::Result<()> {
    match exchange(&mut caller, show) {
        // The program was closed, so nobody waits for the answer.
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        answered => answered,
    }
}

pub(super) fn exchange(
    pipe: &mut (impl Read + Write),
    show: impl FnOnce(PickerRequest, &mut Reply<'_>) -> io::Result<()>,
) -> io::Result<()> {
    pipe.write_all(&[PICKER_READY])?;
    let request =
        PickerRequest::from_json_str(&read_frame(pipe, MAX_FRAME)?).map_err(|_| invalid())?;
    let fallback = PickerResponse::FallbackToNative {
        folder: request.initial_folder.clone(),
        file_name: request.initial_file_name.clone(),
        file_type_index: request.file_type_index.max(1),
    };
    // The proxy re-enables its owner as soon as it receives this frame. Send it
    // while the picker is alive. Never append a fallback to a partial frame.
    let mut sent = false;
    let result = show(request, &mut |response| {
        sent = true;
        write_frame(pipe, &response.to_json_string())?;
        pipe.flush()
    });
    if sent {
        return result;
    }
    write_frame(pipe, &fallback.to_json_string())?;
    pipe.flush()
}

fn user_acl() -> Result<HSTRING> {
    let mut raw = HANDLE::default();
    let mut size = 0;
    // SAFETY: acquire a query-only token for this process and give it one owner.
    let token = unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw)?;
        OwnedHandle::from_raw_handle(raw.0)
    };
    let handle = HANDLE(token.as_raw_handle());
    // SAFETY: first call only requests the required byte count.
    let _ = unsafe { GetTokenInformation(handle, TokenUser, None, 0, &mut size) };
    if (size as usize) < size_of::<TOKEN_USER>() {
        return Err(E_FAIL.into());
    }
    let mut data = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: aligned storage contains TOKEN_USER and SID until conversion. LocalFree owns the returned string.
    unsafe {
        GetTokenInformation(
            handle,
            TokenUser,
            Some(data.as_mut_ptr().cast()),
            size,
            &mut size,
        )?;
        let user = &*data.as_ptr().cast::<TOKEN_USER>();
        let mut sid = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut sid)?;
        let value = sid.to_string();
        let _ = LocalFree(HLOCAL(sid.0.cast()));
        Ok(HSTRING::from(format!(
            "D:P(A;;GA;;;{})",
            value.map_err(|_| E_FAIL)?
        )))
    }
}

fn listen() -> Result<()> {
    let base = scoped(CURRENT.filedlg_pipe_name, instance_scope().as_deref());
    let name = HSTRING::from(format!(r"\\.\pipe\{base}.hub"));
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the DACL is copied on creation. Only local clients with the process user's SID may write.
    let file = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &user_acl()?,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )?;
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: FALSE,
        };
        let h = CreateNamedPipeW(
            &name,
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            1024,
            0,
            Some(&security),
        );
        let _ = LocalFree(HLOCAL(descriptor.0));
        if h.is_invalid() {
            return Err(E_FAIL.into());
        }
        File::from_raw_handle(h.0)
    };
    let pipe = HANDLE(file.as_raw_handle());
    loop {
        // SAFETY: only this detached listener owns the synchronous inbound pipe.
        if let Err(e) = unsafe { ConnectNamedPipe(pipe, None) } {
            if e.code() != ERROR_PIPE_CONNECTED.to_hresult()
                && e.code() != ERROR_NO_DATA.to_hresult()
            {
                return Err(e);
            }
        }
        let session = read_frame(&mut &file, 512);
        // SAFETY: one notification per connection, no outstanding I/O.
        let _ = unsafe { DisconnectNamedPipe(pipe) };
        if let Ok(session) = session {
            if valid_name(&session) {
                let _ = std::thread::Builder::new()
                    .name("oriel-filedlg-ui".into())
                    .spawn(move || {
                        let _ = serve_session_pipe(&session);
                    });
            }
        }
    }
}

pub(in crate::window) fn start_listener() {
    // Never register as a main window or join this accept loop on process exit.
    let _ = std::thread::Builder::new()
        .name("oriel-filedlg-hub".into())
        .spawn(|| {
            if listen().is_err() {
                hub::hub_event("file_dialog_listener_failed", &[]);
            }
        });
}
