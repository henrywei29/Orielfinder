//! Window-bound loader wake-up and locale formatting. WM_APP+8 = folder results,
//! WM_APP+9 = one bench frame, TIMER 2 = smooth scroll, TIMER 3 = software bench.
use oriel_fs::{FolderLoader, LoadResult};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering},
        mpsc, Arc,
    },
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Globalization::*,
        System::{ProcessStatus::*, Threading::GetCurrentProcess, Time::*},
        UI::WindowsAndMessaging::*,
    },
};

pub const WM_LOADED: u32 = WM_APP + 8;
pub const WM_BENCH: u32 = WM_APP + 9;
pub const TIMER_SCROLL: usize = 2;
pub const TIMER_BENCH: usize = 3;
pub const TIMER_GPU_CAP: usize = 4;

fn gpu_delay(list_presented: bool, since_first_frame: std::time::Duration) -> std::time::Duration {
    if list_presented {
        std::time::Duration::ZERO
    } else {
        std::time::Duration::from_millis(150).saturating_sub(since_first_frame)
    }
}
fn auto_exit_ready(list_presented: bool, gpu_frame: bool, software_failure: bool) -> bool {
    list_presented && (gpu_frame || software_failure)
}
#[derive(Clone)]
pub struct Wake {
    pub window: Arc<AtomicIsize>,
    posted: Arc<AtomicBool>,
}
impl Default for Wake {
    fn default() -> Self {
        Self {
            window: Arc::new(AtomicIsize::new(0)),
            posted: Arc::new(AtomicBool::new(false)),
        }
    }
}
impl Wake {
    pub fn post(&self) {
        let hwnd = self.window.load(Ordering::Acquire);
        if hwnd == 0 || self.posted.swap(true, Ordering::AcqRel) {
            return;
        }
        // SAFETY: payload-free asynchronous wake, never an HWND/COM owner. Failed
        // posts reset the flag; UI also drains once after publishing the slot.
        if unsafe { PostMessageW(HWND(hwnd as *mut _), WM_LOADED, WPARAM(0), LPARAM(0)) }.is_err() {
            self.posted.store(false, Ordering::Release);
        }
    }
    fn clear(&self) {
        self.posted.store(false, Ordering::Release);
    }
}
pub struct StartupLoad {
    pub loader: FolderLoader,
    pub results: mpsc::Receiver<LoadResult>,
    pub wake: Wake,
    pub generation: u64,
    pub path: PathBuf,
    pub initial_error: Option<String>,
    /// Set when `path` came from settings: a failed load falls back to this.
    pub fallback: Option<PathBuf>,
}
impl StartupLoad {
    pub(super) fn drain(&self) -> impl Iterator<Item = LoadResult> + '_ {
        self.wake.clear();
        self.results
            .try_iter()
            .filter(|r| r.generation == self.generation)
    }
}

