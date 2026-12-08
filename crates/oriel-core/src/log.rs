//! Per-launch logging with immediate OS visibility and age/count retention.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::{paths::AppPaths, perf::ProcessClock};

pub struct LogFile {
    pub path: PathBuf,
    pub modified: SystemTime,
}

/// Delete the union of files older than seven days and files outside the newest 50.
pub fn files_to_delete(files: &[LogFile], now: SystemTime) -> Vec<PathBuf> {
    retention_deletions(files, now, 50)
}

fn retention_deletions(files: &[LogFile], now: SystemTime, keep: usize) -> Vec<PathBuf> {
    let mut newest: Vec<_> = files.iter().collect();
    newest.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    newest
        .into_iter()
        .enumerate()
        .filter(|(i, file)| {
            *i >= keep
                || now
                    .duration_since(file.modified)
                    .is_ok_and(|age| age > Duration::from_secs(7 * 86400))
        })
        .map(|(_, file)| file.path.clone())
        .collect()
}

/// UTC filename; Gregorian conversion uses March-based 400-year eras.
pub fn log_filename(unix_seconds: u64, pid: u32) -> String {
    let days = unix_seconds / 86400 + 719468;
    let era = days / 146097;
    let day_of_era = days % 146097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let march_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * march_month + 2) / 5 + 1;
    let month = if march_month < 10 {
        march_month + 3
    } else {
        march_month - 9
    };
    year += u64::from(month <= 2);
    let seconds = unix_seconds % 86400;
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}-{pid}.log",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

#[derive(Clone)]
pub struct Logger {
    writer: Arc<Mutex<Option<File>>>,
    lifecycle: Arc<Lifecycle>,
    path: PathBuf,
    clock: ProcessClock,
}
struct Lifecycle {
    retention_closed: Mutex<bool>,
    unclean: AtomicBool,
}

impl Logger {
    pub fn open(paths: &AppPaths, clock: ProcessClock) -> io::Result<Self> {
        let dir = paths.ensure_logs()?;
        let now = SystemTime::now();
        let seconds = now
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_secs();
        let path = dir.join(log_filename(seconds, std::process::id()));
        let writer = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(Self {
            writer: Arc::new(Mutex::new(Some(writer))),
            lifecycle: Arc::new(Lifecycle {
                retention_closed: Mutex::new(false),
                unclean: AtomicBool::new(false),
            }),
            path,
            clock,
        })
    }

    /// Explicitly called by the post-first-frame worker, never by `open`.
    pub fn run_retention(&self) -> io::Result<()> {
        let closed = self
            .lifecycle
            .retention_closed
            .lock()
            .map_err(|_| io::Error::other("logger poisoned"))?;
        if !*closed {
            retain_logs(&self.path)
        } else {
            Ok(())
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn info(&mut self, message: &str) -> io::Result<()> {
        self.write("INFO", message)
    }
    pub fn warn(&mut self, message: &str) -> io::Result<()> {
        self.write("WARN", message)
    }
    pub fn error(&mut self, message: &str) -> io::Result<()> {
        self.write("ERROR", message)
    }

    fn write(&mut self, level: &str, message: &str) -> io::Result<()> {
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| io::Error::other("logger poisoned"))?;
        let Some(writer) = writer.as_mut() else {
            return Ok(());
        };
        // One complete record per write_all, under the shared lock. Returning
        // hands it to the OS cache; no userspace buffer or durable-sync wait.
        let line = format!(
            "[{:.3} ms] {level} {message}\n",
            self.clock.elapsed().as_secs_f64() * 1000.0
        );
        writer.write_all(line.as_bytes())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        match self
            .writer
            .lock()
            .map_err(|_| io::Error::other("logger poisoned"))?
            .as_mut()
        {
            Some(writer) => writer.flush(),
            None => Ok(()),
        }
    }

    /// Fatal paths and the Dev crash simulation must never write a clean marker.
    pub fn mark_unclean(&self) {
        self.lifecycle.unclean.store(true, Ordering::Release);
    }

    /// Marker and close share one lock, so abandoned workers cannot append after it.
    pub fn close(&mut self) -> io::Result<()> {
        *self
            .lifecycle
            .retention_closed
            .lock()
            .map_err(|_| io::Error::other("logger poisoned"))? = true;
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| io::Error::other("logger poisoned"))?;
        match writer.take() {
            Some(mut writer) => {
                if !self.lifecycle.unclean.load(Ordering::Acquire) {
                    writer.write_all(b"clean_exit\n")?;
                }
                writer.flush()
            }
            None => Ok(()),
        }
    }
}

static GLOBAL: OnceLock<Logger> = OnceLock::new();

/// One shared file, including crash paths. No second file or writer.
pub fn install_global(logger: &Logger) {
    // A process has one launch logger; a subsequent install keeps that logger.
    let _ = GLOBAL.set(logger.clone());
}

/// Writes to the current process logger when one has been installed.
pub fn warn(message: &str) {
    if let Some(log) = GLOBAL.get() {
        let _ = log.clone().warn(message);
    }
}

