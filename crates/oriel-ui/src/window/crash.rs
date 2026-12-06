//! Hooks are installed with the logger; dump supervision starts after first_frame.
use oriel_core::{crash_files::dump_filename, log::fatal, paths::AppPaths};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek},
    os::windows::{ffi::OsStrExt, io::AsRawHandle},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
        OnceLock,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::*,
    Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS},
    System::{Diagnostics::Debug::*, Threading::*},
};

struct Reporter {
    paths: AppPaths,
    exception: AtomicUsize,
    thread: AtomicU32,
    started: AtomicBool,
    worker: OnceLock<Worker>,
}
struct Worker {
    request: usize,
    done: usize,
    active: AtomicBool,
    executable: PathBuf,
}
static REPORTER: OnceLock<Reporter> = OnceLock::new();

/// No thread, event, disk I/O or DbgHelp load on this startup path.
pub fn install(paths: AppPaths) -> io::Result<()> {
    if REPORTER
        .set(Reporter {
            paths,
            exception: AtomicUsize::new(0),
            thread: AtomicU32::new(0),
            started: AtomicBool::new(false),
            worker: OnceLock::new(),
        })
        .is_err()
    {
        return Err(io::Error::other("crash reporter already installed"));
    }
    // SAFETY: callback has the Win32 ABI and remains in the executable for its lifetime.
    unsafe {
        SetUnhandledExceptionFilter(Some(exception_filter));
    }
    std::panic::set_hook(Box::new(|info| {
        fatal(&format!(
            "panic thread={:?}: {info}",
            std::thread::current().name()
        ));
        report(std::ptr::null_mut());
    }));
    Ok(())
}

pub fn start_worker() -> io::Result<()> {
    let r = REPORTER
        .get()
        .ok_or_else(|| io::Error::other("crash hooks not installed"))?;
    // Resolve this before a crash: GetModuleFileName can need the loader lock.
    let executable = std::env::current_exe()?;
    // SAFETY: unnamed, process-owned events, retained until process exit so the
    // exception filter and detached dump thread never see a closed handle.
    let (request, done) = unsafe {
        let request = CreateEventW(None, false, false, None).map_err(io::Error::other)?;
        match CreateEventW(None, true, false, None) {
            Ok(done) => (request, done),
            Err(e) => {
                let _ = CloseHandle(request);
                return Err(io::Error::other(e));
            }
        }
    };
    if r.worker
        .set(Worker {
            request: request.0 as usize,
            done: done.0 as usize,
            active: AtomicBool::new(false),
            executable,
        })
        .is_err()
    {
        // SAFETY: these handles were not published; dispose only this failed install.
        unsafe {
            let _ = CloseHandle(request);
            let _ = CloseHandle(done);
        }
        return Err(io::Error::other("dump worker already initialized"));
    }
    let worker = std::thread::Builder::new()
        .name("crash-dump".into())
        .spawn(|| {
            if let Some(r) = REPORTER.get() {
                let Some(worker) = r.worker.get() else { return };
                worker.active.store(true, Ordering::Release);
                // SAFETY: event remains live for process lifetime; only crash code waits.
                if unsafe { WaitForSingleObject(HANDLE(worker.request as *mut _), INFINITE) }
                    == WAIT_OBJECT_0
                {
                    write_dump_external(r, worker);
                    // SAFETY: process-lifetime event; signals that exception pointers are no longer used.
                    unsafe {
                        let _ = SetEvent(HANDLE(worker.done as *mut _));
                    }
                }
            }
        });
    worker.map(|_| ()).map_err(io::Error::other)
}

const HELPER_ARG: &str = "--oriel-crash-dump";

