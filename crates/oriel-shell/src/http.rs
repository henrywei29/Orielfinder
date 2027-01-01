//! Synchronous WinHTTP transport. Callers choose destinations, handle redirects and
//! supply request headers explicitly.

use std::{
    ffi::c_void,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
};
use windows::{
    core::{s, w, HRESULT, HSTRING, PCWSTR},
    Win32::{
        Networking::WinHttp::*,
        System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
    },
};

#[derive(Debug)]
pub(crate) enum Error {
    Cancelled,
    Network(String),
    Transient(String),
    TooLarge,
}

fn network_error(context: &str, error: windows::core::Error) -> Error {
    let message = format!("{context}: {error}");
    match error.code().0 as u32 & 0xffff {
        ERROR_WINHTTP_TIMEOUT
        | ERROR_WINHTTP_CONNECTION_ERROR
        | ERROR_WINHTTP_CANNOT_CONNECT
        | ERROR_WINHTTP_NAME_NOT_RESOLVED
        | ERROR_WINHTTP_RESEND_REQUEST => Error::Transient(message),
        _ => Error::Network(message),
    }
}

pub(crate) enum Proxy {
    System,
    Direct,
}

#[derive(Default)]
struct CancelInner {
    cancelled: AtomicBool,
    request_handle: Mutex<Option<isize>>,
}

/// Cooperative + handle-closing cancellation token for an in-flight WinHTTP request.
#[derive(Clone, Default)]
pub struct CancelToken(Arc<CancelInner>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }

    /// Mark cancelled and close any currently active WinHTTP request handle once.
    pub fn cancel(&self) {
        let mut slot = self
            .0
            .request_handle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.0.cancelled.store(true, Ordering::Release);
        if let Some(raw) = slot.take() {
            drop(slot);
            // SAFETY: this handle was exclusively taken from `request_handle` so it is
            // closed at most once. Closing unblocks a synchronous WinHTTP read/send.
            unsafe {
                let _ = WinHttpCloseHandle(raw as *mut c_void);
            }
        }
    }

    fn bind_request(&self, handle: *mut c_void) -> Result<RequestGuard<'_>, Error> {
        let mut slot = self
            .0
            .request_handle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.0.cancelled.load(Ordering::Acquire) {
            drop(slot);
            // SAFETY: handle is newly created and not stored anywhere else.
            unsafe {
                let _ = WinHttpCloseHandle(handle);
            }
            return Err(Error::Cancelled);
        }
        *slot = Some(handle as isize);
        Ok(RequestGuard {
            token: self,
            handle,
        })
    }
}

struct OwnedWinHttp(*mut c_void);
impl Drop for OwnedWinHttp {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: uniquely owned session or connection handle.
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

pub(crate) struct RequestGuard<'a> {
    token: &'a CancelToken,
    handle: *mut c_void,
}

type ReadDataEx = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    u32,
    *mut u32,
    u64,
    u32,
    *const c_void,
) -> u32;

fn read_data_ex() -> Option<ReadDataEx> {
    static READ: OnceLock<Option<ReadDataEx>> = OnceLock::new();
    *READ.get_or_init(|| {
        // SAFETY: our WinHTTP imports keep the system DLL loaded. The optional
        // export has the ReadDataEx signature declared in winhttp.h.
        unsafe {
            let module = GetModuleHandleW(w!("winhttp.dll")).ok()?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                ReadDataEx,
            >(GetProcAddress(
                module,
                s!("WinHttpReadDataEx"),
            )?))
        }
    })
}

impl RequestGuard<'_> {
    pub(crate) fn raw(&self) -> *mut c_void {
        self.handle
    }
}

impl Drop for RequestGuard<'_> {
    fn drop(&mut self) {
        let mut slot = self
            .token
            .0
            .request_handle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if *slot == Some(self.handle as isize) {
            slot.take();
            drop(slot);
            // SAFETY: handle was not taken by `cancel()`, so this is the sole close.
            unsafe {
                let _ = WinHttpCloseHandle(self.handle);
            }
        }
    }
}

pub(crate) struct Session(OwnedWinHttp);

pub(crate) struct Response<'a> {
    pub request: RequestGuard<'a>,
    _connect: OwnedWinHttp,
    pub status: u32,
    pub content_length: Option<u64>,
}

