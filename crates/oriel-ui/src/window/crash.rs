//! Hooks are installed with the logger; events and worker start after first_frame.
use oriel_core::{crash_files::dump_filename, log::fatal, paths::AppPaths};
use std::{
    fs::OpenOptions,
    io::{self, Seek},
    os::windows::io::AsRawHandle,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
        OnceLock,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::*,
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
                // SAFETY: event remains live for process lifetime; only crash code waits.
                if unsafe { WaitForSingleObject(HANDLE(worker.request as *mut _), INFINITE) }
                    == WAIT_OBJECT_0
                {
                    write_dump(r);
                    // SAFETY: process-lifetime event; signals that exception pointers are no longer used.
                    unsafe {
                        let _ = SetEvent(HANDLE(worker.done as *mut _));
                    }
                }
            }
        });
    if worker.is_ok() {
        if let Some(r) = REPORTER.get() {
            if let Some(worker) = r.worker.get() {
                worker.active.store(true, Ordering::Release);
            }
        }
    }
    worker.map(|_| ()).map_err(io::Error::other)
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
    let result = (|| -> io::Result<()> {
        let dir = r.paths.ensure_dumps()?;
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_secs();
        let path = dir.join(dump_filename(seconds, std::process::id()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        let exception = MINIDUMP_EXCEPTION_INFORMATION {
            ThreadId: r.thread.load(Ordering::Acquire),
            ExceptionPointers: r.exception.load(Ordering::Acquire) as *mut _,
            ClientPointers: BOOL(0),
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
                        GetCurrentProcess(),
                        std::process::id(),
                        HANDLE(file.as_raw_handle()),
                        MiniDumpNormal | MiniDumpWithThreadInfo | MiniDumpWithUnloadedModules,
                        exception,
                        None,
                        None,
                    )
                };
                if let Err(error) = &result {
                    fatal(&format!(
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
                    fatal(&format!("minidump succeeded on attempt {attempt}"));
                }
                Ok(())
            }
            Err(error) => {
                // Only this create_new-owned failed dump: discard any partial
                // bytes, close its handle, then remove the empty file.
                if let Err(cleanup) = file.set_len(0) {
                    fatal(&format!("minidump truncate failed: {cleanup}"));
                }
                drop(file);
                if let Err(cleanup) = std::fs::remove_file(&path) {
                    fatal(&format!("minidump cleanup failed: {cleanup}"));
                }
                Err(error)
            }
        }
    })();
    match result {
        Ok(()) => fatal("minidump written"),
        Err(e) => fatal(&format!("minidump failed: {e}")),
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
            RaiseException(0xc0000005, 0, None);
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
                active: AtomicBool::new(true)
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