/// Internal same-executable helper, dispatched from the existing argument parse
/// before normal startup. It opens no window, logger, settings or instance mutex.
pub fn run_helper(args: &[std::ffi::OsString]) -> Option<u8> {
    if args.first().is_none_or(|arg| arg != HELPER_ARG) {
        return None;
    }
    let result = (|| -> io::Result<()> {
        if args.len() != 4 {
            return Err(io::Error::other("invalid crash-dump request"));
        }
        let parse = |index: usize| -> io::Result<u64> {
            args[index]
                .to_str()
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| io::Error::other("invalid crash-dump identifier"))
        };
        let pid = u32::try_from(parse(1)?).map_err(io::Error::other)?;
        let thread = u32::try_from(parse(2)?).map_err(io::Error::other)?;
        let exception = usize::try_from(parse(3)?).map_err(io::Error::other)?;
        // SAFETY: read-only process access. The supervising parent keeps its
        // faulting thread parked while these remote exception pointers are used.
        let process =
            unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid) }
                .map_err(io::Error::other)?;
        // All output I/O stays in this disposable helper. Publish only a closed,
        // flushed dump; a killed writer can leave a .partial for diagnosis.
        let result = (|| {
            let (mut file, path) = create_dump(&AppPaths::new()?, pid, true)?;
            let result = write_dump_to(
                &mut file,
                process,
                pid,
                thread,
                exception,
                true,
                |message| eprintln!("{message}"),
            );
            if let Err(error) = result {
                discard_dump(file, &path);
                return Err(error);
            }
            drop(file);
            #[cfg(test)]
            if std::env::var_os("ORIEL_TEST_STALLED_HELPER").is_some() {
                let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
                std::fs::write(
                    base.join("stalled-helper-pid"),
                    std::process::id().to_string(),
                )
                .unwrap();
                std::thread::sleep(Duration::from_secs(60));
            }
            let published = path.with_extension("");
            let from: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let to: Vec<_> = published.as_os_str().encode_wide().chain(Some(0)).collect();
            // SAFETY: NUL-terminated paths remain live for this call. No replace
            // flag: never overwrite an existing dump, even on filename collision.
            let result = unsafe {
                MoveFileExW(
                    windows::core::PCWSTR(from.as_ptr()),
                    windows::core::PCWSTR(to.as_ptr()),
                    MOVE_FILE_FLAGS(0),
                )
            }
            .map_err(io::Error::other);
            if result.is_err() {
                let _ = std::fs::remove_file(path);
            }
            result
        })();
        // SAFETY: this helper owns the OpenProcess handle.
        unsafe {
            let _ = CloseHandle(process);
        }
        result
    })();
    if let Err(error) = &result {
        eprintln!("minidump failed: {error}");
    }
    Some(u8::from(result.is_err()))
}

