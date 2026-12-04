//! Buffered per-launch logging and age/count retention.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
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
    writer: Arc<Mutex<Option<BufWriter<File>>>>,
    retention_closed: Arc<Mutex<bool>>,
    path: PathBuf,
    clock: ProcessClock,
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
        let writer = BufWriter::new(
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?,
        );
        Ok(Self {
            writer: Arc::new(Mutex::new(Some(writer))),
            retention_closed: Arc::new(Mutex::new(false)),
            path,
            clock,
        })
    }

    /// Explicitly called by the post-first-frame worker, never by `open`.
    pub fn run_retention(&self) -> io::Result<()> {
        let closed = self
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
        writeln!(
            writer,
            "[{:.3} ms] {level} {message}",
            self.clock.elapsed().as_secs_f64() * 1000.0
        )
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

    /// Flush and close the process file, including clones retained by abandoned workers.
    pub fn close(&mut self) -> io::Result<()> {
        *self
            .retention_closed
            .lock()
            .map_err(|_| io::Error::other("logger poisoned"))? = true;
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| io::Error::other("logger poisoned"))?;
        match writer.take() {
            Some(mut writer) => writer.flush(),
            None => Ok(()),
        }
    }
}

static GLOBAL: OnceLock<Logger> = OnceLock::new();

/// One shared buffered file, including crash paths. No second file or writer.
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
    let deadline = std::time::Instant::now() + Duration::from_millis(50);
    loop {
        if let Ok(mut writer) = log.writer.try_lock() {
            let Some(writer) = writer.as_mut() else {
                return;
            };
            // Best effort only: a failing disk must not cause a recursive panic.
            let _ = writeln!(
                writer,
                "[{:.3} ms] ERROR {message}",
                log.clock.elapsed().as_secs_f64() * 1000.0
            );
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
