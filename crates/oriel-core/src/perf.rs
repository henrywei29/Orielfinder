//! JSON-lines diagnostics measured from OS process creation.

/// Structured payloads for Dev inspection events.
pub use serde_json::json;

use std::{
    fmt::Write as _,
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
    time::{Duration, Instant},
};

use windows::Win32::{
    Foundation::FILETIME,
    System::{
        SystemInformation::GetSystemTimePreciseAsFileTime,
        Threading::{GetCurrentProcess, GetProcessTimes},
    },
};

#[derive(Clone, Copy)]
pub struct ProcessClock {
    sampled_at: Instant,
    elapsed_at_sample: Duration,
}

impl ProcessClock {
    pub fn new() -> io::Result<Self> {
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: GetCurrentProcess is a borrowed pseudo-handle; all output pointers
        // refer to initialized, live FILETIME values. Neither API retains them.
        let now = unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut created,
                &mut exited,
                &mut kernel,
                &mut user,
            )
            .map_err(io::Error::other)?;
            GetSystemTimePreciseAsFileTime()
        };
        let sampled_at = Instant::now();
        let ticks =
            |ft: FILETIME| (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime);
        let elapsed_at_sample = Duration::from_nanos(
            ticks(now)
                .saturating_sub(ticks(created))
                .saturating_mul(100),
        );
        Ok(Self {
            sampled_at,
            elapsed_at_sample,
        })
    }

    /// Includes loader/runtime startup; stays monotonic after the initial OS sample.
    pub fn elapsed(&self) -> Duration {
        self.elapsed_at_sample + self.sampled_at.elapsed()
    }
}

/// Shared by every window thread of the process (M5.3): one buffered file.
#[derive(Clone)]
pub struct PerfWriter {
    path: std::sync::Arc<Path>,
    writer: std::sync::Arc<std::sync::Mutex<Option<BufWriter<File>>>>,
}

impl PerfWriter {
    pub fn create(path: &Path) -> io::Result<Self> {
        Ok(Self {
            path: std::path::absolute(path)?.into(),
            writer: std::sync::Arc::new(std::sync::Mutex::new(Some(BufWriter::new(File::create(
                path,
            )?)))),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn event_at(
        &mut self,
        event: &str,
        elapsed: Duration,
        fields: &[(&str, &str)],
    ) -> io::Result<()> {
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| io::Error::other("perf writer poisoned"))?;
        match writer.as_mut() {
            Some(writer) => writer.write_all(event_line(event, elapsed, fields).as_bytes()),
            None => Ok(()),
        }
    }

    pub fn flush(&mut self) -> io::Result<()> {
        match self
            .writer
            .lock()
            .map_err(|_| io::Error::other("perf writer poisoned"))?
            .as_mut()
        {
            Some(writer) => writer.flush(),
            None => Ok(()),
        }
    }

    /// The optional final event and file close share one lock: no worker can append after it.
    pub fn close(&mut self, final_event: Option<(&str, Duration)>) -> io::Result<()> {
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| io::Error::other("perf writer poisoned"))?;
        if let Some(mut writer) = writer.take() {
            if let Some((event, elapsed)) = final_event {
                writer.write_all(event_line(event, elapsed, &[]).as_bytes())?;
            }
            writer.flush()?;
        }
        Ok(())
    }
}

fn json_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c < ' ' => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Extra fields are JSON strings; event and t_ms are reserved keys.
pub fn event_line(event: &str, elapsed: Duration, fields: &[(&str, &str)]) -> String {
    let mut line = format!(
        "{{\"event\":{},\"t_ms\":{:.3}",
        json_string(event),
        elapsed.as_secs_f64() * 1000.0
    );
    for (key, value) in fields {
        if !matches!(*key, "event" | "t_ms") {
            let _ = write!(line, ",{}:{}", json_string(key), json_string(value));
        }
    }
    line.push_str("}\n");
    line
}