#[derive(Default)]
pub(crate) struct RequestData<'a> {
    pub headers: Option<&'a [u16]>,
    pub body: Option<&'a [u8]>,
}

impl Session {
    pub fn open(user_agent: &str, proxy: Proxy, timeouts: [i32; 4]) -> Result<Self, Error> {
        let ua = HSTRING::from(user_agent);
        // SAFETY: WinHttpOpen reads the agent while its HSTRING is alive.
        let open = |access| unsafe { WinHttpOpen(&ua, access, PCWSTR::null(), PCWSTR::null(), 0) };
        let handle = match proxy {
            // A local test must never send its request through a proxy.
            Proxy::Direct => open(WINHTTP_ACCESS_TYPE_NO_PROXY),
            Proxy::System => {
                let auto = open(WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY);
                if auto.is_null() {
                    open(WINHTTP_ACCESS_TYPE_DEFAULT_PROXY)
                } else {
                    auto
                }
            }
        };
        if handle.is_null() {
            return Err(Error::Network(format!(
                "WinHttpOpen failed: {}",
                windows::core::Error::from_win32()
            )));
        }
        let session = OwnedWinHttp(handle);
        let [resolve, connect, send, receive] = timeouts;
        // SAFETY: `session.0` is a valid WinHTTP session handle.
        unsafe {
            WinHttpSetTimeouts(session.0, resolve, connect, send, receive)
                .map_err(|e| Error::Network(format!("WinHttpSetTimeouts: {e}")))?;
        }

        Ok(Self(session))
    }

    pub fn get<'a>(
        &self,
        host: &str,
        port: u16,
        path: &str,
        https: bool,
        cancel: &'a CancelToken,
    ) -> Result<Response<'a>, Error> {
        self.request(host, port, path, https, cancel, RequestData::default())
    }

    pub(crate) fn request<'a>(
        &self,
        host: &str,
        port: u16,
        path: &str,
        https: bool,
        cancel: &'a CancelToken,
        data: RequestData<'_>,
    ) -> Result<Response<'a>, Error> {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let connect = self.connect(host, port, cancel)?;
        let method = if data.body.is_some() { "POST" } else { "GET" };
        let request = connect.open_request(method, path, https, cancel)?;
        request.disable_automatic_features()?;
        if data.headers.is_some() {
            // The downloader only uses HTTP/1.1. Leave updater defaults untouched.
            // SAFETY: request owns the handle and the option takes a DWORD mask.
            unsafe {
                WinHttpSetOption(
                    Some(request.raw()),
                    WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL,
                    Some(&0u32.to_ne_bytes()),
                )
                .map_err(|e| Error::Network(format!("HTTP protocol: {e}")))?;
            }
        }
        request.send(data.headers, data.body)?;
        Ok(Response {
            status: query_status_code(request.raw())?,
            content_length: query_content_length(request.raw()),
            request,
            _connect: connect,
        })
    }

    fn post_local_json(
        &self,
        host: &str,
        port: u16,
        body: &[u8],
        cancel: &CancelToken,
    ) -> Result<(u32, Vec<u8>), Error> {
        let connect = self.connect(host, port, cancel)?;
        let request = connect.open_request("POST", "/jsonrpc", false, cancel)?;
        request.disable_automatic_features()?;
        let headers: Vec<u16> = "Content-Type: application/json\r\n"
            .encode_utf16()
            .collect();
        request.send(Some(&headers), Some(body))?;
        let response = Response {
            status: query_status_code(request.raw())?,
            content_length: query_content_length(request.raw()),
            request,
            _connect: connect,
        };
        Ok((response.status, response.read_limited(128 * 1024)?))
    }

    fn connect(&self, host: &str, port: u16, cancel: &CancelToken) -> Result<OwnedWinHttp, Error> {
        let session = &self.0;
        let host = HSTRING::from(host);
        // SAFETY: `session.0` and `host` are live.
        let connect_raw = unsafe { WinHttpConnect(session.0, &host, port, 0) };
        if connect_raw.is_null() {
            return Err(if cancel.is_cancelled() {
                Error::Cancelled
            } else {
                Error::Network(format!(
                    "WinHttpConnect failed: {}",
                    windows::core::Error::from_win32()
                ))
            });
        }
        Ok(OwnedWinHttp(connect_raw))
    }
}

