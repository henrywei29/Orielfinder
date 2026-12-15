//! WinHTTP manifest fetch and streaming installer download with manual policy-checked redirects.

use super::{
    manifest::{
        installer_filename, parse_manifest, parse_owned_artifact, part_filename, Manifest,
        ManifestError, Version, MAX_MANIFEST_BYTES,
    },
    policy::{ParsedUrl, UrlError, UrlPolicy},
    verify::{verify_signature, Sha256, SignatureStatus, SignerPolicy},
};
use std::{
    ffi::c_void,
    fmt,
    fs::{self, File},
    io::Write,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Networking::WinHttp::{
            WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
            WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
            WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY,
            WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH, WINHTTP_DISABLE_AUTHENTICATION,
            WINHTTP_DISABLE_COOKIES, WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE,
            WINHTTP_OPTION_AUTOLOGON_POLICY, WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION,
            WINHTTP_QUERY_STATUS_CODE,
        },
        Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
    },
};

pub const MAX_REDIRECTS: usize = 5;
const RESOLVE_TIMEOUT_MS: i32 = 10_000;
const CONNECT_TIMEOUT_MS: i32 = 10_000;
const SEND_TIMEOUT_MS: i32 = 30_000;
const RECEIVE_TIMEOUT_MS: i32 = 30_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetError {
    Cancelled,
    Policy(UrlError),
    Manifest(ManifestError),
    HttpStatus(u32),
    TooManyRedirects,
    SizeMismatch { expected: u64, actual: u64 },
    HashMismatch { expected: String, actual: String },
    Signature(SignatureStatus),
    Network(String),
    Io(String),
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled"),
            Self::Policy(e) => write!(f, "URL policy error: {e}"),
            Self::Manifest(e) => write!(f, "manifest error: {e}"),
            Self::HttpStatus(code) => write!(f, "HTTP status {code}"),
            Self::TooManyRedirects => f.write_str("too many redirects"),
            Self::SizeMismatch { expected, actual } => {
                write!(f, "size mismatch (expected {expected}, got {actual})")
            }
            Self::HashMismatch { .. } => f.write_str("SHA-256 mismatch"),
            Self::Signature(status) => write!(f, "signature verification failed: {status:?}"),
            Self::Network(msg) => write!(f, "network error: {msg}"),
            Self::Io(msg) => write!(f, "I/O error: {msg}"),
        }
    }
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

    fn bind_request(&self, handle: *mut c_void) -> Result<RequestGuard<'_>, NetError> {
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
            return Err(NetError::Cancelled);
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

struct RequestGuard<'a> {
    token: &'a CancelToken,
    handle: *mut c_void,
}

impl RequestGuard<'_> {
    fn raw(&self) -> *mut c_void {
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

struct PartFileGuard {
    path: PathBuf,
    armed: bool,
}

impl PartFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for PartFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

struct OpenResponse<'a> {
    _session: OwnedWinHttp,
    _connect: OwnedWinHttp,
    request: RequestGuard<'a>,
    content_length: Option<u64>,
}

