//! Synchronous GET transport. Callers choose destinations and decide what to do
//! with redirects. No request can forward credentials, cookies or a referrer.

use std::{
    ffi::c_void,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::Networking::WinHttp::*,
};

#[derive(Debug)]
pub(crate) enum Error {
    Cancelled,
    Network(String),
    TooLarge,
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
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let connect = self.connect(host, port, cancel)?;
        let request = connect.open_request(path, https, cancel)?;
        request.disable_automatic_features()?;
        request.send()?;
        Ok(Response {
            status: query_status_code(request.raw())?,
            content_length: query_content_length(request.raw()),
            request,
            _connect: connect,
        })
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
        path: &str,
        https: bool,
        cancel: &'a CancelToken,
    ) -> Result<RequestGuard<'a>, Error> {
        let method = HSTRING::from("GET");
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

    fn send(&self) -> Result<(), Error> {
        let cancel = self.token;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }

        // SAFETY: synchronous WinHTTP send/receive on `self.raw()`.
        let send_res = unsafe {
            WinHttpSendRequest(self.raw(), None, None, 0, 0, 0)
                .and_then(|()| WinHttpReceiveResponse(self.raw(), std::ptr::null_mut()))
        };
        if let Err(e) = send_res {
            return Err(if cancel.is_cancelled() {
                Error::Cancelled
            } else {
                Error::Network(format!("HTTP request failed: {e}"))
            });
        }
        Ok(())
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
                Error::Network(format!("WinHttpReadData: {e}"))
            });
        }
        Ok(read as usize)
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