impl OwnedWinHttp {
    fn open_request<'a>(
        &self,
        method: &str,
        path: &str,
        https: bool,
        cancel: &'a CancelToken,
    ) -> Result<RequestGuard<'a>, Error> {
        let method = HSTRING::from(method);
        let path = HSTRING::from(path);
        let flags = if https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        // SAFETY: `self.0`, `method`, and `path` are live.
        let req_raw = unsafe {
            WinHttpOpenRequest(
                self.0,
                &method,
                &path,
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            )
        };
        if req_raw.is_null() {
            return Err(if cancel.is_cancelled() {
                Error::Cancelled
            } else {
                Error::Network(format!(
                    "WinHttpOpenRequest failed: {}",
                    windows::core::Error::from_win32()
                ))
            });
        }
        cancel.bind_request(req_raw)
    }
}

impl RequestGuard<'_> {
    fn disable_automatic_features(&self) -> Result<(), Error> {
        let disable_flags: u32 =
            WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION;
        let autologon = WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH;
        // SAFETY: `self.raw()` is owned by `self`; option buffers are stack u32 values.
        unsafe {
            WinHttpSetOption(
                Some(self.raw()),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&disable_flags.to_ne_bytes()),
            )
            .map_err(|e| Error::Network(format!("WinHttpSetOption(DISABLE_FEATURE): {e}")))?;
            WinHttpSetOption(
                Some(self.raw()),
                WINHTTP_OPTION_AUTOLOGON_POLICY,
                Some(&autologon.to_ne_bytes()),
            )
            .map_err(|e| Error::Network(format!("WinHttpSetOption(AUTOLOGON): {e}")))?;
        }
        Ok(())
    }

    fn send(&self, headers: Option<&[u16]>, body: Option<&[u8]>) -> Result<(), Error> {
        let cancel = self.token;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }

        let length = body
            .map_or(0, <[u8]>::len)
            .try_into()
            .map_err(|_| Error::TooLarge)?;
        let data = body.map(|bytes| bytes.as_ptr().cast());
        // SAFETY: synchronous WinHTTP send/receive on `self.raw()`. The body lives through both calls.
        let send_res = unsafe {
            WinHttpSendRequest(self.raw(), headers, data, length, length, 0)
                .and_then(|()| WinHttpReceiveResponse(self.raw(), std::ptr::null_mut()))
        };
        if let Err(e) = send_res {
            return Err(if cancel.is_cancelled() {
                Error::Cancelled
            } else {
                network_error("HTTP request failed", e)
            });
        }
        Ok(())
    }

    pub(crate) fn read_available(&self, buffer: &mut [u8]) -> Result<usize, Error> {
        let Some(read_data) = read_data_ex() else {
            let count = self.available()?.min(buffer.len());
            return if count == 0 {
                Ok(0)
            } else {
                self.read(&mut buffer[..count])
            };
        };
        if self.token.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mut read = 0;
        // SAFETY: synchronous request and writable buffer. No fill flag is set,
        // so WinHTTP returns available bytes without the query's intermediate copy.
        let status = unsafe {
            read_data(
                self.raw(),
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut read,
                0,
                0,
                std::ptr::null(),
            )
        };
        if status == 0 {
            Ok(read as usize)
        } else if self.token.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Err(network_error(
                "WinHttpReadDataEx",
                HRESULT::from_win32(status).into(),
            ))
        }
    }

    pub(crate) fn available(&self) -> Result<usize, Error> {
        let cancel = self.token;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mut available = 0;
        // SAFETY: this synchronous request has received its headers, and the
        // output pointer stays valid for the call. The token can close the handle.
        unsafe { WinHttpQueryDataAvailable(self.raw(), &mut available) }.map_err(|error| {
            if cancel.is_cancelled() {
                Error::Cancelled
            } else {
                network_error("WinHttpQueryDataAvailable", error)
            }
        })?;
        Ok(available as usize)
    }

    pub(crate) fn read(&self, chunk: &mut [u8]) -> Result<usize, Error> {
        let cancel = self.token;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mut read = 0u32;
        // SAFETY: `self.raw()` is live; `chunk` is writable for `chunk.len()` bytes.
        let res = unsafe {
            WinHttpReadData(
                self.raw(),
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )
        };
        if let Err(e) = res {
            return Err(if cancel.is_cancelled() {
                Error::Cancelled
            } else {
                network_error("WinHttpReadData", e)
            });
        }
        Ok(read as usize)
    }
}

