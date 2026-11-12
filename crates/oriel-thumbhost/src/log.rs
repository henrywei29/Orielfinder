//! Worker log: `<logs>\thumbhost-YYYYMMDD-HHMMSS-PID.log` (own prefix; never the legacy
//! `Span_Worker_*` name and never matched by the app's own retention). Best effort.
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const PREFIX: &str = "thumbhost-";
const KEEP: usize = 20;
const MAX_AGE: Duration = Duration::from_secs(7 * 86400);

pub struct Log {
    file: Mutex<Option<BufWriter<File>>>,
}

fn unix_now() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

/// `thumbhost-` + oriel-core's `YYYYMMDD-HHMMSS-PID.log`.
pub fn is_worker_log(name: &str) -> bool {
    let Some(rest) = name.strip_prefix(PREFIX) else {
        return false;
    };
    let Some(stem) = rest.strip_suffix(".log") else {
        return false;
    };
    let parts: Vec<_> = stem.split('-').collect();
    parts.len() == 3
        && parts[0].len() == 8
        && parts[1].len() == 6
        && !parts[2].is_empty()
        && parts.iter().all(|p| p.bytes().all(|c| c.is_ascii_digit()))
}

/// Files to delete: worker logs older than 7 days or outside the newest 20 (one slot is kept
/// for the log about to be created). Other names are never selected.
pub fn select_retention(files: &[(String, SystemTime)], now: SystemTime) -> Vec<String> {
    let mut logs: Vec<_> = files.iter().filter(|(n, _)| is_worker_log(n)).collect();
    logs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    logs.into_iter()
        .enumerate()
        .filter(|(i, (_, modified))| {
            *i >= KEEP - 1 || now.duration_since(*modified).is_ok_and(|age| age > MAX_AGE)
        })
        .map(|(_, (name, _))| name.clone())
        .collect()
}

fn retain(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let files: Vec<(String, SystemTime)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let modified = e.metadata().ok()?.modified().ok()?;
            Some((e.file_name().to_string_lossy().into_owned(), modified))
        })
        .collect();
    for name in select_retention(&files, SystemTime::now()) {
        let _ = fs::remove_file(dir.join(name)); // Best effort; only our own pattern.
    }
}

/// `HH:MM:SS.mmm` (UTC).
fn clock(t: Duration) -> String {
    let s = t.as_secs() % 86400;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        s / 3600,
        s / 60 % 60,
        s % 60,
        t.subsec_millis()
    )
}

impl Log {
    pub fn open(dir: Option<&Path>) -> Self {
        let pid = std::process::id();
        let opened = dir.and_then(|dir| {
            fs::create_dir_all(dir).ok()?;
            retain(dir);
            let now = unix_now();
            let name = format!(
                "{PREFIX}{}",
                oriel_core::log::log_filename(now.as_secs(), pid)
            );
            let path = dir.join(&name);
            let mut file = BufWriter::new(File::create(&path).ok()?);
            // "YYYYMMDD-HHMMSS-PID.log" → "YYYY-MM-DD HH:MM:SS"
            let stamp = &name[PREFIX.len()..];
            let header = format!(
                "=== OrielFolder Thumbs Worker Log - {}-{}-{} {}:{}:{} UTC (pid={pid}) ===\n",
                &stamp[0..4],
                &stamp[4..6],
                &stamp[6..8],
                &stamp[9..11],
                &stamp[11..13],
                &stamp[13..15]
            );
            file.write_all(header.as_bytes()).ok()?;
            file.flush().ok()?;
            Some(file)
        });
        Self {
            file: Mutex::new(opened),
        }
    }

    pub fn line(&self, message: &str) {
        let mut guard = self.file.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(file) = guard.as_mut() {
            // Disk full / no permission: silently dropped (13).
            let _ = writeln!(file, "[{}] {message}", clock(unix_now()));
            let _ = file.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_only_selects_own_pattern() {
        let now = SystemTime::now();
        let day = Duration::from_secs(86400);
        let mut files = vec![
            ("thumbhost-20261101-010101-5.log".to_string(), now - 8 * day),
            ("20261101-010101-5.log".to_string(), now - 30 * day),
            (
                "Span_Worker_20261101_010101_pid5.log".to_string(),
                now - 30 * day,
            ),
            ("thumbhost-notes.log".to_string(), now - 30 * day),
            (
                "thumbhost-20261101-010101-5.txt".to_string(),
                now - 30 * day,
            ),
        ];
        for n in 0..25 {
            files.push((
                format!("thumbhost-20261110-0000{n:02}-1.log"),
                now - Duration::from_secs(n),
            ));
        }
        let mut selected = select_retention(&files, now);
        selected.sort();
        let mut expected: Vec<String> = (19..25)
            .map(|n| format!("thumbhost-20261110-0000{n:02}-1.log"))
            .collect();
        expected.push("thumbhost-20261101-010101-5.log".into());
        expected.sort();
        assert_eq!(selected, expected);
        assert!(is_worker_log("thumbhost-20261112-235959-123.log"));
        assert!(!is_worker_log("20261112-235959-123.log"));
    }

    #[test]
    fn clock_format() {
        assert_eq!(clock(Duration::from_millis(3_723_045)), "01:02:03.045");
    }
}