fn write_dump_external(r: &Reporter, worker: &Worker) {
    let result = (|| -> io::Result<()> {
        let mut command = Command::new(&worker.executable);
        let request = [
            std::process::id().to_string(),
            r.thread.load(Ordering::Acquire).to_string(),
            r.exception.load(Ordering::Acquire).to_string(),
        ];
        #[cfg(not(test))]
        command.arg(HELPER_ARG).args(&request);
        #[cfg(test)]
        command
            .args([
                "--exact",
                "window::crash::tests::dump_helper_child",
                "--nocapture",
            ])
            .env("ORIEL_TEST_DUMP_REQUEST", request.join(" "));
        let start = std::time::Instant::now();
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        loop {
            let status = match child.try_wait() {
                Ok(status) => status,
                Err(error) => {
                    if let Err(cleanup) = child.kill() {
                        fatal(&format!("dump helper termination failed: {cleanup}"));
                    }
                    return Err(error);
                }
            };
            if let Some(status) = status {
                let mut message = String::new();
                if let Some(stderr) = child.stderr.take() {
                    let _ = stderr.take(4096).read_to_string(&mut message);
                }
                if !message.is_empty() {
                    fatal(message.trim());
                }
                if status.success() {
                    return Ok(());
                }
                return Err(io::Error::other(format!(
                    "dump helper {status}: {}",
                    message.trim()
                )));
            }
            // Leave room for cleanup and the existing 10-second report wait.
            // Only this supervisor's own child can be killed here.
            if start.elapsed() >= Duration::from_secs(9) {
                if let Err(cleanup) = child.kill() {
                    fatal(&format!("dump helper termination failed: {cleanup}"));
                }
                // TerminateProcess is asynchronous. Drop our handles without
                // an unbounded wait on pending I/O in the terminated helper.
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "dump helper timed out",
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    })();
    match result {
        Ok(()) => fatal("minidump written"),
        Err(error) => fatal(&format!("minidump failed: {error}")),
    }
}

/// Three total attempts; the caller's existing report() wait caps this entire
/// worker operation. Injected actions keep the policy test independent of DbgHelp.
fn retry_dump(
    mut write: impl FnMut(u32) -> io::Result<()>,
    mut pause: impl FnMut(),
) -> io::Result<u32> {
    let mut attempt = 1;
    loop {
        match write(attempt) {
            Ok(()) => return Ok(attempt),
            Err(error) if attempt == 3 => return Err(error),
            Err(_) => {
                pause();
                attempt += 1;
            }
        }
    }
}

fn write_dump(r: &Reporter) {
    let result = (|| {
        let (mut file, path) = create_dump(&r.paths, std::process::id(), false)?;
        // SAFETY: the pseudo-handle remains valid for this process's lifetime.
        let result = write_dump_to(
            &mut file,
            unsafe { GetCurrentProcess() },
            std::process::id(),
            r.thread.load(Ordering::Acquire),
            r.exception.load(Ordering::Acquire),
            false,
            fatal,
        );
        if result.is_err() {
            discard_dump(file, &path);
        }
        result
    })();
    match result {
        Ok(()) => fatal("minidump written"),
        Err(e) => fatal(&format!("minidump failed: {e}")),
    }
}

fn create_dump(paths: &AppPaths, pid: u32, partial: bool) -> io::Result<(File, PathBuf)> {
    let dir = paths.ensure_dumps()?;
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs();
    let name = dump_filename(seconds, pid);
    let path = dir.join(if partial {
        format!("{name}.partial")
    } else {
        name
    });
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    Ok((file, path))
}

fn discard_dump(file: File, path: &std::path::Path) {
    // Only the file this invocation create_new-owned. External output cleanup
    // runs inside the helper; its supervisor never performs file I/O.
    if let Err(cleanup) = file.set_len(0) {
        fatal(&format!("minidump truncate failed: {cleanup}"));
    }
    drop(file);
    if let Err(cleanup) = std::fs::remove_file(path) {
        fatal(&format!("minidump cleanup failed: {cleanup}"));
    }
}

fn write_dump_to(
    file: &mut File,
    process: HANDLE,
    pid: u32,
    thread: u32,
    pointers: usize,
    remote: bool,
    mut log: impl FnMut(&str),
) -> io::Result<()> {
    let exception = MINIDUMP_EXCEPTION_INFORMATION {
        ThreadId: thread,
        ExceptionPointers: pointers as *mut _,
        ClientPointers: BOOL::from(remote),
    };
    let exception = (!exception.ExceptionPointers.is_null()).then_some(&exception as *const _);
    let result = retry_dump(
        |attempt| {
            if attempt > 1 {
                file.set_len(0)?;
                file.rewind()?;
            }
            // SAFETY: same live owned file handle on every attempt. report() keeps
            // exception pointers parked and the existing 10-s wait is not reset.
            let result = unsafe {
                MiniDumpWriteDump(
                    process,
                    pid,
                    HANDLE(file.as_raw_handle()),
                    MiniDumpNormal | MiniDumpWithThreadInfo | MiniDumpWithUnloadedModules,
                    exception,
                    None,
                    None,
                )
            };
            if let Err(error) = &result {
                log(&format!(
                    "minidump attempt {attempt} failed: HRESULT=0x{:08X}: {error}",
                    error.code().0 as u32
                ));
            }
            result.map_err(io::Error::other)
        },
        || std::thread::sleep(Duration::from_millis(50)),
    );
    match result {
        Ok(attempt) => {
            file.sync_all()?;
            if attempt > 1 {
                log(&format!("minidump succeeded on attempt {attempt}"));
            }
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn report(exception: *mut EXCEPTION_POINTERS) {
    let _ = super::tray::remove();
    let Some(r) = REPORTER.get() else { return };
    if r.started.swap(true, Ordering::AcqRel) {
        return;
    }
    r.exception.store(exception as usize, Ordering::Release);
    // SAFETY: querying this thread ID needs no handle or additional invariant.
    r.thread
        .store(unsafe { GetCurrentThreadId() }, Ordering::Release);
    // SAFETY: events remain live through process exit. Only a crash waits here;
    // retaining this stack until worker completion preserves exception pointers.
    // On timeout, report returns only to a terminal path: the filter immediately
    // returns EXCEPTION_EXECUTE_HANDLER, or the panic hook proceeds to abort.
    // Process exit stops the worker too; exception pointers are not reused by
    // normal application execution after this timeout.
    unsafe {
        if let Some(worker) = r.worker.get().filter(|w| w.active.load(Ordering::Acquire)) {
            if SetEvent(HANDLE(worker.request as *mut _)).is_ok() {
                // A writer blocked on the faulting thread's loader lock must not
                // prevent termination. Keep DbgHelp lazy; bound only this wait.
                if WaitForSingleObject(HANDLE(worker.done as *mut _), 10_000) == WAIT_TIMEOUT {
                    fatal("minidump timed out");
                }
            } else {
                write_dump(r);
            }
        } else {
            write_dump(r);
        }
    }
}

unsafe extern "system" fn exception_filter(exception: *const EXCEPTION_POINTERS) -> i32 {
    fatal("unhandled exception");
    report(exception as *mut _);
    1 // EXCEPTION_EXECUTE_HANDLER
}

#[cfg(not(feature = "release"))]
pub fn trigger(kind: &str) {
    if kind == "panic" {
        panic!("Dev crash-test panic");
    }
    // SAFETY: explicitly requested Dev-only crash injection. A committed PAGE_NOACCESS
    // allocation gives a real access violation without Rust null-reference UB.
    unsafe {
        use windows::Win32::System::Memory::*;
        let ptr = VirtualAlloc(None, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_NOACCESS) as *mut u8;
        if ptr.is_null() {
            RaiseException(0xc0000005, 0, None); // non-colour: STATUS_ACCESS_VIOLATION used by the Dev crash hook
        } else {
            std::ptr::write_volatile(ptr, 1);
        }
    }
}

#[cfg(all(test, not(feature = "release")))]
mod tests {
    use super::*;
    use oriel_core::{
        log::{install_global, Logger},
        perf::ProcessClock,
    };
    use std::{fs, path::PathBuf, process::Command};

    static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    #[test]
    fn dump_retry_is_bounded_and_waits_only_between_failed_attempts() {
        use std::cell::Cell;
        for failures in 0..=3 {
            let calls = Cell::new(0);
            let pauses = Cell::new(0);
            let result = retry_dump(
                |attempt| {
                    calls.set(calls.get() + 1);
                    if attempt <= failures {
                        Err(io::Error::other(format!("failed {attempt}")))
                    } else {
                        Ok(())
                    }
                },
                || pauses.set(pauses.get() + 1),
            );
            assert_eq!(calls.get(), (failures + 1).min(3));
            assert_eq!(pauses.get(), failures.min(2));
            if failures == 3 {
                assert_eq!(result.unwrap_err().to_string(), "failed 3");
            } else {
                assert_eq!(result.unwrap(), failures + 1);
            }
        }
    }

    #[test]
    fn timed_out_dump_child() {
        if std::env::var_os("ORIEL_TEST_STALLED_DUMP").is_none() {
            return;
        }
        let paths = AppPaths::new().unwrap();
        let log = Logger::open(&paths, ProcessClock::new().unwrap()).unwrap();
        install_global(&log);
        install(paths).unwrap();
        // SAFETY: test-owned events, kept live until the child process exits.
        // An active worker with no consumer simulates a loader-lock-stalled writer.
        let (request, done) = unsafe {
            (
                CreateEventW(None, false, false, None).unwrap(),
                CreateEventW(None, true, false, None).unwrap(),
            )
        };
        assert!(REPORTER
            .get()
            .unwrap()
            .worker
            .set(Worker {
                request: request.0 as usize,
                done: done.0 as usize,
                active: AtomicBool::new(true),
                executable: std::env::current_exe().unwrap(),
            })
            .is_ok());
        trigger("av");
    }

    #[test]
    fn stalled_dump_worker_times_out_logs_and_terminates_the_faulting_process() {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../build/crash-timeout-tests")
            .join(format!(
                "{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        fs::create_dir_all(base.parent().unwrap()).unwrap();
        fs::create_dir(&base).unwrap();
        let start = std::time::Instant::now();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "window::crash::tests::timed_out_dump_child",
                "--nocapture",
            ])
            .env("ORIEL_TEST_STALLED_DUMP", "1")
            .env("LOCALAPPDATA", &base)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if start.elapsed() > std::time::Duration::from_secs(15) {
                // Stop only this test-owned child if the regression would hang forever.
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("faulting process waited forever for the dump worker");
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        };
        assert!(!status.success());
        assert!(start.elapsed() >= std::time::Duration::from_secs(9));
        let paths = AppPaths::from_local_app_data(base);
        let log = fs::read_dir(paths.logs())
            .unwrap()
            .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
            .collect::<String>();
        assert!(log.contains("minidump timed out"), "{log}");
    }

    #[test]
    fn early_crash_child() {
        let Some(kind) = std::env::var_os("ORIEL_TEST_EARLY_CRASH") else {
            return;
        };
        let paths = AppPaths::new().unwrap();
        let log = Logger::open(&paths, ProcessClock::new().unwrap()).unwrap();
        install_global(&log);
        install(paths).unwrap();
        // No HWND, events or dump worker have been created.
        trigger(&kind.to_string_lossy());
    }

    #[test]
    fn dump_helper_child() {
        let Ok(request) = std::env::var("ORIEL_TEST_DUMP_REQUEST") else {
            return;
        };
        let args = std::iter::once(HELPER_ARG)
            .chain(request.split_whitespace())
            .map(std::ffi::OsString::from)
            .collect::<Vec<_>>();
        let code = run_helper(&args).unwrap();
        std::process::exit(i32::from(code));
    }

    #[test]
    fn external_helper_timeout_child() {
        if std::env::var_os("ORIEL_TEST_STALLED_HELPER").is_none() {
            return;
        }
        let paths = AppPaths::new().unwrap();
        let log = Logger::open(&paths, ProcessClock::new().unwrap()).unwrap();
        install_global(&log);
        install(paths).unwrap();
        start_worker().unwrap();
        let ready_deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !REPORTER
            .get()
            .unwrap()
            .worker
            .get()
            .unwrap()
            .active
            .load(Ordering::Acquire)
        {
            assert!(
                std::time::Instant::now() < ready_deadline,
                "dump supervisor did not start"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        trigger("av");
    }

    #[test]
    fn stalled_helper_is_terminated_without_publishing_an_unfinished_dump() {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../build/crash-helper-timeout-tests")
            .join(format!(
                "{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        fs::create_dir_all(base.parent().unwrap()).unwrap();
        fs::create_dir(&base).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "window::crash::tests::external_helper_timeout_child",
            ])
            .env("ORIEL_TEST_STALLED_HELPER", "1")
            .env("LOCALAPPDATA", &base)
            .env("ORIEL_INSTANCE_SCOPE", base.file_name().unwrap())
            .env("ORIEL_INDEX_ROOTS", &base)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let start = std::time::Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if start.elapsed() > Duration::from_secs(15) {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!(
                    "helper timeout did not terminate parent: {}",
                    base.display()
                );
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        assert!(!status.success());
        let pid: u32 = fs::read_to_string(base.join("stalled-helper-pid"))
            .unwrap()
            .parse()
            .unwrap();
        // SAFETY: read-only liveness query of the PID recorded by this child.
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                let state = WaitForSingleObject(process, 500);
                let _ = CloseHandle(process);
                assert_eq!(state, WAIT_OBJECT_0, "helper {pid} survived its supervisor");
            }
        }
        let paths = AppPaths::from_local_app_data(&base);
        let files = fs::read_dir(paths.dumps())
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(files.len(), 1, "{files:?}");
        assert!(
            files[0].to_string_lossy().ends_with(".dmp.partial"),
            "{files:?}"
        );
        let logs = fs::read_dir(paths.logs())
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect::<String>();
        assert!(logs.contains("dump helper timed out"), "{logs}");
    }

    #[test]
    fn loader_lock_crash_child() {
        if std::env::var_os("ORIEL_TEST_LOADER_LOCK_CRASH").is_none() {
            return;
        }
        let paths = AppPaths::new().unwrap();
        let log = Logger::open(&paths, ProcessClock::new().unwrap()).unwrap();
        install_global(&log);
        install(paths).unwrap();
        start_worker().unwrap();
        let ready_deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !REPORTER
            .get()
            .unwrap()
            .worker
            .get()
            .unwrap()
            .active
            .load(Ordering::Acquire)
        {
            assert!(
                std::time::Instant::now() < ready_deadline,
                "dump supervisor did not start"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        // SAFETY: a child-only regression. Keep the loader lock on the faulting
        // thread until process termination, as a failing DLL initializer would.
        unsafe {
            use windows::{core::s, Win32::System::LibraryLoader::*};
            let ntdll = GetModuleHandleW(windows::core::w!("ntdll.dll")).unwrap();
            let lock = GetProcAddress(ntdll, s!("LdrLockLoaderLock")).unwrap();
            let lock: unsafe extern "system" fn(u32, *mut u32, *mut usize) -> i32 =
                std::mem::transmute(lock);
            let mut disposition = 0;
            let mut cookie = 0;
            assert!(lock(0, &mut disposition, &mut cookie) >= 0);
            trigger("av");
        }
    }

    #[test]
    fn crash_while_holding_loader_lock_writes_dump_and_terminates() {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../build/loader-lock-crash-tests")
            .join(format!(
                "{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        fs::create_dir_all(base.parent().unwrap()).unwrap();
        fs::create_dir(&base).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "window::crash::tests::loader_lock_crash_child",
                "--nocapture",
            ])
            .env("ORIEL_TEST_LOADER_LOCK_CRASH", "1")
            .env("LOCALAPPDATA", &base)
            .env("ORIEL_INSTANCE_SCOPE", base.file_name().unwrap())
            .env("ORIEL_INDEX_ROOTS", &base)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let start = std::time::Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if start.elapsed() > Duration::from_secs(15) {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("loader-lock crash did not terminate: {}", base.display());
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        assert!(!status.success());
        let paths = AppPaths::from_local_app_data(base);
        let dumps = fs::read_dir(paths.dumps())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(dumps.len(), 1, "{dumps:?}");
        let dump = fs::read(&dumps[0]).unwrap();
        assert!(dump.starts_with(b"MDMP"));
        // Verify remote EXCEPTION_POINTERS were read from the target process,
        // rather than accepting just a valid header with a missing exception.
        let u32_at = |offset| u32::from_le_bytes(dump[offset..offset + 4].try_into().unwrap());
        let directory = u32_at(12) as usize;
        let exception = (0..u32_at(8) as usize)
            .map(|index| directory + index * 12)
            .find(|&entry| u32_at(entry) == 6)
            .expect("missing exception stream");
        assert_eq!(u32_at(u32_at(exception + 8) as usize + 8), 0xc0000005); // non-colour: STATUS_ACCESS_VIOLATION used by the Dev crash hook
        let logs = fs::read_dir(paths.logs())
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect::<String>();
        assert!(logs.contains("minidump written"), "{logs}");
    }

    #[test]
    fn hooks_capture_panic_and_av_before_any_window_or_worker_exists() {
        for kind in ["panic", "av"] {
            let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../build/early-crash-tests")
                .join(format!(
                    "{kind}-{}-{}-{}",
                    std::process::id(),
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap()
                        .as_nanos(),
                    NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                ));
            fs::create_dir_all(base.parent().unwrap()).unwrap();
            fs::create_dir(&base).unwrap();
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "window::crash::tests::early_crash_child",
                    "--nocapture",
                ])
                .env("ORIEL_TEST_EARLY_CRASH", kind)
                .env("LOCALAPPDATA", &base)
                .output()
                .unwrap();
            assert!(!output.status.success(), "{kind} did not crash");
            let paths = AppPaths::from_local_app_data(&base);
            let dumps = fs::read_dir(paths.dumps())
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect::<Vec<_>>();
            assert_eq!(dumps.len(), 1);
            assert!(fs::read(&dumps[0]).unwrap().starts_with(b"MDMP"));
            let log = fs::read_dir(paths.logs())
                .unwrap()
                .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
                .collect::<String>();
            assert!(
                log.contains(if kind == "panic" {
                    "panic"
                } else {
                    "unhandled exception"
                }),
                "{log}"
            );
        }
    }
}