/// A direct loopback-only JSON POST. Response and errors never include request data.
pub fn local_download_rpc(ipv6: bool, port: u16, body: &[u8]) -> std::io::Result<(u32, Vec<u8>)> {
    use std::io::ErrorKind;
    let host = if ipv6 { "[::1]" } else { "127.0.0.1" };
    Session::open("OrielFolder", Proxy::Direct, [1000; 4])
        .and_then(|session| session.post_local_json(host, port, body, &CancelToken::new()))
        .map_err(|error| match error {
            Error::TooLarge => ErrorKind::InvalidData.into(),
            _ => ErrorKind::NotConnected.into(),
        })
}

/// aria2 uses nonzero, 16-digit hexadecimal task IDs.
pub fn new_download_rpc_id() -> std::io::Result<String> {
    loop {
        // SAFETY: CoCreateGuid initializes its return value and requires no apartment.
        let id = unsafe { windows::Win32::System::Com::CoCreateGuid() }
            .map_err(|_| std::io::ErrorKind::Other)?;
        let number = id.to_u128() as u64;
        if number != 0 {
            return Ok(format!("{number:016x}"));
        }
    }
}

impl Response<'_> {
    pub fn read_limited(&self, limit: usize) -> Result<Vec<u8>, Error> {
        if self.content_length.is_some_and(|size| size > limit as u64) {
            return Err(Error::TooLarge);
        }
        let mut body = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            // Without a length header one more byte distinguishes an exact fit
            // from an oversized response. Never retain that extra byte.
            let capacity = (limit - body.len() + 1).min(chunk.len());
            let n = self.request.read(&mut chunk[..capacity])?;
            if n == 0 {
                break;
            }
            if body.len() + n > limit {
                return Err(Error::TooLarge);
            }
            body.extend_from_slice(&chunk[..n]);
        }
        if self.request.token.is_cancelled() {
            return Err(Error::Cancelled);
        }
        Ok(body)
    }
}

impl Response<'_> {
    pub(crate) fn header(&self, key: u32) -> Result<Option<String>, Error> {
        let request = self.request.raw();
        let mut bytes = 0u32;
        // SAFETY: probe buffer length for the requested header.
        let _ = unsafe {
            WinHttpQueryHeaders(
                request,
                key,
                PCWSTR::null(),
                None,
                &mut bytes,
                std::ptr::null_mut(),
            )
        };
        if bytes == 0 || bytes > 16 * 1024 {
            if bytes != 0 && key != WINHTTP_QUERY_LOCATION {
                return Err(Error::TooLarge);
            }
            return Ok(None);
        }
        let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
        // SAFETY: `buf` has at least `bytes` capacity.
        unsafe {
            WinHttpQueryHeaders(
                request,
                key,
                PCWSTR::null(),
                Some(buf.as_mut_ptr().cast()),
                &mut bytes,
                std::ptr::null_mut(),
            )
            .map_err(|e| {
                let field = if key == WINHTTP_QUERY_LOCATION {
                    "Location"
                } else {
                    "header"
                };
                Error::Network(format!("query {field}: {e}"))
            })?;
        }
        let chars = (bytes as usize) / 2;
        Ok(Some(
            String::from_utf16_lossy(&buf[..chars.min(buf.len())])
                .trim_end_matches('\0')
                .to_owned(),
        ))
    }
}

