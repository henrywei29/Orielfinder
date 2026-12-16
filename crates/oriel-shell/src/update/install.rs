//! Installed-copy detection, TOCTOU-safe re-verification + launcher, and pending-update marker.

use super::{
    manifest::{parse_owned_artifact, Version},
    net::NetError,
    verify::{verify_signature, Sha256, SignerPolicy},
};
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    core::{HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, ERROR_ACCESS_DENIED, HANDLE, WAIT_OBJECT_0},
        Storage::FileSystem::{
            GetFullPathNameW, MoveFileExW, FILE_SHARE_READ, MOVEFILE_REPLACE_EXISTING,
            MOVEFILE_WRITE_THROUGH,
        },
        System::{
            Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ},
            Threading::{
                CreateProcessW, GetExitCodeProcess, WaitForSingleObject, CREATE_BREAKAWAY_FROM_JOB,
                CREATE_NO_WINDOW, INFINITE, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
                STARTUPINFOW,
            },
        },
    },
};

pub const PENDING_FILE_NAME: &str = "pending.json";

/// Whitelisted Dev-only extra installer switches accepted via `ORIEL_TEST_UPDATE_INSTALLER_ARGS`.
pub const ALLOWED_TEST_INSTALLER_ARGS: &[&str] = &["/M10TESTFAIL"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedTestInstallerArgs {
    pub accepted: Vec<String>,
    pub rejected: Vec<String>,
}

/// Parse space-delimited Dev test installer switches, accepting only exact allowlisted switches.
/// Any token containing quotes, NUL bytes, control characters, or not on the allowlist is rejected.
pub fn parse_test_installer_args(raw: &str) -> ParsedTestInstallerArgs {
    let mut out = ParsedTestInstallerArgs::default();
    for token in raw.split(' ') {
        if token.is_empty() {
            continue;
        }
        if token.contains('"')
            || token.contains('\'')
            || token.contains('\0')
            || token.chars().any(char::is_control)
        {
            out.rejected.push(token.to_owned());
            continue;
        }
        if let Some(&canonical) = ALLOWED_TEST_INSTALLER_ARGS
            .iter()
            .find(|&&allowed| allowed.eq_ignore_ascii_case(token))
        {
            if !out.accepted.iter().any(|a| a == canonical) {
                out.accepted.push(canonical.to_owned());
            }
        } else {
            out.rejected.push(token.to_owned());
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingUpdate {
    pub from: String,
    pub to: String,
    pub installer: String,
    pub sha256: String,
    pub size: u64,
    pub started_at: u64,
    pub log: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingOutcome {
    None,
    Completed { from: String, to: String },
    Superseded { from: String, to: String },
    Incomplete(PendingUpdate),
}

/// Owned Win32 process handle returned from launching the updater process.
#[derive(Debug)]
pub struct ProcessHandle(HANDLE);

// SAFETY: Win32 process handles are kernel objects that can be waited on and closed from any thread.
unsafe impl Send for ProcessHandle {}

impl ProcessHandle {
    /// Block the calling detached worker until the launched process exits, then return its exit code.
    pub fn wait_exit(&self) -> io::Result<u32> {
        // SAFETY: `self.0` is an owned live process handle closed only in Drop.
        let wait = unsafe { WaitForSingleObject(self.0, INFINITE) };
        if wait != WAIT_OBJECT_0 {
            return Err(io::Error::other(format!(
                "WaitForSingleObject returned {}",
                wait.0
            )));
        }
        let mut code = 0u32;
        // SAFETY: `self.0` is valid and `code` is a writable u32 slot.
        unsafe { GetExitCodeProcess(self.0, &mut code) }.map_err(io::Error::other)?;
        Ok(code)
    }
}

impl Drop for ProcessHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            // SAFETY: uniquely owned handle from `CreateProcessW`.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

#[derive(Debug)]
pub enum LaunchResult {
    Launched {
        pid: u32,
        breakaway: bool,
        command_line: String,
        process: ProcessHandle,
        pending: PendingUpdate,
    },
    Stubbed {
        command_line: String,
        pending: PendingUpdate,
    },
}

/// Read the uninstall key's `InstallLocation` for `product_id` and compare against
/// `current_exe`'s parent directory.
pub fn is_installed_copy(
    product_id: &str,
    current_exe: &Path,
    test_install_dir_override: Option<&Path>,
) -> bool {
    let Some(exe_dir) = current_exe.parent() else {
        return false;
    };
    let install_loc = match test_install_dir_override {
        Some(dir) => Some(dir.to_path_buf()),
        None => read_uninstall_install_location(product_id),
    };
    let Some(install_loc) = install_loc else {
        return false;
    };
    paths_same_dir(exe_dir, &install_loc)
}

/// Active installed-copy check using `CURRENT.product_id` and `current_exe()`.
/// `dev_install_dir_override` is ignored in Release identity builds.
pub fn current_is_installed_copy(dev_install_dir_override: Option<&Path>) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let is_dev = oriel_core::build_info::is_dev(oriel_core::identity::CURRENT);
    let override_dir = if is_dev {
        dev_install_dir_override.map(|path| {
            if path.as_os_str() == "SELF" {
                exe.parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| path.to_path_buf())
            } else {
                path.to_path_buf()
            }
        })
    } else {
        None
    };

    is_installed_copy(
        oriel_core::identity::CURRENT.product_id,
        &exe,
        override_dir.as_deref(),
    )
}

fn read_uninstall_install_location(product_id: &str) -> Option<PathBuf> {
    let subkey = HSTRING::from(format!(
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{{{product_id}}}_is1"
    ));
    let value = HSTRING::from("InstallLocation");
    let mut bytes = 0u32;
    // SAFETY: query required size for a REG_SZ value under HKCU.
    let probe = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &subkey,
            &value,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut bytes),
        )
    };
    if probe.0 != 0 || !(2..=64 * 1024).contains(&bytes) {
        return None;
    }
    let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
    // SAFETY: `buf` is at least `bytes` long.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &subkey,
            &value,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status.0 != 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let text = String::from_utf16_lossy(&buf[..end]);
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

pub fn normalize_dir_key(path: &Path) -> String {
    let resolved = fs::canonicalize(path)
        .ok()
        .or_else(|| full_path_name(path))
        .unwrap_or_else(|| path.to_path_buf());
    let mut s = resolved.to_string_lossy().replace('/', "\\");
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        s = format!(r"\\{rest}");
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        s = rest.to_owned();
    }
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s.to_ascii_lowercase()
}

