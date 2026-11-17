use super::*;
pub fn debug_error(message: &str) {
    #[cfg(not(feature = "release"))]
    {
        let text: Vec<u16> = format!("OrielFolder: {message}\n")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // SAFETY: NUL-terminated buffer lives until the synchronous debug call returns.
        unsafe {
            OutputDebugStringW(PCWSTR(text.as_ptr()));
        }
    }
    #[cfg(feature = "release")]
    let _ = message;
}

/// Shared only on the UI thread; the app retains it through final OLE teardown.
pub struct Diagnostics {
    pub log: Logger,
    pub perf: Option<PerfWriter>,
    pub clock: ProcessClock,
    pub(crate) failure: Option<String>,
    /// Window number (M5.3): events of windows after the first carry `window=<n>`.
    pub window: u32,
}
impl Diagnostics {
    pub fn new(log: Logger, perf: Option<PerfWriter>, clock: ProcessClock) -> Self {
        Self {
            log,
            perf,
            clock,
            failure: None,
            window: 1,
        }
    }
    pub fn event(&mut self, event: &str, fields: &[(&str, &str)]) {
        self.event_at(event, self.clock.elapsed(), fields);
    }
    pub fn event_at(&mut self, event: &str, time: Duration, fields: &[(&str, &str)]) {
        let number;
        let mut tagged;
        let fields = if self.window > 1 {
            number = self.window.to_string();
            tagged = fields.to_vec();
            tagged.push(("window", &number));
            &tagged[..]
        } else {
            fields
        };
        let result = if let Some(perf) = &mut self.perf {
            perf.event_at(event, time, fields)
                .and_then(|()| perf.flush())
        } else {
            Ok(())
        };
        if let Err(error) = result {
            self.error(&format!("perf output: {error}"));
            self.failure = Some(error.to_string());
        }
    }
    pub fn error(&mut self, message: &str) {
        debug_error(message);
        if let Err(error) = self.log.error(message).and_then(|()| self.log.flush()) {
            debug_error(&format!("log output: {error}"));
            self.failure = Some(error.to_string());
        }
    }
    pub fn finish(&mut self) -> io::Result<()> {
        self.log.flush()?;
        if let Some(perf) = &mut self.perf {
            perf.flush()?;
        }
        if let Some(error) = self.failure.take() {
            Err(io::Error::other(error))
        } else {
            Ok(())
        }
    }
}
pub(crate) type SharedDiagnostics = Rc<RefCell<Diagnostics>>;
pub(crate) fn record(diag: &SharedDiagnostics, event: &str, fields: &[(&str, &str)]) {
    if let Ok(mut d) = diag.try_borrow_mut() {
        d.event(event, fields);
    }
}
pub(crate) fn record_at(
    diag: &SharedDiagnostics,
    event: &str,
    time: Duration,
    fields: &[(&str, &str)],
) {
    if let Ok(mut d) = diag.try_borrow_mut() {
        d.event_at(event, time, fields);
    }
}
pub(crate) fn error(diag: &SharedDiagnostics, message: &str) {
    if let Ok(mut d) = diag.try_borrow_mut() {
        d.error(message);
    } else {
        debug_error(message);
    }
}