fn open_session(user_agent: &str, policy: UrlPolicy) -> Result<OwnedWinHttp, NetError> {
    let ua = HSTRING::from(user_agent);
    // SAFETY: live HSTRING; WinHttpOpen returns a handle owned by `OwnedWinHttp`.
    let handle = unsafe {
        if policy == UrlPolicy::DevLoopback {
            // Never route local loopback tests through a system HTTP proxy.
            WinHttpOpen(
                &ua,
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        } else {
            let auto = WinHttpOpen(
                &ua,
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
            if !auto.is_null() {
                auto
            } else {
                WinHttpOpen(
                    &ua,
                    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    0,
                )
            }
        }
    };
    if handle.is_null() {
        return Err(NetError::Network(format!(
            "WinHttpOpen failed: {}",
            windows::core::Error::from_win32()
        )));
    }
    let session = OwnedWinHttp(handle);
    // SAFETY: `session.0` is a valid WinHTTP session handle.
    unsafe {
        WinHttpSetTimeouts(
            session.0,
            RESOLVE_TIMEOUT_MS,
            CONNECT_TIMEOUT_MS,
            SEND_TIMEOUT_MS,
            RECEIVE_TIMEOUT_MS,
        )
        .map_err(|e| NetError::Network(format!("WinHttpSetTimeouts: {e}")))?;
    }
    Ok(session)
}

fn open_get_with_redirects<'a>(
    initial: &ParsedUrl,
    policy: UrlPolicy,
    user_agent: &str,
    cancel: &'a CancelToken,
) -> Result<OpenResponse<'a>, NetError> {
    let session = open_session(user_agent, policy)?;
    let mut current = initial.clone();

    for hop in 0..=MAX_REDIRECTS {
        if cancel.is_cancelled() {
            return Err(NetError::Cancelled);
        }
        let host = HSTRING::from(current.host.as_str());
        // SAFETY: `session.0` and `host` are live.
        let connect_raw = unsafe { WinHttpConnect(session.0, &host, current.port, 0) };
        if connect_raw.is_null() {
            return Err(if cancel.is_cancelled() {
                NetError::Cancelled
            } else {
                NetError::Network(format!(
                    "WinHttpConnect failed: {}",
                    windows::core::Error::from_win32()
                ))
            });
        }
        let connect = OwnedWinHttp(connect_raw);

        let method = HSTRING::from("GET");
        let path = HSTRING::from(current.path_and_query.as_str());
        let flags = if current.https {
            WINHTTP_FLAG_SECURE
        } else {
            windows::Win32::Networking::WinHttp::WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        // SAFETY: `connect.0`, `method`, and `path` are live.
        let req_raw = unsafe {
            WinHttpOpenRequest(
                connect.0,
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
                NetError::Cancelled
            } else {
                NetError::Network(format!(
                    "WinHttpOpenRequest failed: {}",
                    windows::core::Error::from_win32()
                ))
            });
        }
        let request = cancel.bind_request(req_raw)?;

        // Disable cookies, automatic redirects, and automatic credential logon.
        let disable_flags: u32 =
            WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION;
        let autologon = WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH;
        // SAFETY: `request.raw()` is owned by `request`; option buffers are stack u32 values.
        unsafe {
            WinHttpSetOption(
                Some(request.raw()),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&disable_flags.to_ne_bytes()),
            )
            .map_err(|e| NetError::Network(format!("WinHttpSetOption(DISABLE_FEATURE): {e}")))?;
            WinHttpSetOption(
                Some(request.raw()),
                WINHTTP_OPTION_AUTOLOGON_POLICY,
                Some(&autologon.to_ne_bytes()),
            )
            .map_err(|e| NetError::Network(format!("WinHttpSetOption(AUTOLOGON): {e}")))?;
        }

        if cancel.is_cancelled() {
            return Err(NetError::Cancelled);
        }

        // SAFETY: synchronous WinHTTP send/receive on `request.raw()`.
        let send_res = unsafe {
            WinHttpSendRequest(request.raw(), None, None, 0, 0, 0)
                .and_then(|()| WinHttpReceiveResponse(request.raw(), std::ptr::null_mut()))
        };
        if let Err(e) = send_res {
            return Err(if cancel.is_cancelled() {
                NetError::Cancelled
            } else {
                NetError::Network(format!("HTTP request failed: {e}"))
            });
        }

        let status = query_status_code(request.raw())?;
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_REDIRECTS {
                return Err(NetError::TooManyRedirects);
            }
            let location = query_location_header(request.raw())?;
            current = policy
                .validate_redirect(&current, &location)
                .map_err(NetError::Policy)?;
            continue;
        }
        if status != 200 {
            return Err(NetError::HttpStatus(status));
        }

        let content_length = query_content_length(request.raw());
        return Ok(OpenResponse {
            _session: session,
            _connect: connect,
            request,
            content_length,
        });
    }

    Err(NetError::TooManyRedirects)
}