fn full_path_name(path: &Path) -> Option<PathBuf> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut buf = vec![0u16; 32768];
    // SAFETY: NUL-terminated input and writable output buffer.
    let len = unsafe { GetFullPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buf), None) };
    if len == 0 || len as usize >= buf.len() {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(
        &buf[..len as usize],
    )))
}

pub fn paths_same_dir(a: &Path, b: &Path) -> bool {
    let ka = normalize_dir_key(a);
    let kb = normalize_dir_key(b);
    !ka.is_empty() && ka == kb
}

pub fn install_log_path(updates_dir: &Path, version: &str) -> PathBuf {
    updates_dir.join(format!("install-{version}.log"))
}

pub fn build_installer_command_line(
    installer_path: &Path,
    log_path: &Path,
    extra_args: &[String],
) -> String {
    let mut cmd = format!(
        "\"{}\" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /CLOSEAPP /UPDATE /LOG=\"{}\"",
        installer_path.display(),
        log_path.display()
    );
    for arg in extra_args {
        if let Some(&canonical) = ALLOWED_TEST_INSTALLER_ARGS
            .iter()
            .find(|&&allowed| allowed.eq_ignore_ascii_case(arg))
        {
            cmd.push(' ');
            cmd.push_str(canonical);
        }
    }
    cmd
}

