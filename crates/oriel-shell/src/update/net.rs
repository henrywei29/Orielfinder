//! WinHTTP manifest fetch and streaming installer download with manual policy-checked redirects.

use super::{
    manifest::{
        installer_filename, parse_manifest, parse_owned_artifact, part_filename, Manifest,
        ManifestError, Version, MAX_MANIFEST_BYTES,
    },
    policy::{ParsedUrl, UrlError, UrlPolicy},
    verify::{verify_signature, Sha256, SignatureStatus, SignerPolicy},
};
pub use crate::http::CancelToken;
use crate::http::{self, Proxy, Response, Session};
use std::{
    ffi::c_void,
    fmt,
    fs::{self, File},
    io::Write,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Networking::WinHttp::{WinHttpQueryHeaders, WINHTTP_QUERY_LOCATION},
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

impl From<http::Error> for NetError {
    fn from(error: http::Error) -> Self {
        match error {
            http::Error::Cancelled => Self::Cancelled,
            http::Error::Network(message) => Self::Network(message),
            http::Error::TooLarge => Self::Manifest(ManifestError::TooLarge),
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

fn open_get_with_redirects<'a>(
    initial: &ParsedUrl,
    policy: UrlPolicy,
    user_agent: &str,
    cancel: &'a CancelToken,
) -> Result<(Session, Response<'a>), NetError> {
    let proxy = match policy {
        UrlPolicy::DevLoopback => Proxy::Direct,
        UrlPolicy::Release => Proxy::System,
    };
    let timeouts = [
        RESOLVE_TIMEOUT_MS,
        CONNECT_TIMEOUT_MS,
        SEND_TIMEOUT_MS,
        RECEIVE_TIMEOUT_MS,
    ];
    let session = Session::open(user_agent, proxy, timeouts)?;
    let mut current = initial.clone();
    for hop in 0..=MAX_REDIRECTS {
        let response = session.get(
            &current.host,
            current.port,
            &current.path_and_query,
            current.https,
            cancel,
        )?;
        let status = response.status;
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_REDIRECTS {
                return Err(NetError::TooManyRedirects);
            }
            let location = query_location_header(response.request.raw())?;
            current = policy
                .validate_redirect(&current, &location)
                .map_err(NetError::Policy)?;
            continue;
        }
        if status != 200 {
            return Err(NetError::HttpStatus(status));
        }
        return Ok((session, response));
    }
    Err(NetError::TooManyRedirects)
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
    let (_session, resp) = open_get_with_redirects(url, policy, user_agent, cancel)?;
    let body = resp.read_limited(MAX_MANIFEST_BYTES)?;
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
    let (_session, resp) =
        open_get_with_redirects(&manifest.installer.url, policy, user_agent, cancel)?;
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
        let n = resp.request.read(&mut chunk)?;
        if n == 0 {
            break;
        }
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