fn query_status_code(request: *mut c_void) -> Result<u32, NetError> {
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
        .map_err(|e| NetError::Network(format!("query status: {e}")))?;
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

fn query_location_header(request: *mut c_void) -> Result<String, NetError> {
    let mut bytes = 0u32;
    // SAFETY: probe buffer length for Location header.
    let _ = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            None,
            &mut bytes,
            std::ptr::null_mut(),
        )
    };
    if bytes == 0 || bytes > 16 * 1024 {
        return Err(NetError::Policy(UrlError::InvalidRedirect));
    }
    let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
    // SAFETY: `buf` has at least `bytes` capacity.
    unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            Some(buf.as_mut_ptr().cast()),
            &mut bytes,
            std::ptr::null_mut(),
        )
        .map_err(|e| NetError::Network(format!("query Location: {e}")))?;
    }
    let chars = (bytes as usize) / 2;
    Ok(String::from_utf16_lossy(&buf[..chars.min(buf.len())])
        .trim_end_matches('\0')
        .to_owned())
}

/// Fetch and strictly validate `update.json` (max 64 KB).
pub fn fetch_manifest(
    url: &ParsedUrl,
    policy: UrlPolicy,
    user_agent: &str,
    cancel: &CancelToken,
) -> Result<Manifest, NetError> {
    let resp = open_get_with_redirects(url, policy, user_agent, cancel)?;
    if let Some(len) = resp.content_length {
        if len as usize > MAX_MANIFEST_BYTES {
            return Err(NetError::Manifest(ManifestError::TooLarge));
        }
    }
    let mut body = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if cancel.is_cancelled() {
            return Err(NetError::Cancelled);
        }
        let mut read = 0u32;
        // SAFETY: `resp.request.raw()` is live; `chunk` is writable for `chunk.len()` bytes.
        let res = unsafe {
            WinHttpReadData(
                resp.request.raw(),
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )
        };
        if let Err(e) = res {
            return Err(if cancel.is_cancelled() {
                NetError::Cancelled
            } else {
                NetError::Network(format!("WinHttpReadData: {e}"))
            });
        }
        if read == 0 {
            break;
        }
        let n = read as usize;
        if body.len().saturating_add(n) > MAX_MANIFEST_BYTES {
            return Err(NetError::Manifest(ManifestError::TooLarge));
        }
        body.extend_from_slice(&chunk[..n]);
    }
    if cancel.is_cancelled() {
        return Err(NetError::Cancelled);
    }
    parse_manifest(&body, policy).map_err(NetError::Manifest)
}