impl Response<'_> {
    // WinHttpQueryHeaders normally converts through the system code page,
    // which can irreversibly corrupt a UTF-8 filename or redirect.
    pub(crate) fn wire_header(&self, key: u32) -> Result<Option<Vec<u8>>, Error> {
        self.wire_header_at(key, None)
    }

    /// For a header that may appear more than once.
    pub(crate) fn wire_headers(&self, key: u32) -> Result<Vec<Vec<u8>>, Error> {
        let mut found = Vec::new();
        let mut index = 0;
        loop {
            let current = index;
            let Some(value) = self.wire_header_at(key, Some(&mut index))? else {
                return Ok(found);
            };
            found.push(value);
            // Older Windows 10 versions only have the fallback, which knows one value.
            if index == current {
                return Ok(found);
            }
        }
    }

    fn wire_header_at(&self, key: u32, index: Option<&mut u32>) -> Result<Option<Vec<u8>>, Error> {
        let mut bytes = vec![0u8; 16 * 1024];
        let mut len = bytes.len() as u32;
        // SAFETY: the response owns the request and len bounds the byte buffer.
        let result = unsafe {
            WinHttpQueryHeaders(
                self.request.raw(),
                key | WINHTTP_QUERY_FLAG_WIRE_ENCODING,
                PCWSTR::null(),
                Some(bytes.as_mut_ptr().cast()),
                &mut len,
                index.map_or(std::ptr::null_mut(), |i| i as *mut u32),
            )
        };
        wire_header_result(result, bytes, len, || self.header(key))
    }
}

fn wire_header_result(
    result: windows::core::Result<()>,
    mut bytes: Vec<u8>,
    len: u32,
    fallback: impl FnOnce() -> Result<Option<String>, Error>,
) -> Result<Option<Vec<u8>>, Error> {
    match result {
        Ok(()) => {
            bytes.truncate(len as usize);
            Ok(Some(bytes))
        }
        Err(e) if e.code().0 as u32 & 0xffff == ERROR_WINHTTP_HEADER_NOT_FOUND => Ok(None),
        Err(_) if len as usize > bytes.len() => Err(Error::TooLarge),
        // Older Windows 10 versions may reject WIRE_ENCODING. Use WinHTTP's
        // decoded text once and pass it to the downloader as valid UTF-8.
        Err(_) => fallback().map(|value| value.map(String::into_bytes)),
    }
}

#[test]
fn unsupported_wire_encoding_falls_back_to_standard_header() {
    use windows::core::{Error as WinError, HRESULT};
    use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER};

    let failed = |code| Err(WinError::from_hresult(HRESULT::from_win32(code)));
    let result = wire_header_result(failed(ERROR_INVALID_PARAMETER.0), vec![0; 8], 8, || {
        Ok(Some("/中文".into()))
    });
    assert_eq!(result.unwrap().as_deref(), Some("/中文".as_bytes()));
    let unexpected = || panic!("missing or oversized headers must not be queried again");
    let missing = failed(ERROR_WINHTTP_HEADER_NOT_FOUND);
    let oversized = failed(ERROR_INSUFFICIENT_BUFFER.0);
    assert!(wire_header_result(missing, vec![], 0, unexpected)
        .unwrap()
        .is_none());
    assert!(matches!(
        wire_header_result(oversized, vec![0; 8], 9, unexpected),
        Err(Error::TooLarge)
    ));
}

fn query_status_code(request: *mut c_void) -> Result<u32, Error> {
    let mut status: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    // SAFETY: `status` is a writable u32 buffer matching `WINHTTP_QUERY_FLAG_NUMBER`.
    unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(|e| Error::Network(format!("query status: {e}")))?;
    }
    Ok(status)
}

fn query_content_length(request: *mut c_void) -> Option<u64> {
    let mut bytes = 0u32;
    // SAFETY: first call probes required buffer length in bytes.
    let _ = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_CONTENT_LENGTH,
            PCWSTR::null(),
            None,
            &mut bytes,
            std::ptr::null_mut(),
        )
    };
    if bytes == 0 || bytes > 128 {
        return None;
    }
    let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
    // SAFETY: `buf` has at least `bytes` capacity.
    unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_CONTENT_LENGTH,
            PCWSTR::null(),
            Some(buf.as_mut_ptr().cast()),
            &mut bytes,
            std::ptr::null_mut(),
        )
        .ok()?;
    }
    let chars = (bytes as usize) / 2;
    let s = String::from_utf16_lossy(&buf[..chars.min(buf.len())]);
    s.trim().trim_end_matches('\0').parse::<u64>().ok()
}
