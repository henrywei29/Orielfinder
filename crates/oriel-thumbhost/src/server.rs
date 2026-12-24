//! Secure pipe server (spec 13 § 传输层): one instance, overlapped, remote clients rejected,
//! protected DACL with a single ACE for the current user SID (not the owner). Fail-secure.
use oriel_shell::thumbs::pipe::{OwnedHandle, Pipe};
use std::time::Duration;
use windows::core::{Error, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    LocalFree, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, E_FAIL, HLOCAL, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenProcessToken, WaitForSingleObject,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

const BUFFER: u32 = 64 * 1024;

/// String SID of the process token's user (`TokenUser`).
pub fn current_user_sid() -> Result<String, Error> {
    let mut token = windows::Win32::Foundation::HANDLE::default();
    // SAFETY: pseudo process handle; the token handle is owned below.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)? };
    // SAFETY: freshly opened token handle.
    let token = unsafe { OwnedHandle::new(token) }.ok_or_else(|| Error::from_hresult(E_FAIL))?;
    let mut needed = 0u32;
    // SAFETY: size query with no buffer; the expected "insufficient buffer" error is ignored.
    let _ = unsafe { GetTokenInformation(token.raw(), TokenUser, None, 0, &mut needed) };
    if needed == 0 {
        return Err(Error::from_hresult(E_FAIL));
    }
    // u64 storage keeps TOKEN_USER suitably aligned.
    let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
    // SAFETY: buffer of at least `needed` bytes, owned for the duration of the call.
    unsafe {
        GetTokenInformation(
            token.raw(),
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )?
    };
    // SAFETY: GetTokenInformation filled a TOKEN_USER at the start of the aligned buffer.
    let user = unsafe { &*(buffer.as_ptr() as *const TOKEN_USER) };
    let mut text = PWSTR::null();
    // SAFETY: the SID points into `buffer`, alive here; the string is freed with LocalFree.
    unsafe {
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let sid = text.to_string().map_err(|_| Error::from_hresult(E_FAIL));
        let _ = LocalFree(HLOCAL(text.0.cast())); // Nothing to recover on release.
        sid
    }
}

/// Protected DACL: allow the user SID generic read / write (includes SYNCHRONIZE), nothing else.
pub fn sddl(sid: &str) -> String {
    format!("D:P(A;;GRGW;;;{sid})")
}

/// Creates the pipe with the user-only DACL. Any failure is fatal (exit code 4).
pub fn create(name: &str) -> Result<Pipe, Error> {
    let sddl = HSTRING::from(sddl(&current_user_sid()?));
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: valid SDDL string; the descriptor is freed with LocalFree below.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &sddl,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )?
    };
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    let path = HSTRING::from(format!(r"\\.\pipe\{name}"));
    // SAFETY: valid name and security attributes alive across the call.
    let handle = unsafe {
        CreateNamedPipeW(
            PCWSTR(path.as_ptr()),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            BUFFER,
            BUFFER,
            0,
            Some(&attributes),
        )
    };
    let error = Error::from_win32();
    // SAFETY: descriptor allocated by ConvertString...; the pipe keeps its own copy.
    let _ = unsafe { LocalFree(HLOCAL(descriptor.0)) }; // Nothing to recover on release.
                                                        // SAFETY: CreateNamedPipeW returned an owned handle or INVALID_HANDLE_VALUE.
    unsafe { OwnedHandle::new(handle) }
        .map(Pipe::new)
        .ok_or(error)
}

pub enum ConnectError {
    Timeout,
    Failed(Error),
}

/// Waits for the main process to connect (13: 30 s, exit code 3 on timeout).
pub fn wait_connect(pipe: &Pipe, timeout: Duration) -> Result<(), ConnectError> {
    // SAFETY: anonymous manual-reset event, owned below.
    let event = unsafe { CreateEventW(None, true, false, None) }.map_err(ConnectError::Failed)?;
    // SAFETY: owned event handle.
    let event = unsafe { OwnedHandle::new(event) }
        .ok_or_else(|| ConnectError::Failed(Error::from_hresult(E_FAIL)))?;
    let mut overlapped = OVERLAPPED {
        hEvent: event.raw(),
        ..Default::default()
    };
    let pointer: *mut OVERLAPPED = &mut overlapped;
    // SAFETY: `overlapped` outlives the operation: every path waits for completion.
    match unsafe { ConnectNamedPipe(pipe.raw(), Some(pointer)) } {
        Ok(()) => return Ok(()),
        Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => return Ok(()),
        Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {}
        Err(e) => return Err(ConnectError::Failed(e)),
    }
    let millis = timeout.as_millis().min(u128::from(u32::MAX - 1)) as u32;
    // SAFETY: owned event.
    let waited = unsafe { WaitForSingleObject(event.raw(), millis) };
    let mut transferred = 0u32;
    if waited != WAIT_OBJECT_0 {
        // SAFETY: cancel this operation, then wait until the kernel releases `overlapped`.
        unsafe {
            let _ = CancelIoEx(pipe.raw(), Some(pointer)); // May have just completed.
            let finished = GetOverlappedResult(pipe.raw(), pointer, &mut transferred, true);
            if finished.is_ok() {
                return Ok(()); // connected at the last moment
            }
        }
        return Err(ConnectError::Timeout);
    }
    // SAFETY: completed operation; non-blocking result query.
    unsafe { GetOverlappedResult(pipe.raw(), pointer, &mut transferred, true) }
        .map_err(ConnectError::Failed)
}

pub fn client_pid(pipe: &Pipe) -> Result<u32, Error> {
    let mut pid = 0u32;
    // SAFETY: connected pipe handle, output pointer valid.
    unsafe { GetNamedPipeClientProcessId(pipe.raw(), &mut pid)? };
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sddl_grants_only_the_user() {
        let sid = current_user_sid().unwrap();
        assert!(sid.starts_with("S-1-5-"), "{sid}");
        assert_eq!(sddl("S-1-5-21-1"), "D:P(A;;GRGW;;;S-1-5-21-1)");
    }
}