/// Crash reporting never blocks on a mutex held by the faulting thread.
pub fn fatal(message: &str) {
    if let Some(log) = GLOBAL.get() {
        fatal_to(log, message);
    }
}

fn fatal_to(log: &Logger, message: &str) {
    log.mark_unclean();
    let deadline = std::time::Instant::now() + Duration::from_millis(50);
    loop {
        if let Ok(mut writer) = log.writer.try_lock() {
            let Some(writer) = writer.as_mut() else {
                return;
            };
            // Best effort only: a failing disk must not cause a recursive panic.
            let line = format!(
                "[{:.3} ms] ERROR {message}\n",
                log.clock.elapsed().as_secs_f64() * 1000.0
            );
            let _ = writer.write_all(line.as_bytes());
            let _ = writer.flush();
            return;
        }
        if std::time::Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Retain only this rewrite's timestamp/PID logs; reserve a slot for the active log.
pub fn retain_logs(active: &Path) -> io::Result<()> {
    let dir = active
        .parent()
        .ok_or_else(|| io::Error::other("log has no directory"))?;
    let now = SystemTime::now();
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        // Never follow symlinks or touch unrelated files in the log directory.
        if entry.path() != active
            && entry.file_type()?.is_file()
            && is_log_filename(&entry.file_name().to_string_lossy())
        {
            files.push(LogFile {
                path: entry.path(),
                modified: entry.metadata()?.modified()?,
            });
        }
    }
    // Reserve one of the 50 slots for this live launch even if the wall clock
    // moved backwards and older launch files have future modification times.
    for path in retention_deletions(&files, now, 49) {
        fs::remove_file(&path)?;
    }
    Ok(())
}

fn is_log_filename(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".log") else {
        return false;
    };
    let parts: Vec<_> = stem.split('-').collect();
    parts.len() == 3
        && parts[0].len() == 8
        && parts[1].len() == 6
        && !parts[2].is_empty()
        && parts
            .iter()
            .all(|part| part.bytes().all(|c| c.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    fn logger() -> Logger {
        static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../build/logger-tests")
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
        Logger::open(
            &AppPaths::from_local_app_data(base),
            ProcessClock::new().unwrap(),
        )
        .unwrap()
    }
    #[test]
    fn each_line_is_visible_before_flush_close_or_dropping_any_clone() {
        let mut log = logger();
        log.info("first info").unwrap();
        log.warn("second warning").unwrap();
        let text = fs::read_to_string(log.path()).unwrap();
        assert!(text.ends_with('\n'));
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with(" INFO first info"));
        assert!(lines[1].ends_with(" WARN second warning"));

        let mut clone = log.clone();
        let mut clone = std::thread::spawn(move || {
            clone.error("third from worker").unwrap();
            let text = fs::read_to_string(clone.path()).unwrap();
            assert!(text.ends_with(" ERROR third from worker\n"));
            assert_eq!(text.lines().count(), 3);
            clone
        })
        .join()
        .unwrap();
        let text = fs::read_to_string(log.path()).unwrap();
        assert!(text.ends_with(" ERROR third from worker\n"));
        log.close().unwrap();
        clone.warn("sealed clone").unwrap();
        let text = fs::read_to_string(log.path()).unwrap();
        assert_eq!(text.lines().count(), 4);
        assert_eq!(text.lines().last(), Some("clean_exit"));
    }
    #[test]
    fn normal_close_leaves_marker_last_even_when_a_clone_writes_later() {
        let mut log = logger();
        let mut worker = log.clone();
        log.info("session started").unwrap();
        log.close().unwrap();
        worker.warn("late worker").unwrap();
        worker.close().unwrap();
        let text = fs::read_to_string(log.path()).unwrap();
        assert_eq!(text.lines().last(), Some("clean_exit"));
        assert_eq!(text.lines().filter(|line| *line == "clean_exit").count(), 1);
    }
    #[test]
    fn fatal_and_simulated_unclean_exit_never_write_the_marker() {
        for fatal in [false, true] {
            let mut log = logger();
            log.info("started").unwrap();
            if fatal {
                fatal_to(&log, "fatal error");
            } else {
                log.mark_unclean();
            }
            log.close().unwrap();
            assert!(!fs::read_to_string(log.path())
                .unwrap()
                .contains("clean_exit"));
        }
    }
    #[test]
    fn fatal_retries_brief_contention_and_flushes_the_message() {
        let log = logger();
        let guard = log.writer.lock().unwrap();
        let worker_log = log.clone();
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            tx.send(()).unwrap();
            fatal_to(&worker_log, "panic survives contention");
        });
        rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(15));
        drop(guard);
        thread.join().unwrap();
        assert!(fs::read_to_string(log.path())
            .unwrap()
            .contains("panic survives contention"));
    }
    #[test]
    fn fatal_does_not_deadlock_when_the_faulting_thread_holds_the_lock() {
        let log = logger();
        let _guard = log.writer.lock().unwrap();
        let start = std::time::Instant::now();
        fatal_to(&log, "held by faulting thread");
        assert!(start.elapsed() < Duration::from_millis(500));
    }
}
