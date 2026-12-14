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
        self.write_event(
            event,
            time,
            fields,
            #[cfg(not(feature = "release"))]
            true,
        );
    }

    #[cfg_attr(feature = "release", inline(always))]
    fn write_event(
        &mut self,
        event: &str,
        time: Duration,
        fields: &[(&str, &str)],
        #[cfg(not(feature = "release"))] flush: bool,
    ) {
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
            let result = perf.event_at(event, time, fields);
            #[cfg(not(feature = "release"))]
            if !flush {
                result
            } else {
                result.and_then(|()| perf.flush())
            }
            #[cfg(feature = "release")]
            result.and_then(|()| perf.flush())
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
    /// Normal no-window exits (forwarder/startup/delegation) also seal their log.
    pub fn finish_normal(&mut self) -> io::Result<()> {
        self.finish()?;
        self.log.close()
    }
}
pub(crate) type SharedDiagnostics = Rc<RefCell<Diagnostics>>;
pub(crate) fn record(diag: &SharedDiagnostics, event: &str, fields: &[(&str, &str)]) {
    if let Ok(mut d) = diag.try_borrow_mut() {
        d.event(event, fields);
    }
}
/// Synchronous destruction of a window owned by the calling UI thread.
pub(super) fn destroy_window(
    hwnd: HWND,
    #[cfg(not(feature = "release"))] diag: Option<SharedDiagnostics>,
) {
    #[cfg(not(feature = "release"))]
    if let Some(diag) = diag.filter(|d| d.try_borrow().is_ok_and(|d| d.perf.is_some())) {
        destruction::trace(hwnd, diag);
        return;
    }
    // SAFETY: the caller has released the window's TLS state borrow.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

// Only attach during DestroyWindow. This covers the full subclass chain and
// underlying EDIT procedure without timing ordinary typing or startup.
#[cfg(not(feature = "release"))]
mod destruction {
    use super::*;
    use std::time::Instant;
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

    thread_local! {
        static SINK: RefCell<Option<SharedDiagnostics>> = const { RefCell::new(None) };
    }

    unsafe extern "system" fn attach(hwnd: HWND, _: LPARAM) -> BOOL {
        // SAFETY: a subclass can only be installed on a same-thread child.
        // No pointer or borrowed app state is passed to the callback.
        unsafe {
            let id = GetWindowLongPtrW(hwnd, GWLP_ID);
            let _ = SetWindowSubclass(hwnd, Some(probe), 1, id as usize);
        }
        BOOL(1)
    }

    unsafe extern "system" fn probe(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        child: usize,
        id: usize,
    ) -> LRESULT {
        let start = Instant::now();
        // SAFETY: synchronous subclass callback. Forward once, including the
        // final non-client message, and release the probe before forwarding it.
        let result = unsafe {
            if msg == WM_NCDESTROY {
                let _ = RemoveWindowSubclass(hwnd, Some(probe), child);
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        };
        let elapsed = start.elapsed();
        if matches!(msg, WM_DESTROY | WM_NCDESTROY) || elapsed > Duration::from_millis(2) {
            SINK.with_borrow(|sink| {
                if let Some(diag) = sink {
                    record_buffered(
                        diag,
                        "shutdown_message",
                        &[
                            ("target", if child == 0 { "root" } else { "child" }),
                            ("hwnd", &(hwnd.0 as isize).to_string()),
                            ("id", &id.to_string()),
                            ("msg", &format!("0x{msg:04X}")),
                            ("ms", &format!("{:.3}", elapsed.as_secs_f64() * 1000.)),
                        ],
                    );
                }
            });
        }
        result
    }

    pub(super) fn trace(hwnd: HWND, diag: SharedDiagnostics) {
        let previous = SINK.replace(Some(diag.clone()));
        // SAFETY: synchronous enumeration and destruction on the HWND owner.
        // Probes retain only integers, and detach at WM_NCDESTROY.
        unsafe {
            let _ = SetWindowSubclass(hwnd, Some(probe), 0, 0);
            let _ = EnumChildWindows(hwnd, Some(attach), LPARAM(0));
            record_buffered(
                &diag,
                "shutdown_destroy_begin",
                &[("hwnd", &(hwnd.0 as isize).to_string())],
            );
            let start = Instant::now();
            let result = DestroyWindow(hwnd);
            record_buffered(
                &diag,
                "shutdown_destroy_end",
                &[
                    (
                        "ms",
                        &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.),
                    ),
                    ("ok", if result.is_ok() { "true" } else { "false" }),
                ],
            );
        }
        SINK.set(previous);
    }
}

/// Hot-path Dev samples share the existing buffer and are flushed by the
/// next ordinary perf event or by shutdown.
#[cfg(not(feature = "release"))]
pub(super) fn record_buffered(diag: &SharedDiagnostics, event: &str, fields: &[(&str, &str)]) {
    if let Ok(mut diag) = diag.try_borrow_mut() {
        let time = diag.clock.elapsed();
        diag.write_event(event, time, fields, false);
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

#[cfg(not(feature = "release"))]
mod messages {
    use super::*;
    use std::{rc::Weak, time::Instant};
    use windows::Win32::System::DataExchange::WM_DDE_INITIATE;

    thread_local! {
        static MONITOR: RefCell<Option<Monitor>> = const { RefCell::new(None) };
    }

    struct Monitor {
        hwnd: HWND,
        diag: Weak<RefCell<Diagnostics>>,
        last: [Option<Instant>; 2],
    }

    pub(in crate::window) fn monitor(hwnd: HWND, diag: &SharedDiagnostics) {
        if diag.try_borrow().is_ok_and(|diag| diag.perf.is_some()) {
            MONITOR.set(Some(Monitor {
                hwnd,
                diag: Rc::downgrade(diag),
                last: [None; 2],
            }));
        }
    }

    fn system_message(msg: u32) -> bool {
        matches!(
            msg,
            WM_SETTINGCHANGE
                | WM_THEMECHANGED
                | WM_SYSCOLORCHANGE
                | WM_FONTCHANGE
                | WM_DEVICECHANGE
                | WM_DISPLAYCHANGE
                | WM_DWMCOLORIZATIONCOLORCHANGED
                | WM_DDE_INITIATE
                | 0xC000..
        )
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Event {
        Slow,
        Office,
    }

    impl Event {
        fn for_message(elapsed: Duration, office_broadcast: bool) -> Option<Self> {
            if elapsed > Duration::from_millis(8) {
                Some(Self::Slow)
            } else {
                office_broadcast.then_some(Self::Office)
            }
        }
    }

    fn allow(last: &mut Option<Instant>, now: Instant) -> bool {
        if last.is_some_and(|last| now.duration_since(last) < Duration::from_millis(100)) {
            return false;
        }
        *last = Some(now);
        true
    }

    /// Measures the window procedure, including synchronous broadcasts and
    /// messages delivered by nested Win32 loops. No borrow spans dispatch.
    pub(in crate::window) struct MessageSpan {
        started: Instant,
        msg: u32,
        wp: WPARAM,
        office_broadcast: bool,
    }

    impl MessageSpan {
        pub(in crate::window) fn begin(hwnd: HWND, msg: u32, wp: WPARAM) -> Option<Self> {
            MONITOR.with_borrow(|monitor| {
                monitor.as_ref().filter(|monitor| monitor.hwnd == hwnd)?;
                Some(Self {
                    started: Instant::now(),
                    msg,
                    wp,
                    office_broadcast: system_message(msg) && preview::office_in_flight(),
                })
            })
        }
    }

    impl Drop for MessageSpan {
        fn drop(&mut self) {
            let now = Instant::now();
            let elapsed = now.duration_since(self.started);
            let Some(event) = Event::for_message(elapsed, self.office_broadcast) else {
                return;
            };
            // Rate-limit slow messages and Office broadcasts separately, so
            // continuous paints cannot hide an otherwise quiet broadcast.
            let diag = MONITOR.with_borrow_mut(|monitor| {
                let monitor = monitor.as_mut()?;
                let last = &mut monitor.last[usize::from(self.office_broadcast)];
                allow(last, now).then(|| monitor.diag.upgrade()).flatten()
            });
            if let Some(diag) = diag {
                // Both events carry the numeric Win32 message and wParam (hex)
                // and handling time (ms). t_ms marks the end of dispatch.
                record_buffered(
                    &diag,
                    match event {
                        Event::Slow => "ui_slow_msg",
                        Event::Office => "ui_office_msg",
                    },
                    &[
                        ("msg", &format!("0x{:04X}", self.msg)),
                        ("wparam", &format!("0x{:X}", self.wp.0)),
                        ("ms", &format!("{:.3}", elapsed.as_secs_f64() * 1000.0)),
                        (
                            "office_broadcast",
                            if self.office_broadcast {
                                "true"
                            } else {
                                "false"
                            },
                        ),
                    ],
                );
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn selects_slow_handlers_and_office_broadcasts() {
            let limit = Duration::from_millis(8);
            assert_eq!(Event::for_message(limit, false), None);
            assert_eq!(Event::for_message(limit, true), Some(Event::Office));
            assert_eq!(
                Event::for_message(limit + Duration::from_nanos(1), true),
                Some(Event::Slow)
            );
            assert!(system_message(WM_DDE_INITIATE));
            assert!(system_message(0xC000));
            assert!(!system_message(WM_PAINT));
        }

        #[test]
        fn rate_limit_reopens_after_100_ms() {
            let started = Instant::now();
            let mut last = None;
            assert!(allow(&mut last, started));
            assert!(!allow(&mut last, started + Duration::from_millis(99)));
            assert!(allow(&mut last, started + Duration::from_millis(100)));
        }
    }
}

#[cfg(not(feature = "release"))]
pub(super) use messages::{monitor as monitor_messages, MessageSpan};