/// Download the installer to `<updates_dir>\<generated>.part`, streaming SHA-256 and size checks,
/// verifying Authenticode if required by `signer_policy`, and atomically renaming on success.
/// Any error or cancellation deletes the `.part` file.
#[allow(clippy::too_many_arguments)]
pub fn download_installer(
    manifest: &Manifest,
    policy: UrlPolicy,
    user_agent: &str,
    updates_dir: &Path,
    is_dev: bool,
    signer_policy: &SignerPolicy,
    cancel: &CancelToken,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf, NetError> {
    let expected_size = manifest.installer.size;
    let resp = open_get_with_redirects(&manifest.installer.url, policy, user_agent, cancel)?;
    if let Some(len) = resp.content_length {
        if len != expected_size {
            return Err(NetError::SizeMismatch {
                expected: expected_size,
                actual: len,
            });
        }
    }

    fs::create_dir_all(updates_dir).map_err(|e| NetError::Io(e.to_string()))?;
    let final_path = updates_dir.join(installer_filename(is_dev, manifest.version));
    let part_path = updates_dir.join(part_filename(is_dev, manifest.version));
    let _ = fs::remove_file(&part_path);

    let mut guard = PartFileGuard::new(part_path.clone());
    let mut file = File::create(&part_path).map_err(|e| NetError::Io(e.to_string()))?;
    let mut hasher = Sha256::new().map_err(|e| NetError::Io(e.to_string()))?;

    let mut written: u64 = 0;
    let mut chunk = vec![0u8; 64 * 1024];
    let mut last_report = Instant::now();
    let mut last_pct: u64 = 0;
    on_progress(0, expected_size);

    loop {
        if cancel.is_cancelled() {
            drop(file);
            return Err(NetError::Cancelled);
        }
        let mut read = 0u32;
        // SAFETY: `resp.request.raw()` is live; `chunk` is writable for `chunk.len()` bytes.
        let res = unsafe {
            WinHttpReadData(
                resp.request.raw(),
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )
        };
        if let Err(e) = res {
            drop(file);
            return Err(if cancel.is_cancelled() {
                NetError::Cancelled
            } else {
                NetError::Network(format!("WinHttpReadData: {e}"))
            });
        }
        if read == 0 {
            break;
        }
        let n = read as usize;
        let next_written = written.saturating_add(n as u64);
        if next_written > expected_size {
            drop(file);
            return Err(NetError::SizeMismatch {
                expected: expected_size,
                actual: next_written,
            });
        }
        let slice = &chunk[..n];
        file.write_all(slice)
            .map_err(|e| NetError::Io(e.to_string()))?;
        hasher
            .update(slice)
            .map_err(|e| NetError::Io(e.to_string()))?;
        written = next_written;

        let pct = written.saturating_mul(100) / expected_size.max(1);
        if pct > last_pct || last_report.elapsed() >= Duration::from_millis(100) {
            last_pct = pct;
            last_report = Instant::now();
            on_progress(written, expected_size);
        }
    }

    if cancel.is_cancelled() {
        drop(file);
        return Err(NetError::Cancelled);
    }
    if written != expected_size {
        drop(file);
        return Err(NetError::SizeMismatch {
            expected: expected_size,
            actual: written,
        });
    }

    let actual_sha = hasher
        .finish_hex()
        .map_err(|e| NetError::Io(e.to_string()))?;
    if actual_sha != manifest.installer.sha256 {
        drop(file);
        return Err(NetError::HashMismatch {
            expected: manifest.installer.sha256.clone(),
            actual: actual_sha,
        });
    }

    file.sync_all().map_err(|e| NetError::Io(e.to_string()))?;
    drop(file);
    on_progress(written, expected_size);

    if let SignerPolicy::Require(fingerprints) = signer_policy {
        let sig = verify_signature(&part_path, None, fingerprints);
        if !sig.is_verified() {
            return Err(NetError::Signature(sig));
        }
    }

    replace_file(&part_path, &final_path).map_err(|e| NetError::Io(e.to_string()))?;
    guard.disarm();
    Ok(final_path)
}

fn replace_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<u16>>()
    };
    let s = wide(src);
    let d = wide(dst);
    // SAFETY: NUL-terminated UTF-16 paths remain live through `MoveFileExW`.
    unsafe {
        MoveFileExW(
            PCWSTR(s.as_ptr()),
            PCWSTR(d.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(std::io::Error::other)
}

/// Clean up leftover `.part` files and old-version installers in `updates_dir`.
/// Never deletes files that do not match this build's exact installer naming pattern.
pub fn cleanup_updates_dir(
    updates_dir: &Path,
    is_dev: bool,
    current_version: Version,
    keep_installer: Option<&str>,
) {
    let Ok(entries) = fs::read_dir(updates_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Some((ver, is_part)) = parse_owned_artifact(name_str, is_dev) else {
            continue;
        };
        if is_part {
            let _ = fs::remove_file(entry.path());
            continue;
        }
        if keep_installer.is_some_and(|k| k.eq_ignore_ascii_case(name_str)) {
            continue;
        }
        if !ver.is_strictly_newer_than(current_version) {
            let _ = fs::remove_file(entry.path());
        }
    }
}