pub(super) fn strings() -> &'static crate::strings::Strings {
    // SAFETY: reads current user's UI language, no filesystem or Shell work.
    crate::strings::for_language(unsafe { GetUserDefaultUILanguage() })
}
pub(super) fn separator() -> String {
    let mut out = [0u16; 16];
    // SAFETY: bounded output, null locale selects the user default.
    let count = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_STHOUSAND, Some(&mut out)) };
    if count > 0 {
        String::from_utf16_lossy(&out[..count as usize - 1])
    } else {
        ",".into()
    }
}
pub(super) fn decimal() -> String {
    let mut out = [0u16; 16];
    // SAFETY: bounded output, null locale selects the user default.
    let count = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SDECIMAL, Some(&mut out)) };
    if count > 0 {
        String::from_utf16_lossy(&out[..count as usize - 1])
    } else {
        ".".into()
    }
}
pub(super) fn date(ticks: u64) -> String {
    if ticks == 0 {
        return String::new();
    }
    let filetime = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    let mut date = [0u16; 128];
    let mut time = [0u16; 128];
    // SAFETY: all initialized outputs are local; convert UTC using the system
    // time-zone rules, then let the user's locale choose short date/time order.
    unsafe {
        if FileTimeToSystemTime(&filetime, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
        {
            return String::new();
        }
        let d = GetDateFormatEx(
            PCWSTR::null(),
            DATE_SHORTDATE,
            Some(&local),
            PCWSTR::null(),
            Some(&mut date),
            PCWSTR::null(),
        );
        let t = GetTimeFormatEx(
            PCWSTR::null(),
            TIME_NOSECONDS,
            Some(&local),
            PCWSTR::null(),
            Some(&mut time),
        );
        crate::details::format::date_parts(
            &String::from_utf16_lossy(&date[..(d.max(1) as usize - 1)]),
            &String::from_utf16_lossy(&time[..(t.max(1) as usize - 1)]),
        )
    }
}
pub(super) fn working_set() -> Result<usize> {
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut memory = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    // SAFETY: pseudo-handle borrowed, correctly sized initialized output.
    unsafe {
        GetProcessMemoryInfo(GetCurrentProcess(), &mut memory, size)?;
    }
    Ok(memory.WorkingSetSize)
}

impl super::App {
    pub(super) fn poll_folder(&mut self) {
        if let Some(message) = self.load.initial_error.take() {
            super::error(&self.diag, &message);
            self.details.set_error(message);
            self.dirty = true;
        }
        let results: Vec<_> = self.load.drain().collect();
        for result in results {
            match result.listing {
                Ok(listing) => {
                    self.accept_listing(result.path, listing, result.from_cache);
                }
                Err(error) => {
                    super::error(&self.diag, &format!("folder load: {error}"));
                    super::record(&self.diag, "folder_load_failed", &[]);
                    if let Some(fallback) = self.load.fallback.take() {
                        // The remembered last folder is gone: open the profile instead.
                        if fallback == result.path {
                            self.accept_error(result.path, error);
                        } else {
                            self.request_folder(fallback, None);
                        }
                    } else {
                        self.accept_error(result.path, error);
                    }
                }
            }
            self.dirty = true;
        }
    }
    pub(super) fn prepare_details(&mut self) -> bool {
        // A result can arrive between HWND publication and this paint. Shape
        // ready rows before starting the GPU worker and loading its driver DLLs.
        self.poll_folder();
        if self.details.listing.is_none() && !self.details.load_error && !self.details.panel.loading
        {
            return false;
        }
        if self.text.is_none() {
            super::record(&self.diag, "list_text_start", &[]);
            match oriel_render::TextEngine::new_traced(|phase| {
                super::record(&self.diag, phase, &[])
            }) {
                Ok(text) => self.text = Some(text),
                Err(e) => {
                    super::error(&self.diag, &format!("list DirectWrite: {e}"));
                    return false;
                }
            }
            super::record(&self.diag, "list_text_engine_ready", &[]);
        }
        self.prepare_shell();
        if let Some(text) = &self.text {
            if let Err(e) = self.details.prepare(text, date, &self.separator) {
                super::error(&self.diag, &format!("list text layout: {e}"));
                return false;
            }
            if let Err(e) = self.details.prepare_panel(text, self.first_frame) {
                super::error(&self.diag, &format!("state panel: {e}"));
            }
        }
        self.prepare_status();
        if !self.first_list_frame {
            super::record(&self.diag, "list_layouts_ready", &[]);
        }
        self.details.listing.is_some() || self.details.load_error
    }
    pub(super) fn list_frame_finished(
        &mut self,
        drawable: bool,
        sample: crate::details::bench::Sample,
        start: std::time::Instant,
        presented: std::time::Duration,
    ) {
        if drawable && !self.first_list_frame {
            self.first_list_frame = true;
            self.schedule_watch();
            if self.details.listing.is_some() {
                super::record_at(
                    &self.diag,
                    "first_list_frame",
                    presented,
                    &[("entries", &self.details.indices.len().to_string())],
                );
                match working_set() {
                    Ok(bytes) => {
                        super::record(&self.diag, "working_set", &[("bytes", &bytes.to_string())])
                    }
                    Err(e) => super::error(&self.diag, &format!("working set: {e}")),
                }
            } else {
                super::record(&self.diag, "load_error_shown", &[]);
            }
            if self.details.load_error && self.bench.is_some() {
                super::post_close(self.hwnd);
            }
        }
        if self.gpu_waiting {
            self.start_gpu_if_ready();
        }
        if self.exit_after_first_frame
            && auto_exit_ready(
                self.first_list_frame,
                self.first_gpu_frame,
                self.gpu_finished && !self.g.is_gpu(),
            )
        {
            super::post_close(self.hwnd);
        }
        self.nav_frame(presented);
        if !drawable || !self.gpu_finished || self.bench.is_none() {
            return;
        }
        let mode = if !self.g.is_gpu() {
            "software"
        } else if self.g.adapter_luid == [0, 0] {
            "warp"
        } else {
            "gpu"
        };
        let mut completed = false;
        if let Some(bench) = &mut self.bench {
            if !bench.started {
                bench.started = true;
                super::record(&self.diag, "scroll_bench_started", &[("mode", mode)]);
            }
            if std::mem::take(&mut self.bench_frame) {
                if let Some(report) = bench.sample(sample, start) {
                    // Emit attribution after sampling is complete, so file flushes
                    // cannot create additional misses inside the measured run.
                    for missed in &report.misses {
                        super::record(
                            &self.diag,
                            "scroll_bench_missed",
                            &[
                                ("frame", &missed.frame.to_string()),
                                ("interval_ms", &format!("{:.3}", missed.interval_ms)),
                                (
                                    "previous_cpu_ms",
                                    &format!("{:.3}", missed.previous.cpu.as_secs_f64() * 1000.0),
                                ),
                                (
                                    "previous_prepare_ms",
                                    &format!(
                                        "{:.3}",
                                        missed.previous.prepare.as_secs_f64() * 1000.0
                                    ),
                                ),
                                (
                                    "previous_draw_ms",
                                    &format!("{:.3}", missed.previous.draw.as_secs_f64() * 1000.0),
                                ),
                                (
                                    "cpu_ms",
                                    &format!("{:.3}", missed.current.cpu.as_secs_f64() * 1000.0),
                                ),
                                (
                                    "prepare_ms",
                                    &format!(
                                        "{:.3}",
                                        missed.current.prepare.as_secs_f64() * 1000.0
                                    ),
                                ),
                                (
                                    "draw_ms",
                                    &format!("{:.3}", missed.current.draw.as_secs_f64() * 1000.0),
                                ),
                                (
                                    "layouts_created",
                                    &missed.current.layouts_created.to_string(),
                                ),
                            ],
                        );
                    }
                    super::record(
                        &self.diag,
                        "scroll_bench",
                        &[
                            ("frames", &report.frames.to_string()),
                            ("p50_ms", &format!("{:.3}", report.p50)),
                            ("p99_ms", &format!("{:.3}", report.p99)),
                            ("max_ms", &format!("{:.3}", report.max)),
                            ("missed", &report.missed.to_string()),
                            ("mode", mode),
                            ("speed_dip_per_s", &bench.speed.to_string()),
                            ("refresh_ms", &format!("{:.3}", report.refresh_ms)),
                            ("prepare_p99_ms", &format!("{:.3}", report.prepare_p99)),
                            ("draw_p99_ms", &format!("{:.3}", report.draw_p99)),
                            (
                                "max_layouts_created",
                                &report.max_layouts_created.to_string(),
                            ),
                            ("missed_tiny_cpu", &report.missed_tiny_cpu.to_string()),
                            (
                                "missed_prior_over_refresh",
                                &report.missed_prior_over_refresh.to_string(),
                            ),
                        ],
                    );
                    completed = true;
                }
            }
        }
        if completed {
            self.bench = None;
            // SAFETY: stop only this window's benchmark timer; normal close path.
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_BENCH);
            }
            super::post_close(self.hwnd);
        } else {
            // SAFETY: GPU Present paces posted frames. Software has no vsync wait,
            // so a window timer supplies its measured fallback frame cadence.
            unsafe {
                if self.g.is_gpu() {
                    let _ = PostMessageW(self.hwnd, WM_BENCH, WPARAM(0), LPARAM(0));
                } else {
                    SetTimer(self.hwnd, TIMER_BENCH, 16, None);
                }
            }
        }
    }
    pub(super) fn start_gpu_if_ready(&mut self) {
        if !self.first_frame || self.gpu_rx.is_some() || self.gpu_finished {
            return;
        }
        self.gpu_waiting = true;
        let delay = gpu_delay(
            self.first_list_frame,
            self.first_frame_at
                .map_or(std::time::Duration::ZERO, |t| t.elapsed()),
        );
        if !delay.is_zero() {
            // SAFETY: local one-shot cap, no callback; repeated requests keep the
            // same first-frame deadline rather than extending the waiting time.
            if unsafe {
                SetTimer(
                    self.hwnd,
                    TIMER_GPU_CAP,
                    delay.as_millis().max(1) as u32,
                    None,
                )
            } != 0
            {
                return;
            }
            super::error(
                &self.diag,
                "GPU deferral timer failed; releasing GPU startup",
            );
        }
        // SAFETY: local timer is no longer needed after releasing startup.
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_GPU_CAP);
        }
        self.gpu_waiting = false;
        super::record(&self.diag, "gpu_init_started", &[]);
        match super::spawn_gpu_init(self.monitor.0 as isize, self.window_slot.clone()) {
            Ok(rx) => self.gpu_rx = Some(rx),
            Err(e) => {
                super::error(&self.diag, &format!("gpu worker: {e}"));
                super::record(&self.diag, "gpu_unavailable", &[]);
                self.gpu_finished = true;
                self.dirty = true;
            }
        }
        // Icon STAs start with (never before) GPU init, after the first frame.
        self.start_shell();
    }
    /// A scroll animation or the bench is producing frames on its own schedule.
    pub(super) fn frame_driven(&self) -> bool {
        self.bench.as_ref().is_some_and(|b| b.started) || self.details.animating()
    }
    pub(super) fn bench_tick(&mut self) {
        if let Some(bench) = &self.bench {
            if !bench.started || self.bench_frame {
                return;
            }
            if bench.warmed() {
                self.details.bench_scroll(bench.step_dip());
            }
            self.bench_frame = true;
            self.dirty = true;
        }
    }
    pub(super) fn wheel(&mut self, delta: i16, horizontal: bool) {
        let mut lines = 3u32;
        // SAFETY: documented u32 output for this read-only user preference query.
        unsafe {
            let _ = SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                Some((&mut lines as *mut u32).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
        }
        let now = self
            .diag
            .try_borrow()
            .map_or(0.0, |d| d.clock.elapsed().as_secs_f64() * 1000.0);
        self.details.wheel(delta, horizontal, lines, now);
        // SAFETY: only exists while a short scroll animation is in progress.
        unsafe {
            SetTimer(self.hwnd, TIMER_SCROLL, 10, None);
        }
    }
    pub(super) fn scroll_tick(&mut self) {
        let now = self
            .diag
            .try_borrow()
            .map_or(0.0, |d| d.clock.elapsed().as_secs_f64() * 1000.0);
        let active = self.details.tick(now);
        if !active {
            // SAFETY: animation is complete; idle returns to blocking GetMessage.
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_SCROLL);
            }
        }
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_exit_requires_list_and_a_completed_render_mode() {
        assert!(!auto_exit_ready(false, false, false));
        assert!(!auto_exit_ready(true, false, false));
        assert!(!auto_exit_ready(false, true, false));
        assert!(!auto_exit_ready(false, false, true));
        assert!(auto_exit_ready(true, true, false));
        assert!(auto_exit_ready(true, false, true));
    }
    #[test]
    fn late_listing_gpu_wait_is_bounded_from_the_first_frame() {
        use std::time::Duration;
        assert_eq!(gpu_delay(false, Duration::ZERO), Duration::from_millis(150));
        assert_eq!(
            gpu_delay(false, Duration::from_millis(90)),
            Duration::from_millis(60)
        );
        assert_eq!(gpu_delay(false, Duration::from_millis(151)), Duration::ZERO);
        assert_eq!(gpu_delay(true, Duration::from_millis(1)), Duration::ZERO);
    }
    #[test]
    fn result_before_hwnd_publication_is_drained_and_stale_generations_are_dropped() {
        let (tx, rx) = mpsc::channel();
        let wake = Wake::default();
        for generation in [1, 2] {
            tx.send(LoadResult {
                generation,
                path: PathBuf::new(),
                listing: Err(oriel_fs::FsError::from_win32(2, false)),
                from_cache: false,
            })
            .unwrap();
            wake.post();
        }
        let loader = FolderLoader::new(|_| {}).unwrap();
        let load = StartupLoad {
            loader,
            results: rx,
            wake,
            generation: 2,
            path: PathBuf::new(),
            initial_error: None,
            fallback: None,
        };
        let received: Vec<_> = load.drain().map(|r| r.generation).collect();
        assert_eq!(received, [2]);
        assert!(!load.wake.posted.load(Ordering::Acquire));
    }
    #[test]
    fn locale_date_handles_invalid_values_and_produces_short_date_and_time() {
        assert_eq!(date(0), "");
        // 2024-01-01 UTC. Check shape via the same locale's nonempty components,
        // not a particular machine's separator, date order or 12/24 hour setting.
        assert!(!date(133_485_408_000_000_000).is_empty());
        assert!(working_set().unwrap() > 0);
    }
}