pub fn write_pending(updates_dir: &Path, pending: &PendingUpdate) -> io::Result<()> {
    fs::create_dir_all(updates_dir)?;
    let dst = updates_dir.join(PENDING_FILE_NAME);
    let tmp = updates_dir.join("pending.json.tmp");
    let doc = json!({
        "from": pending.from,
        "to": pending.to,
        "installer": pending.installer,
        "sha256": pending.sha256,
        "size": pending.size,
        "started_at": pending.started_at,
        "log": pending.log,
    });
    let bytes = serde_json::to_vec_pretty(&doc)?;
    {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<u16>>()
    };
    let s = wide(&tmp);
    let d = wide(&dst);
    // SAFETY: live NUL-terminated UTF-16 paths.
    unsafe {
        MoveFileExW(
            PCWSTR(s.as_ptr()),
            PCWSTR(d.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(io::Error::other)
}

pub fn read_pending(updates_dir: &Path) -> Option<PendingUpdate> {
    let path = updates_dir.join(PENDING_FILE_NAME);
    let bytes = fs::read(path).ok()?;
    let doc: Value = serde_json::from_slice(&bytes).ok()?;
    Some(PendingUpdate {
        from: doc.get("from")?.as_str()?.to_owned(),
        to: doc.get("to")?.as_str()?.to_owned(),
        installer: doc.get("installer")?.as_str()?.to_owned(),
        sha256: doc.get("sha256")?.as_str()?.to_owned(),
        size: doc.get("size").and_then(Value::as_u64).unwrap_or(0),
        started_at: doc.get("started_at").and_then(Value::as_u64).unwrap_or(0),
        log: doc
            .get("log")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
    })
}

pub fn clear_pending(updates_dir: &Path) {
    let _ = fs::remove_file(updates_dir.join(PENDING_FILE_NAME));
}

/// Inspect `<updates_dir>\pending.json` after startup first frame.
/// - `current == to`: delete `pending.json` and the owned installer file -> `Completed`.
/// - `current > to`: silently delete `pending.json` and the owned installer file -> `Superseded`.
/// - `current < to`: retain marker & installer for About-page retry -> `Incomplete`.
/// - Missing or corrupt: remove corrupt marker -> `None`.
pub fn check_pending_on_startup(
    updates_dir: &Path,
    is_dev: bool,
    current_version: Version,
) -> PendingOutcome {
    let pending_path = updates_dir.join(PENDING_FILE_NAME);
    if !pending_path.exists() {
        return PendingOutcome::None;
    }
    let Some(pending) = read_pending(updates_dir) else {
        let _ = fs::remove_file(&pending_path);
        return PendingOutcome::None;
    };
    let Some(target) = Version::parse(&pending.to) else {
        let _ = fs::remove_file(&pending_path);
        return PendingOutcome::None;
    };
    if current_version >= target {
        let _ = fs::remove_file(&pending_path);
        // Only remove the installer if its filename strictly matches our naming scheme.
        if parse_owned_artifact(&pending.installer, is_dev).is_some() {
            let _ = fs::remove_file(updates_dir.join(&pending.installer));
        }
        if current_version == target {
            PendingOutcome::Completed {
                from: pending.from,
                to: pending.to,
            }
        } else {
            PendingOutcome::Superseded {
                from: pending.from,
                to: pending.to,
            }
        }
    } else {
        PendingOutcome::Incomplete(pending)
    }
}

/// Re-verify the installer while holding a `FILE_SHARE_READ`-only handle (denying concurrent
/// write/delete), write `pending.json`, and launch the installer (or write command line to stub).
/// `launch_exe_override` and `extra_installer_args` are Dev-only test hooks.
#[allow(clippy::too_many_arguments)]
pub fn verify_and_launch_installer(
    updates_dir: &Path,
    installer_path: &Path,
    from_version: &str,
    to_version: &str,
    expected_size: u64,
    expected_sha256: &str,
    signer_policy: &SignerPolicy,
    launch_stub: Option<&Path>,
    launch_exe_override: Option<&Path>,
    extra_installer_args: &[String],
) -> Result<LaunchResult, NetError> {
    // Hold FILE_SHARE_READ only (no write or delete sharing) from verification through CreateProcessW.
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(installer_path)
        .map_err(|e| NetError::Io(format!("open installer: {e}")))?;

    let actual_size = file
        .metadata()
        .map_err(|e| NetError::Io(format!("stat installer: {e}")))?
        .len();
    if actual_size != expected_size {
        return Err(NetError::SizeMismatch {
            expected: expected_size,
            actual: actual_size,
        });
    }

    let mut hasher = Sha256::new().map_err(|e| NetError::Io(e.to_string()))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| NetError::Io(format!("read installer: {e}")))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > expected_size {
            return Err(NetError::SizeMismatch {
                expected: expected_size,
                actual: total,
            });
        }
        hasher
            .update(&buf[..n])
            .map_err(|e| NetError::Io(e.to_string()))?;
    }
    if total != expected_size {
        return Err(NetError::SizeMismatch {
            expected: expected_size,
            actual: total,
        });
    }
    let actual_sha = hasher
        .finish_hex()
        .map_err(|e| NetError::Io(e.to_string()))?;
    if !actual_sha.eq_ignore_ascii_case(expected_sha256) {
        return Err(NetError::HashMismatch {
            expected: expected_sha256.to_ascii_lowercase(),
            actual: actual_sha,
        });
    }

    if let SignerPolicy::Require(fingerprints) = signer_policy {
        // Rewind the shared handle to offset 0 before WinVerifyTrust reads through it.
        file.seek(SeekFrom::Start(0))
            .map_err(|e| NetError::Io(format!("seek installer: {e}")))?;
        let sig = verify_signature(
            installer_path,
            Some(HANDLE(file.as_raw_handle())),
            fingerprints,
        );
        if !sig.is_verified() {
            return Err(NetError::Signature(sig));
        }
    }

    let log_path = install_log_path(updates_dir, to_version);
    let installer_name = installer_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_owned();
    let started_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let pending = PendingUpdate {
        from: from_version.to_owned(),
        to: to_version.to_owned(),
        installer: installer_name,
        sha256: expected_sha256.to_ascii_lowercase(),
        size: expected_size,
        started_at,
        log: log_path.to_string_lossy().into_owned(),
    };
    write_pending(updates_dir, &pending)
        .map_err(|e| NetError::Io(format!("write pending: {e}")))?;

    let extra_args = if oriel_core::build_info::is_dev(oriel_core::identity::CURRENT) {
        extra_installer_args
    } else {
        &[]
    };
    let command_line = build_installer_command_line(installer_path, &log_path, extra_args);

    if let Some(stub_path) = launch_stub {
        if let Some(parent) = stub_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(stub_path, command_line.as_bytes())
            .map_err(|e| NetError::Io(format!("write launch stub: {e}")))?;
        drop(file);
        return Ok(LaunchResult::Stubbed {
            command_line,
            pending,
        });
    }

    let (exe_to_spawn, spawn_cmd, no_window) = match launch_exe_override {
        Some(override_exe) => (
            override_exe,
            build_installer_command_line(override_exe, &log_path, extra_args),
            true,
        ),
        None => (installer_path, command_line.clone(), false),
    };
    let (pid, breakaway, process) = spawn_installer_process(exe_to_spawn, &spawn_cmd, no_window)?;
    // Release the read-only share lock only after CreateProcessW succeeded.
    drop(file);
    Ok(LaunchResult::Launched {
        pid,
        breakaway,
        command_line,
        process,
        pending,
    })
}

fn spawn_installer_process(
    exe_path: &Path,
    command_line: &str,
    no_window: bool,
) -> Result<(u32, bool, ProcessHandle), NetError> {
    let app_w: Vec<u16> = exe_path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut cmd_w: Vec<u16> = command_line.encode_utf16().chain(Some(0)).collect();
    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();
    let base_flags = if no_window {
        CREATE_NO_WINDOW
    } else {
        PROCESS_CREATION_FLAGS(0)
    };

    // SAFETY: NUL-terminated UTF-16 buffers (`cmd_w` is mutable as required by CreateProcessW).
    // Inherits the current environment block so isolated test environments propagate to Setup.
    let first = unsafe {
        CreateProcessW(
            PCWSTR(app_w.as_ptr()),
            PWSTR(cmd_w.as_mut_ptr()),
            None,
            None,
            false,
            CREATE_BREAKAWAY_FROM_JOB | base_flags,
            None,
            PCWSTR::null(),
            &si,
            &mut pi,
        )
    };
    let breakaway = match first {
        Ok(()) => true,
        Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => {
            let mut retry_cmd: Vec<u16> = command_line.encode_utf16().chain(Some(0)).collect();
            // SAFETY: retry without CREATE_BREAKAWAY_FROM_JOB when the parent job disallows breakaway.
            unsafe {
                CreateProcessW(
                    PCWSTR(app_w.as_ptr()),
                    PWSTR(retry_cmd.as_mut_ptr()),
                    None,
                    None,
                    false,
                    base_flags,
                    None,
                    PCWSTR::null(),
                    &si,
                    &mut pi,
                )
            }
            .map_err(|err| NetError::Io(format!("CreateProcessW retry failed: {err}")))?;
            false
        }
        Err(e) => return Err(NetError::Io(format!("CreateProcessW failed: {e}"))),
    };
    let pid = pi.dwProcessId;
    // SAFETY: close primary thread handle; retain `pi.hProcess` in `ProcessHandle` for caller wait.
    unsafe {
        let _ = CloseHandle(pi.hThread);
    }
    Ok((pid, breakaway, ProcessHandle(pi.hProcess)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let root = std::env::var_os("ORIEL_TEST_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"D:\codex\m10-4\test-tmp"));
        let dir = root.join(format!(
            "{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn installed_copy_matches_normalized_directories_case_insensitively() {
        let dir = temp_dir("install-dir");
        let exe = dir.join("OrielFolderDev.exe");
        let with_slash = PathBuf::from(format!("{}\\", dir.display()));
        assert!(is_installed_copy("unused", &exe, Some(&with_slash)));
        assert!(!is_installed_copy("unused", &exe, Some(&dir.join("other"))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pending_marker_completes_or_reports_incomplete() {
        let dir = temp_dir("pending");
        let installer_name = "OrielFolderDev-2.0.1-x64-Setup.exe";
        fs::write(dir.join(installer_name), b"installer").unwrap();
        let pending = PendingUpdate {
            from: "2.0.0".into(),
            to: "2.0.1".into(),
            installer: installer_name.into(),
            sha256: "0".repeat(64),
            size: 9,
            started_at: 1_700_000_000,
            log: dir.join("install-2.0.1.log").to_string_lossy().into_owned(),
        };
        write_pending(&dir, &pending).unwrap();

        // Still on 2.0.0 -> Incomplete, keeps pending.json and installer.
        assert_eq!(
            check_pending_on_startup(&dir, true, Version::parse("2.0.0").unwrap()),
            PendingOutcome::Incomplete(pending.clone())
        );
        assert!(dir.join(PENDING_FILE_NAME).exists());
        assert!(dir.join(installer_name).exists());

        // Now on 2.0.1 -> Completed, deletes both pending.json and installer.
        assert_eq!(
            check_pending_on_startup(&dir, true, Version::parse("2.0.1").unwrap()),
            PendingOutcome::Completed {
                from: "2.0.0".into(),
                to: "2.0.1".into(),
            }
        );
        assert!(!dir.join(PENDING_FILE_NAME).exists());
        assert!(!dir.join(installer_name).exists());

        // Newer version (2.0.2 > 2.0.1) -> Superseded, silently deletes pending.json and installer.
        fs::write(dir.join(installer_name), b"installer").unwrap();
        write_pending(&dir, &pending).unwrap();
        assert_eq!(
            check_pending_on_startup(&dir, true, Version::parse("2.0.2").unwrap()),
            PendingOutcome::Superseded {
                from: "2.0.0".into(),
                to: "2.0.1".into(),
            }
        );
        assert!(!dir.join(PENDING_FILE_NAME).exists());
        assert!(!dir.join(installer_name).exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsigned_launch_rejects_changed_bytes_or_length_before_writing_stub() {
        let dir = temp_dir("launch-changed");
        let installer = dir.join("OrielFolderDev-2.0.1-x64-Setup.exe");
        let stub = dir.join("launch.txt");
        let sha = Sha256::hash_bytes_hex(b"abc").unwrap();
        let launch = || {
            verify_and_launch_installer(
                &dir,
                &installer,
                "2.0.0",
                "2.0.1",
                3,
                &sha,
                &SignerPolicy::Skip,
                Some(&stub),
                None,
                &[],
            )
        };
        fs::write(&installer, b"abd").unwrap();
        assert!(matches!(launch(), Err(NetError::HashMismatch { .. })));
        fs::write(&installer, b"abcd").unwrap();
        assert!(matches!(launch(), Err(NetError::SizeMismatch { .. })));
        assert!(!stub.exists());
        assert!(!dir.join(PENDING_FILE_NAME).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn verify_and_launch_stub_writes_complete_command_line_and_pending() {
        let dir = temp_dir("launch-stub");
        let installer = dir.join("OrielFolderDev-2.0.1-x64-Setup.exe");
        let payload = b"fake installer payload";
        fs::write(&installer, payload).unwrap();
        let sha = Sha256::hash_bytes_hex(payload).unwrap();
        let stub = dir.join("launch.cmd.txt");

        let res = verify_and_launch_installer(
            &dir,
            &installer,
            "2.0.0",
            "2.0.1",
            payload.len() as u64,
            &sha,
            &SignerPolicy::Skip,
            Some(&stub),
            None,
            &[],
        )
        .unwrap();
        let LaunchResult::Stubbed { command_line, .. } = res else {
            panic!("expected stubbed launch");
        };
        let written = fs::read_to_string(&stub).unwrap();
        assert_eq!(written, command_line);
        for flag in [
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/SP-",
            "/CLOSEAPP",
            "/UPDATE",
            "/LOG=",
        ] {
            assert!(written.contains(flag), "missing {flag} in {written}");
        }
        let pending = read_pending(&dir).unwrap();
        assert_eq!(pending.from, "2.0.0");
        assert_eq!(pending.to, "2.0.1");
        assert_eq!(pending.sha256, sha);
        assert_eq!(pending.size, payload.len() as u64);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn verify_and_launch_rewinds_shared_handle_for_authenticode_signature_check() {
        use super::super::verify::{inspect_leaf_fingerprint, SignatureStatus};

        let sample = std::env::var_os("ORIEL_TEST_SIGNED_SAMPLE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"D:\project\Orielfolder\.tools\InnoSetup\ISCC.exe"));
        assert!(
            sample.is_file(),
            "Signed Authenticode sample not found at {}",
            sample.display()
        );
        let dir = temp_dir("launch-signed");
        let copy = dir.join("OrielFolderDev-2.0.1-x64-Setup.exe");
        fs::copy(&sample, &copy).unwrap();
        let bytes = fs::read(&copy).unwrap();
        let sha = Sha256::hash_bytes_hex(&bytes).unwrap();
        let actual_fp = inspect_leaf_fingerprint(&copy).unwrap();
        let other_fp = if actual_fp.starts_with('0') {
            "f".repeat(64)
        } else {
            "0".repeat(64)
        };
        let stub = dir.join("signed-stub.txt");

        // Matching signer passes through SHA-256 + rewind + WinVerifyTrust on the same handle.
        let ok = verify_and_launch_installer(
            &dir,
            &copy,
            "2.0.0",
            "2.0.1",
            bytes.len() as u64,
            &sha,
            &SignerPolicy::Require(vec![actual_fp.clone()]),
            Some(&stub),
            None,
            &[],
        )
        .unwrap();
        assert!(matches!(ok, LaunchResult::Stubbed { .. }));
        assert!(stub.is_file());

        // Mismatched signer returns UntrustedSigner.
        let err = verify_and_launch_installer(
            &dir,
            &copy,
            "2.0.0",
            "2.0.1",
            bytes.len() as u64,
            &sha,
            &SignerPolicy::Require(vec![other_fp]),
            Some(&stub),
            None,
            &[],
        )
        .unwrap_err();
        assert_eq!(
            err,
            NetError::Signature(SignatureStatus::UntrustedSigner { actual: actual_fp })
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_installer_args_allowlist_accepts_m10testfail_and_rejects_disallowed_values() {
        // Exact & case-insensitive allowlisted switch is accepted and deduplicated.
        let ok = parse_test_installer_args("/M10TESTFAIL /m10testfail");
        assert_eq!(ok.accepted, vec!["/M10TESTFAIL".to_owned()]);
        assert!(ok.rejected.is_empty());

        // Disallowed switches, quotes, NUL bytes, and control chars are rejected.
        let mixed = parse_test_installer_args(
            "/DIR=C:\\x /ALLOWDOWNGRADE \"/M10TESTFAIL\" '/M10TESTFAIL' /M10TESTFAIL\0 /M10TESTFAIL\t/X /M10TESTFAIL",
        );
        assert_eq!(mixed.accepted, vec!["/M10TESTFAIL".to_owned()]);
        assert_eq!(
            mixed.rejected,
            vec![
                "/DIR=C:\\x",
                "/ALLOWDOWNGRADE",
                "\"/M10TESTFAIL\"",
                "'/M10TESTFAIL'",
                "/M10TESTFAIL\0",
                "/M10TESTFAIL\t/X",
            ]
        );

        // Command-line builder appends only allowlisted switches at the end and ignores anything else.
        let dir = temp_dir("launch-extra-args");
        let installer = dir.join("OrielFolderDev-2.0.1-x64-Setup.exe");
        let log = dir.join("install-2.0.1.log");
        let cmd_ok = build_installer_command_line(&installer, &log, &mixed.accepted);
        assert!(cmd_ok.ends_with(" /M10TESTFAIL"), "{cmd_ok}");

        let cmd_blocked = build_installer_command_line(
            &installer,
            &log,
            &[
                "/DIR=C:\\x".to_owned(),
                "/ALLOWDOWNGRADE".to_owned(),
                "\"/M10TESTFAIL\"".to_owned(),
                "/M10TESTFAIL\0".to_owned(),
            ],
        );
        assert!(!cmd_blocked.contains("/DIR="), "{cmd_blocked}");
        assert!(!cmd_blocked.contains("/ALLOWDOWNGRADE"), "{cmd_blocked}");
        assert!(!cmd_blocked.contains("/M10TESTFAIL"), "{cmd_blocked}");

        // End-to-end via verify_and_launch_installer stub appends /M10TESTFAIL.
        let payload = b"extra-args-installer-payload";
        fs::write(&installer, payload).unwrap();
        let sha = Sha256::hash_bytes_hex(payload).unwrap();
        let stub = dir.join("extra-args-stub.txt");
        let res = verify_and_launch_installer(
            &dir,
            &installer,
            "2.0.0",
            "2.0.1",
            payload.len() as u64,
            &sha,
            &SignerPolicy::Skip,
            Some(&stub),
            None,
            &ok.accepted,
        )
        .unwrap();
        let LaunchResult::Stubbed { command_line, .. } = res else {
            panic!("expected stubbed launch");
        };
        assert!(command_line.ends_with(" /M10TESTFAIL"), "{command_line}");
        assert_eq!(fs::read_to_string(&stub).unwrap(), command_line);

        let _ = fs::remove_dir_all(&dir);
    }
}
